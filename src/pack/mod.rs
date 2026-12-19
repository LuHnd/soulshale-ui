//! `soulshale-ui-pack`: the files different plugins add to the server's resource pack, the
//! rebuild debounce, published versions and the `info` record.

pub mod build;
pub mod http;

use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crate::abi::{PackInfo, code, pack_info_state};
use crate::events::OutEvent;
use crate::lock;
use crate::text::FileMap;

/// How long a replaced pack stays downloadable at least, for downloads already in progress.
pub(crate) const MIN_RETIRED: Duration = Duration::from_secs(60);

/// The files of the pack, by path. `generation` is bumped on every applied change; the glyph
/// cache resets when it moves.
pub struct PackFiles {
    pub generation: AtomicU64,
    pub map: FileMap,
}

impl PackFiles {
    pub fn new(map: FileMap) -> PackFiles {
        PackFiles {
            generation: AtomicU64::new(1),
            map,
        }
    }
}

/// One published pack: its zip, hash and summary.
pub struct Pack {
    pub zip: Vec<u8>,
    pub sha1: String,
    pub revision: u64,
    pub files: u32,
    pub bytes: u64,
}

impl Pack {
    /// The first 8 lowercase hex digits of the SHA-1, as in `/pack-<sha8>.zip`.
    pub fn short(&self) -> &str {
        &self.sha1[..8]
    }
}

/// A replaced pack kept for downloads in progress.
pub struct Retired {
    pub pack: Arc<Pack>,
    pub retired_at: Instant,
}

/// The published state: current pack, replaced versions, revision counter and status.
#[derive(Default)]
pub struct Built {
    pub current: Option<Arc<Pack>>,
    pub retired: VecDeque<Retired>,
    pub revision: u64,
    /// `pack_info_state::OFF | BUILDING | READY`.
    pub state: u32,
}

impl Built {
    /// The pack whose SHA-1 starts with `prefix` (8 lowercase hex digits), if kept.
    pub fn find(&self, prefix: &str) -> Option<Arc<Pack>> {
        if let Some(pack) = &self.current
            && pack.sha1.starts_with(prefix)
        {
            return Some(Arc::clone(pack));
        }
        self.retired
            .iter()
            .find(|r| r.pack.sha1.starts_with(prefix))
            .map(|r| Arc::clone(&r.pack))
    }
}

/// Drops replaced packs that are past both limits: the newest `keep_versions - 1` stay, and
/// any pack retired less than [`MIN_RETIRED`] ago stays.
pub(crate) fn prune_retired(retired: &mut VecDeque<Retired>, keep_versions: usize, now: Instant) {
    let keep_old = keep_versions.saturating_sub(1);
    let mut index = 0;
    retired.retain(|r| {
        let keep = index < keep_old || now.saturating_duration_since(r.retired_at) < MIN_RETIRED;
        index += 1;
        keep
    });
}

/// The wake-up state of the builder thread.
#[derive(Default)]
pub struct RebuildState {
    pub changed_at: Option<Instant>,
    pub delay_ms: u64,
    pub stopped: bool,
}

impl super::Shared {
    /// Whether the pack store accepts changes (a server is listening or the test enabled it).
    pub(crate) fn pack_enabled(&self) -> bool {
        self.serving.load(Ordering::Acquire)
    }

    /// Marks the pack dirty: the builder will rebuild `delay_ms` after the last call.
    pub(crate) fn mark_changed(&self) {
        let mut st = lock(&self.rebuild);
        st.changed_at = Some(Instant::now());
        st.delay_ms = self.settings.rebuild_delay_ms;
        self.rebuild_cv.notify_all();
    }

    pub(crate) fn files_generation(&self) -> u64 {
        self.files
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .generation
            .load(Ordering::Acquire)
    }

    /// The current pack, if the first build finished.
    pub(crate) fn current_pack(&self) -> Option<Arc<Pack>> {
        lock(&self.built).current.clone()
    }

    /// Atomically adds or replaces a batch of files of `owner` (paths `assets/<owner>/...`).
    /// Returns a status code; on any error nothing is applied.
    pub(crate) fn pack_put<P: AsRef<str>, D: AsRef<[u8]>>(
        &self,
        owner: &str,
        files: &[(P, D)],
    ) -> u32 {
        if let Err(code) = crate::validate::check_owner(owner) {
            return code;
        }
        if !self.pack_enabled() {
            return code::NO_PACK;
        }
        if files.is_empty() {
            return code::INVALID;
        }
        if files.len() > 1024 {
            return code::LIMIT;
        }
        // Validate every path before touching any state.
        let mut rels = Vec::with_capacity(files.len());
        for (path, _) in files {
            match crate::validate::check_pack_path(owner, path.as_ref()) {
                Ok(rel) => rels.push(rel.to_owned()),
                Err(c) => return c,
            }
        }
        // Icon-managed paths belong to the icons service: hold its registry while checking and
        // applying, so a registration can't slip in between (lock order: icons, then files).
        let icons = lock(&self.icons);
        let mut guard = self.files.write().unwrap_or_else(|e| e.into_inner());
        if rels
            .iter()
            .any(|rel| crate::icons::reserves(&icons, owner, rel))
        {
            return code::NOT_OWNER;
        }
        // The last occurrence of a path in the batch wins; the others do not exist for it.
        let mut last: BTreeMap<&str, usize> = BTreeMap::new();
        for (i, (path, _)) in files.iter().enumerate() {
            last.insert(path.as_ref(), i);
        }
        let mut total: u64 = guard.map.values().map(|d| d.len() as u64).sum();
        let mut changed = false;
        let mut batch: Vec<(String, Arc<[u8]>)> = Vec::with_capacity(last.len());
        for (i, (path, data)) in files.iter().enumerate() {
            let full = path.as_ref();
            if last.get(full) != Some(&i) {
                continue;
            }
            let data: Arc<[u8]> = Arc::from(data.as_ref());
            match guard.map.get(full) {
                Some(old) if old.as_ref() == data.as_ref() => continue,
                Some(old) => {
                    total = total.saturating_sub(old.len() as u64);
                }
                None => {}
            }
            total = total.saturating_add(data.len() as u64);
            changed = true;
            batch.push((full.to_owned(), data));
        }
        if !changed {
            return code::UNCHANGED;
        }
        if total > self.settings.max_pack_bytes as u64 {
            return code::TOO_LARGE;
        }
        for (path, data) in batch {
            guard.map.insert(path, data);
        }
        guard.generation.fetch_add(1, Ordering::AcqRel);
        drop(guard);
        self.mark_changed();
        code::OK
    }

    /// Removes one file of `owner`.
    pub(crate) fn pack_remove(&self, owner: &str, path: &str) -> u32 {
        if let Err(code) = crate::validate::check_owner(owner) {
            return code;
        }
        if !self.pack_enabled() {
            return code::NO_PACK;
        }
        let rel = match crate::validate::check_pack_path(owner, path) {
            Ok(rel) => rel.to_owned(),
            Err(c) => return c,
        };
        let icons = lock(&self.icons);
        let mut guard = self.files.write().unwrap_or_else(|e| e.into_inner());
        if crate::icons::reserves(&icons, owner, &rel) {
            return code::NOT_OWNER;
        }
        if guard.map.remove(path).is_none() {
            return code::NOT_FOUND;
        }
        guard.generation.fetch_add(1, Ordering::AcqRel);
        drop(guard);
        self.mark_changed();
        code::OK
    }

    /// Removes every file of `owner` (`assets/<owner>/...`).
    pub(crate) fn pack_clear(&self, owner: &str) -> u32 {
        if let Err(code) = crate::validate::check_owner(owner) {
            return code;
        }
        if !self.pack_enabled() {
            return code::NO_PACK;
        }
        let prefix = format!("assets/{owner}/");
        // Files the icons service manages belong to it: `clear` leaves them alone (its own
        // `clear` removes them). Lock order here is icons → files, as in icon registration.
        let icons = lock(&self.icons);
        let mut guard = self.files.write().unwrap_or_else(|e| e.into_inner());
        let before = guard.map.len();
        guard
            .map
            .retain(|path, _| match path.strip_prefix(&prefix) {
                // Keep only what the icons service manages.
                Some(rel) => crate::icons::reserves(&icons, owner, rel),
                None => true,
            });
        drop(icons);
        if guard.map.len() == before {
            return code::UNCHANGED;
        }
        guard.generation.fetch_add(1, Ordering::AcqRel);
        drop(guard);
        self.mark_changed();
        code::OK
    }

    /// Applies puts and removes on behalf of the icons service. Paths are already built by the
    /// core (`assets/<owner>/...`) and are not checked against icon reservations. Returns
    /// `TOO_LARGE` without applying anything when the pack would outgrow the limit.
    pub(crate) fn pack_apply_owned(
        &self,
        _owner: &str,
        puts: &[(String, Arc<[u8]>)],
        removes: &[String],
    ) -> Result<(), u32> {
        let mut guard = self.files.write().unwrap_or_else(|e| e.into_inner());
        let mut total: u64 = guard.map.values().map(|d| d.len() as u64).sum();
        let mut changed = false;
        let mut final_len: BTreeMap<&str, u64> = BTreeMap::new();
        for path in removes {
            if guard.map.contains_key(path) {
                changed = true;
                if let Some(old) = guard.map.get(path) {
                    total = total.saturating_sub(old.len() as u64);
                }
                final_len.insert(path.as_str(), 0);
            }
        }
        for (path, data) in puts {
            let same = guard
                .map
                .get(path)
                .is_some_and(|old| old.as_ref() == data.as_ref());
            if same {
                continue;
            }
            changed = true;
            let old_len = guard.map.get(path).map_or(0, |o| o.len() as u64);
            // A file both removed and put: its old size is counted once.
            let removed_len = final_len.get(path.as_str()).copied().unwrap_or(0);
            let subtract = if removed_len > 0 { 0 } else { old_len };
            total = total.saturating_sub(subtract);
            total = total.saturating_add(data.len() as u64);
            final_len.insert(path.as_str(), data.len() as u64);
        }
        if !changed {
            return Ok(());
        }
        if total > self.settings.max_pack_bytes as u64 {
            return Err(code::TOO_LARGE);
        }
        for path in removes {
            guard.map.remove(path);
        }
        for (path, data) in puts {
            guard.map.insert(path.clone(), Arc::clone(data));
        }
        guard.generation.fetch_add(1, Ordering::AcqRel);
        drop(guard);
        self.mark_changed();
        Ok(())
    }

    /// Fills the `PackInfo` record the caller passes, writing only within its `size`.
    ///
    /// # Safety
    ///
    /// `out` is null or points to a writable [`PackInfo`] whose `size` field is readable and
    /// says how many bytes the caller allocated.
    pub(crate) unsafe fn pack_info_into(&self, out: *mut PackInfo) -> u32 {
        if out.is_null() {
            return code::INVALID;
        }
        // SAFETY: the caller guarantees a readable record with its `size`.
        let size = unsafe { (*out).size as usize };
        if size < 8 {
            return code::INVALID;
        }
        let mut info = PackInfo {
            size: size_of::<PackInfo>() as u32,
            state: pack_info_state::OFF,
            revision: 0,
            files: 0,
            bytes: 0,
            sha1: [0; 40],
        };
        let built = lock(&self.built);
        info.state = built.state;
        info.revision = built.revision;
        if let Some(pack) = &built.current {
            info.files = pack.files;
            info.bytes = pack.bytes;
            if built.state == pack_info_state::READY {
                let bytes = pack.sha1.as_bytes();
                let n = bytes.len().min(40);
                info.sha1[..n].copy_from_slice(&bytes[..n]);
            }
        }
        let n = size.min(size_of::<PackInfo>());
        // SAFETY: both records are Plain Old Data and `n` stays inside both.
        unsafe {
            std::ptr::copy_nonoverlapping(&info as *const PackInfo as *const u8, out as *mut u8, n);
        }
        code::OK
    }
}

/// The builder thread: waits for the debounce, snapshots files and publishes a new pack.
pub(crate) fn run_build(shared: Arc<crate::Shared>) {
    loop {
        {
            let mut st = lock(&shared.rebuild);
            loop {
                if st.stopped || shared.stop.load(Ordering::Acquire) {
                    return;
                }
                let Some(changed_at) = st.changed_at else {
                    st = shared
                        .rebuild_cv
                        .wait(st)
                        .unwrap_or_else(|e| e.into_inner());
                    continue;
                };
                let due = changed_at + Duration::from_millis(st.delay_ms);
                let now = Instant::now();
                if now >= due {
                    break;
                }
                let (guard, _) = shared
                    .rebuild_cv
                    .wait_timeout(st, due - now)
                    .unwrap_or_else(|e| e.into_inner());
                st = guard;
            }
            st.changed_at = None;
            st.delay_ms = shared.settings.rebuild_delay_ms;
        }
        if shared.stop.load(Ordering::Acquire) {
            return;
        }
        shared.rebuild_once();
    }
}

impl super::Shared {
    /// Builds the pack from the current files and publishes it when its SHA-1 differs from the
    /// current one. Returns whether a new revision was published.
    pub(crate) fn rebuild_once(&self) -> bool {
        let started = Instant::now();
        let (generation, files) = {
            let guard = self.files.read().unwrap_or_else(|e| e.into_inner());
            (guard.generation.load(Ordering::Acquire), guard.map.clone())
        };
        if self.stopped() {
            return false;
        }
        let files_count = files.len() as u32;
        let bytes: u64 = files.values().map(|d| d.len() as u64).sum();
        let (zip, sha1) = build::zip_and_sha1(&files);
        if self.stopped() {
            return false;
        }
        if self.files_generation() != generation {
            // Files changed while zipping: the builder wakes again for the newer snapshot.
            return false;
        }
        let mut built = lock(&self.built);
        if built
            .current
            .as_ref()
            .is_some_and(|current| current.sha1 == sha1)
        {
            return false;
        }
        let zip_len = zip.len();
        built.revision += 1;
        let revision = built.revision;
        let pack = Arc::new(Pack {
            zip,
            sha1: sha1.clone(),
            revision,
            files: files_count,
            bytes,
        });
        if let Some(old) = built.current.replace(Arc::clone(&pack)) {
            built.retired.push_front(Retired {
                pack: old,
                retired_at: Instant::now(),
            });
        }
        built.state = pack_info_state::READY;
        prune_retired(
            &mut built.retired,
            self.settings.keep_versions,
            Instant::now(),
        );
        drop(built);
        self.broadcast.store(true, Ordering::Release);
        self.push_event(OutEvent::PackRebuilt {
            revision,
            sha1: sha1.clone(),
            files: files_count,
            bytes,
        });
        if revision == 1 {
            soulshale_plugin::info!(
                "resource pack built: {} KB ({} files, {} bytes), port {}, {} HTTP thread(s)",
                zip_len / 1024,
                files_count,
                bytes,
                self.settings.port,
                self.settings.threads
            );
        } else {
            soulshale_plugin::debug!(
                "resource pack rebuilt: revision {}, sha {}, {} files, {} bytes, {} ms",
                pack.revision,
                &sha1[..8],
                files_count,
                bytes,
                started.elapsed().as_millis()
            );
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::abi::{PackInfo, code, pack_info_state};
    use crate::settings::Settings;
    use crate::testutil::test_shared;

    fn settings() -> Settings {
        let s = Settings::parse(|_| None, |_| None, |_| None);
        Settings {
            port: 25565,
            rebuild_delay_ms: 0,
            ..s
        }
    }

    #[test]
    fn put_is_atomic_and_dedupes() {
        let sh = test_shared(settings());
        assert_eq!(
            sh.pack_put("plug", &[("assets/plug/a.txt", &b"one"[..])]),
            code::OK
        );
        assert_eq!(
            sh.pack_put("plug", &[("assets/plug/a.txt", &b"one"[..])]),
            code::UNCHANGED
        );
        assert_eq!(
            sh.pack_put("plug", &[("assets/plug/a.txt", &b"two"[..])]),
            code::OK
        );
        {
            let f = sh.files.read().unwrap();
            assert_eq!(&*f.map["assets/plug/a.txt"], b"two");
        }
        // A batch with one bad path applies nothing.
        let before = sh.files_generation();
        assert_eq!(
            sh.pack_put(
                "plug",
                &[
                    ("assets/plug/good.txt", &b"x"[..]),
                    ("assets/plug/../bad.txt", &b"y"[..]),
                ]
            ),
            code::BAD_PATH
        );
        assert_eq!(sh.files_generation(), before);
        assert!(
            !sh.files
                .read()
                .unwrap()
                .map
                .contains_key("assets/plug/good.txt")
        );
        // Paths of other owners and core namespaces are refused.
        assert_eq!(
            sh.pack_put("plug", &[("assets/other/x.txt", &b"x"[..])]),
            code::NOT_OWNER
        );
        assert_eq!(
            sh.pack_put("plug", &[("assets/minecraft/x.txt", &b"x"[..])]),
            code::NOT_OWNER
        );
        assert_eq!(
            sh.pack_put("plug", &[("pack.mcmeta", &b"x"[..])]),
            code::BAD_PATH
        );
        // Bad owners and empty batches.
        assert_eq!(
            sh.pack_put("Bad", &[("assets/Bad/x", &b"x"[..])]),
            code::INVALID
        );
        assert_eq!(
            sh.pack_put("minecraft", &[("assets/minecraft/x", &b"x"[..])]),
            code::NOT_OWNER
        );
        let empty: &[(&str, &[u8])] = &[];
        assert_eq!(sh.pack_put("plug", empty), code::INVALID);
        assert_eq!(
            sh.pack_put("plug", &[("assets/plug/x.txt", &b"x"[..])]),
            code::OK
        );
        // A repeated path in one batch: the last one wins.
        assert_eq!(
            sh.pack_put(
                "plug",
                &[
                    ("assets/plug/dup.txt", &b"first"[..]),
                    ("assets/plug/dup.txt", &b"second"[..]),
                ]
            ),
            code::OK
        );
        assert_eq!(
            &*sh.files.read().unwrap().map["assets/plug/dup.txt"],
            b"second"
        );
        // remove
        assert_eq!(sh.pack_remove("plug", "assets/plug/a.txt"), code::OK);
        assert_eq!(sh.pack_remove("plug", "assets/plug/a.txt"), code::NOT_FOUND);
        assert_eq!(
            sh.pack_remove("plug", "assets/other/x.txt"),
            code::NOT_OWNER
        );
        assert_eq!(sh.pack_remove("plug", "pack.mcmeta"), code::BAD_PATH);
    }

    #[test]
    fn clear_removes_only_the_owner() {
        let sh = test_shared(settings());
        assert_eq!(
            sh.pack_put(
                "a",
                &[
                    ("assets/a/x.txt", &b"1"[..]),
                    ("assets/a/dir/y.txt", &b"2"[..]),
                ]
            ),
            code::OK
        );
        assert_eq!(sh.pack_put("b", &[("assets/b/x.txt", &b"3"[..])]), code::OK);
        assert_eq!(sh.pack_clear("a"), code::OK);
        assert_eq!(sh.pack_clear("a"), code::UNCHANGED);
        {
            let f = sh.files.read().unwrap();
            assert!(f.map.keys().all(|k| !k.starts_with("assets/a/")));
            assert!(f.map.contains_key("assets/b/x.txt"));
            assert!(f.map.contains_key("pack.mcmeta"));
        }
        assert_eq!(sh.pack_clear("minecraft"), code::NOT_OWNER);
    }

    #[test]
    fn size_limit_and_no_pack() {
        let s = settings();
        let sh0 = test_shared(s.clone());
        let base: u64 = sh0
            .files
            .read()
            .unwrap()
            .map
            .values()
            .map(|d| d.len() as u64)
            .sum();
        let mut small = s.clone();
        small.max_pack_bytes = (base + 16) as usize;
        let sh = test_shared(small);
        let over = vec![1u8; 32];
        assert_eq!(
            sh.pack_put("plug", &[("assets/plug/big.bin", &over[..])]),
            code::TOO_LARGE
        );
        let fit = vec![1u8; 8];
        assert_eq!(
            sh.pack_put("plug", &[("assets/plug/fit.bin", &fit[..])]),
            code::OK
        );
        // Replacing counts only the difference: 8 bytes for 8 bytes still fits...
        let fit2 = vec![2u8; 8];
        assert_eq!(
            sh.pack_put("plug", &[("assets/plug/fit.bin", &fit2[..])]),
            code::OK
        );
        // ...and the rejected replacement leaves the old bytes in place.
        let over2 = vec![3u8; 17];
        assert_eq!(
            sh.pack_put("plug", &[("assets/plug/fit.bin", &over2[..])]),
            code::TOO_LARGE
        );
        assert_eq!(
            &*sh.files.read().unwrap().map["assets/plug/fit.bin"],
            &fit2[..]
        );
        // port = 0: nothing is stored, every change answers NO_PACK.
        let none = test_shared(Settings::parse(|_| None, |_| None, |_| None));
        assert_eq!(
            none.pack_put("plug", &[("assets/plug/a.txt", &b"x"[..])]),
            code::NO_PACK
        );
        assert_eq!(none.pack_remove("plug", "assets/plug/a.txt"), code::NO_PACK);
        assert_eq!(none.pack_clear("plug"), code::NO_PACK);
        assert!(
            !none
                .files
                .read()
                .unwrap()
                .map
                .keys()
                .any(|k| k.starts_with("assets/plug/"))
        );
    }

    #[test]
    fn info_respects_the_callers_size() {
        let sh = test_shared(settings());
        let mut buf = [0u8; size_of::<PackInfo>()];
        // Before the first build: BUILDING, no sha yet.
        unsafe { (*(buf.as_mut_ptr() as *mut PackInfo)).size = size_of::<PackInfo>() as u32 };
        assert_eq!(
            unsafe { sh.pack_info_into(buf.as_mut_ptr() as *mut PackInfo) },
            code::OK
        );
        let info: PackInfo = unsafe { std::ptr::read(buf.as_ptr() as *const PackInfo) };
        assert_eq!(info.state, pack_info_state::BUILDING);
        assert_eq!(info.revision, 0);
        assert_eq!(info.sha1, [0; 40]);
        // After a build: READY with the sha1, files and bytes.
        assert!(sh.rebuild_once());
        let mut full = [0u8; size_of::<PackInfo>()];
        unsafe { (*(full.as_mut_ptr() as *mut PackInfo)).size = size_of::<PackInfo>() as u32 };
        assert_eq!(
            unsafe { sh.pack_info_into(full.as_mut_ptr() as *mut PackInfo) },
            code::OK
        );
        let info: PackInfo = unsafe { std::ptr::read(full.as_ptr() as *const PackInfo) };
        assert_eq!(info.state, pack_info_state::READY);
        assert_eq!(info.revision, 1);
        let pack = sh.current_pack().unwrap();
        assert_eq!(&info.sha1[..], pack.sha1.as_bytes());
        assert_eq!(info.files as usize, sh.files.read().unwrap().map.len());
        assert_eq!(info.bytes, pack.bytes);
        // A smaller caller record: only the first 8 bytes (size + state) are written.
        let mut small = [0xAAu8; size_of::<PackInfo>()];
        unsafe { (*(small.as_mut_ptr() as *mut PackInfo)).size = 8 };
        assert_eq!(
            unsafe { sh.pack_info_into(small.as_mut_ptr() as *mut PackInfo) },
            code::OK
        );
        assert_eq!(
            u32::from_ne_bytes(small[4..8].try_into().unwrap()),
            pack_info_state::READY
        );
        assert!(small[8..].iter().all(|b| *b == 0xAA));
        // Too small and null.
        let mut tiny = [0u8; 8];
        unsafe { (*(tiny.as_mut_ptr() as *mut PackInfo)).size = 7 };
        assert_eq!(
            unsafe { sh.pack_info_into(tiny.as_mut_ptr() as *mut PackInfo) },
            code::INVALID
        );
        assert_eq!(
            unsafe { sh.pack_info_into(std::ptr::null_mut()) },
            code::INVALID
        );
        // port = 0: OFF.
        let none = test_shared(Settings::parse(|_| None, |_| None, |_| None));
        let mut off = [0u8; size_of::<PackInfo>()];
        unsafe { (*(off.as_mut_ptr() as *mut PackInfo)).size = size_of::<PackInfo>() as u32 };
        assert_eq!(
            unsafe { none.pack_info_into(off.as_mut_ptr() as *mut PackInfo) },
            code::OK
        );
        assert_eq!(
            unsafe { (*(off.as_ptr() as *const PackInfo)).state },
            pack_info_state::OFF
        );
    }

    #[test]
    fn clear_leaves_icon_files() {
        let sh = test_shared(settings());
        let png = crate::testutil::png_rgba(4, 4, [1, 2, 3, 255]);
        sh.icons_register("plug", "icons", "gem", &png, 4).unwrap();
        assert_eq!(
            sh.pack_put("plug", &[("assets/plug/notes.txt", &b"x"[..])]),
            code::OK
        );
        assert_eq!(sh.pack_clear("plug"), code::OK);
        {
            let files = sh.files.read().unwrap();
            assert!(!files.map.contains_key("assets/plug/notes.txt"));
            assert!(files.map.contains_key("assets/plug/font/icons.json"));
            assert!(
                files
                    .map
                    .contains_key("assets/plug/textures/ui/icons/gem.png")
            );
        }
        // Only icon-managed files are left: nothing to clear.
        assert_eq!(sh.pack_clear("plug"), code::UNCHANGED);
        // The icons service's own clear removes them.
        assert!(sh.icons_clear("plug").unwrap());
        assert_eq!(sh.pack_clear("plug"), code::UNCHANGED);
    }

    #[test]
    fn rebuild_dedupes_and_retires() {
        let sh = test_shared(settings());
        assert!(sh.rebuild_once());
        let first = sh.current_pack().unwrap();
        assert_eq!(first.revision, 1);
        // Nothing changed: no new revision, no new event.
        assert!(!sh.rebuild_once());
        assert_eq!(sh.current_pack().unwrap().revision, 1);
        // A real change: one new revision and one pack_rebuilt event.
        assert_eq!(
            sh.pack_put("plug", &[("assets/plug/a.txt", &b"x"[..])]),
            code::OK
        );
        assert!(sh.rebuild_once());
        let second = sh.current_pack().unwrap();
        assert_eq!(second.revision, 2);
        {
            let outbox = lock(&sh.outbox);
            let rebuilds: Vec<_> = outbox
                .iter()
                .filter(|e| matches!(e, OutEvent::PackRebuilt { .. }))
                .collect();
            assert_eq!(rebuilds.len(), 2);
            assert!(matches!(
                rebuilds[1],
                OutEvent::PackRebuilt { revision: 2, .. }
            ));
        }
        // Same bytes put: UNCHANGED, revision stays.
        assert_eq!(
            sh.pack_put("plug", &[("assets/plug/a.txt", &b"x"[..])]),
            code::UNCHANGED
        );
        assert!(!sh.rebuild_once());
        assert_eq!(sh.current_pack().unwrap().revision, 2);
        // Both versions are findable by their short hash.
        {
            let built = lock(&sh.built);
            assert!(built.find(&first.sha1[..8]).is_some());
            assert!(built.find(&second.sha1[..8]).is_some());
            assert_eq!(built.retired.len(), 1);
        }
        // keep-versions = 2: current + one old; past the 60 s grace, the older one goes.
        assert_eq!(
            sh.pack_put("plug", &[("assets/plug/b.txt", &b"y"[..])]),
            code::OK
        );
        assert!(sh.rebuild_once());
        let third = sh.current_pack().unwrap();
        {
            let mut built = lock(&sh.built);
            let future = Instant::now() + Duration::from_secs(120);
            prune_retired(&mut built.retired, 2, future);
            assert_eq!(built.retired.len(), 1);
            assert!(built.find(&second.sha1[..8]).is_some());
            assert!(built.find(&first.sha1[..8]).is_none());
            assert!(built.find(&third.sha1[..8]).is_some());
        }
    }
}
