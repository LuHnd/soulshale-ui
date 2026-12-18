//! Text in the top-left corner of the screen, for any plugin, and one resource pack for all of
//! them.
//!
//! Minecraft has no HUD a server can draw on. This plugin puts each line of text in a boss bar
//! only its player sees, and its resource pack hides the bars and moves their text to the
//! corner (`assets/text.vsh`). Other plugins use the `soulshale-hud` service ([`Hud`]); players
//! without the pack see none of it.
//!
//! - `pack`: the resource pack and its HTTP server.
//! - `text`: measuring, wrapping and marking the lines.
//! - `panel`: the boss bars of each player.

mod pack;
mod panel;
mod text;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};
use std::thread::JoinHandle;
use std::time::Instant;

use soulshale_plugin::prelude::*;
use soulshale_plugin::{Concurrent, abi};

use pack::Pack;
use panel::Panel;
use text::Glyphs;

/// The `soulshale-hud` service, version 1. A plugin that uses it copies this table and finds it
/// with `soulshale_plugin::find_service::<Hud>("soulshale-hud")` once enabled; it is valid while
/// the server runs. Strings are UTF-8. Calls are safe from any thread.
#[repr(C)]
pub struct Hud {
    /// Adds or replaces a file of the resource pack, under `assets/`. The pack is rebuilt and
    /// offered again a second after the last change.
    pub add_file:
        unsafe extern "C" fn(path: *const u8, path_len: usize, data: *const u8, data_len: usize),
    /// Replaces the lines a plugin shows a player under its key: a JSON array of text
    /// components. Only `text`, `extra`, `color`, `font`, `bold`, `italic`, `underlined` and
    /// `strikethrough` count. `[]` removes them.
    pub set_lines: unsafe extern "C" fn(
        player_hi: u64,
        player_lo: u64,
        key: *const u8,
        key_len: usize,
        lines: *const u8,
        lines_len: usize,
    ),
    /// 1 when the player loaded the pack, else 0.
    pub has_pack: unsafe extern "C" fn(player_hi: u64, player_lo: u64) -> u32,
}

static TABLE: Hud = Hud {
    add_file,
    set_lines,
    has_pack,
};

/// The enabled plugin, for the service's calls.
static SHARED: RwLock<Option<Arc<Shared>>> = RwLock::new(None);

/// Runs `f` on the enabled plugin; a panic stays on this side of the call.
fn with<T: Default>(f: impl FnOnce(&Shared) -> T) -> T {
    let shared = SHARED
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    shared
        .and_then(|s| catch_unwind(AssertUnwindSafe(|| f(&s))).ok())
        .unwrap_or_default()
}

/// # Safety
///
/// `ptr` points to `len` readable bytes, or `len` is 0.
unsafe fn bytes<'a>(ptr: *const u8, len: usize) -> &'a [u8] {
    if len == 0 || ptr.is_null() {
        &[]
    } else {
        // SAFETY: guaranteed by the caller.
        unsafe { std::slice::from_raw_parts(ptr, len) }
    }
}

unsafe extern "C" fn add_file(path: *const u8, path_len: usize, data: *const u8, data_len: usize) {
    // SAFETY: the caller passes valid buffers for the call.
    let (path, data) = unsafe { (bytes(path, path_len), bytes(data, data_len)) };
    let Ok(path) = std::str::from_utf8(path) else {
        return;
    };
    if !path.starts_with("assets/") || path.split('/').any(|p| p.is_empty() || p == "..") {
        soulshale_plugin::warn!("refused a pack file outside assets/: {path}");
        return;
    }
    with(|s| s.add_file(path.to_owned(), data.to_vec()));
}

unsafe extern "C" fn set_lines(
    player_hi: u64,
    player_lo: u64,
    key: *const u8,
    key_len: usize,
    lines: *const u8,
    lines_len: usize,
) {
    // SAFETY: the caller passes valid buffers for the call.
    let (key, lines) = unsafe { (bytes(key, key_len), bytes(lines, lines_len)) };
    let (Ok(key), Ok(lines)) = (std::str::from_utf8(key), std::str::from_utf8(lines)) else {
        return;
    };
    let player = Uuid {
        hi: player_hi,
        lo: player_lo,
    };
    with(|s| s.set_lines(player, key, lines));
}

unsafe extern "C" fn has_pack(player_hi: u64, player_lo: u64) -> u32 {
    with(|s| u32::from(lock(&s.loaded).contains(&(player_hi, player_lo))))
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `config.toml`, read once at load.
#[derive(Debug)]
struct Settings {
    port: u16,
    prompt: String,
    rows: usize,
    width: u32,
    /// Where the first line starts, in GUI pixels from the top-left corner.
    x: i64,
    y: i64,
    /// Distance between lines in GUI pixels.
    line: i64,
}

/// State shared by events, the pack's thread and the service. `panels` is locked before
/// `loaded`; other locks are taken one at a time.
struct Shared {
    settings: Settings,
    stop: AtomicBool,
    /// The pack's files by path.
    files: Mutex<BTreeMap<String, Vec<u8>>>,
    /// When a plugin last changed `files`, until the pack is rebuilt.
    changed: Mutex<Option<Instant>>,
    pack: Mutex<Option<Arc<Pack>>>,
    glyphs: Mutex<Glyphs>,
    /// Players who loaded the pack.
    loaded: Mutex<HashSet<(u64, u64)>>,
    panels: Mutex<HashMap<(u64, u64), Panel>>,
}

impl Shared {
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
}

struct Plugin {
    shared: Arc<Shared>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl ConcurrentPlugin for Plugin {
    fn load(load: &mut Load<Self, Concurrent>) -> Result<Self> {
        let config = load.config(include_str!("../config.toml"))?;
        let settings = Settings {
            port: u16::try_from(config.int("port").unwrap_or(0)).unwrap_or(0),
            prompt: config.string_or("prompt", ""),
            rows: usize::try_from(config.int("rows").unwrap_or(5).clamp(1, 20)).unwrap_or(5),
            width: u32::try_from(config.int("width").unwrap_or(250).clamp(50, 1000)).unwrap_or(250),
            x: config.int("x").unwrap_or(4).clamp(-1000, 1000),
            y: config.int("y").unwrap_or(4).clamp(-1000, 1000),
            line: config.int("line").unwrap_or(10).clamp(0, 100),
        };
        load.on::<event::PlayerJoin>().handle(|this, _ctx, e| {
            this.shared.push_pack(&Player::new(e.player()));
            Ok(())
        })?;
        load.on::<event::PlayerLeave>().handle(|this, _ctx, e| {
            let player = e.player();
            lock(&this.shared.loaded).remove(&(player.hi, player.lo));
            this.shared.drop_panel(player);
            Ok(())
        })?;
        load.on::<event::PlayerResourcePack>()
            .handle(|this, _ctx, e| {
                use abi::events::resource_pack_status as status;
                let raw = e.raw();
                if (raw.pack.hi, raw.pack.lo) != (pack::PACK_ID.hi, pack::PACK_ID.lo) {
                    return Ok(());
                }
                let shared = &this.shared;
                let key = (raw.player.hi, raw.player.lo);
                match raw.status {
                    status::SUCCESSFULLY_LOADED => lock(&shared.loaded).insert(key),
                    status::ACCEPTED | status::DOWNLOADED => return Ok(()),
                    _ => lock(&shared.loaded).remove(&key),
                };
                // Lines set before the pack loaded show now; without the pack they go.
                if let Some(panel) = lock(&shared.panels).get_mut(&key) {
                    shared.render(raw.player, panel);
                }
                Ok(())
            })?;
        let files = Mutex::new(pack::base_files(&settings));
        Ok(Plugin {
            shared: Arc::new(Shared {
                settings,
                files,
                stop: AtomicBool::new(false),
                changed: Mutex::new(Some(Instant::now())),
                pack: Mutex::new(None),
                glyphs: Mutex::new(Glyphs::new()),
                loaded: Mutex::new(HashSet::new()),
                panels: Mutex::new(HashMap::new()),
            }),
            thread: Mutex::new(None),
        })
    }

    fn enable(&self, _ctx: &Ctx<'_>) -> Result<()> {
        let shared = &self.shared;
        shared.stop.store(false, Ordering::Relaxed);
        shared.remove_bars();
        *SHARED.write().unwrap_or_else(PoisonError::into_inner) = Some(Arc::clone(shared));
        soulshale_plugin::provide_service("soulshale-hud", 1, &TABLE)?;
        if shared.settings.port == 0 {
            soulshale_plugin::warn!("port = 0: no resource pack, so no HUD");
            return Ok(());
        }
        let pack = Arc::clone(shared);
        let thread = std::thread::Builder::new()
            .name("hud-pack".into())
            .spawn(move || pack.run_pack())
            .map_err(|e| Error::msg(format!("cannot start the hud-pack thread: {e}")))?;
        *lock(&self.thread) = Some(thread);
        Ok(())
    }

    fn disable(&self, _ctx: &Ctx<'_>) -> Result<()> {
        let _ = soulshale_plugin::withdraw_service("soulshale-hud");
        *SHARED.write().unwrap_or_else(PoisonError::into_inner) = None;
        self.shared.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = lock(&self.thread).take() {
            let _ = thread.join();
        }
        self.shared.remove_bars();
        Ok(())
    }
}

soulshale_plugin::export_plugin!(concurrent Plugin);
