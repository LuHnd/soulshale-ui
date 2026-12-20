//! Server UI core for Soulshale plugins: a shared resource pack bus (`soulshale-ui-pack`),
//! HUD widgets (`soulshale-ui-hud`), bitmap icon fonts (`soulshale-ui-icons`), effects
//! (`soulshale-ui-fx`), menus and dialogs (`soulshale-ui-menu`), map canvases
//! (`soulshale-ui-map`) and the `soulshale-ui:*` events.

mod abi;
mod commands;
mod events;
mod fx;
mod hud;
mod icons;
mod map;
mod menu;
mod pack;
mod settings;
mod snbt;
mod spec;
mod text;
mod validate;

#[cfg(test)]
pub(crate) mod testutil;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, RwLock};
use std::thread::JoinHandle;
use std::time::Instant;

use soulshale_plugin::Concurrent;
use soulshale_plugin::prelude::*;
use soulshale_plugin::scheduler::TaskId;

use crate::abi::{
    PackFile, PackInfo, UiFx, UiHud, UiIcons, UiMap, UiMenu, UiPack, code, pack_info_state,
};
use crate::events::{EventKinds, OutEvent};
use crate::fx::FxState;
use crate::hud::HudState;
use crate::icons::IconRegistry;
use crate::map::MapState;
use crate::menu::MenuState;
use crate::pack::{Built, PackFiles, RebuildState};
use crate::settings::Settings;
use crate::text::Glyphs;

/// A player as a hashable key (`Uuid` is only `Clone + Copy`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct PlayerId(pub u64, pub u64);

impl PlayerId {
    pub(crate) fn uuid(self) -> Uuid {
        Uuid {
            hi: self.0,
            lo: self.1,
        }
    }
}

impl From<Uuid> for PlayerId {
    fn from(u: Uuid) -> PlayerId {
        PlayerId(u.hi, u.lo)
    }
}

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// State shared by the services, the threads, the events and the tick task.
pub(crate) struct Shared {
    pub(crate) settings: Settings,
    pub(crate) stop: AtomicBool,
    /// Whether pack changes are accepted (a listening HTTP server or a test).
    pub(crate) serving: AtomicBool,
    pub(crate) files: RwLock<PackFiles>,
    pub(crate) built: Mutex<Built>,
    pub(crate) rebuild: Mutex<RebuildState>,
    pub(crate) rebuild_cv: Condvar,
    pub(crate) glyphs: Mutex<Glyphs>,
    pub(crate) hud: Mutex<HudState>,
    pub(crate) icons: Mutex<IconRegistry>,
    pub(crate) fx: Mutex<FxState>,
    pub(crate) menu: Mutex<MenuState>,
    pub(crate) maps: Mutex<MapState>,
    pub(crate) outbox: Mutex<Vec<OutEvent>>,
    pub(crate) kinds: EventKinds,
    /// Players to offer the current pack to on the next tick.
    pub(crate) push: Mutex<Vec<PlayerId>>,
    /// Set after a rebuild: offer the new pack to every online player who didn't decline.
    pub(crate) broadcast: AtomicBool,
    pub(crate) warned_no_host: AtomicBool,
    pub(crate) warned_status: AtomicBool,
}

impl Shared {
    pub(crate) fn new(settings: Settings, kinds: EventKinds) -> Shared {
        let state = if settings.port == 0 {
            pack_info_state::OFF
        } else {
            pack_info_state::BUILDING
        };
        let files = PackFiles::new(pack::build::base_file_map(&settings));
        Shared {
            settings,
            stop: AtomicBool::new(false),
            serving: AtomicBool::new(false),
            files: RwLock::new(files),
            built: Mutex::new(Built {
                state,
                ..Built::default()
            }),
            rebuild: Mutex::new(RebuildState::default()),
            rebuild_cv: Condvar::new(),
            glyphs: Mutex::new(Glyphs::new()),
            hud: Mutex::new(HudState::default()),
            icons: Mutex::new(IconRegistry::default()),
            fx: Mutex::new(FxState::default()),
            menu: Mutex::new(MenuState::default()),
            maps: Mutex::new(MapState::default()),
            outbox: Mutex::new(Vec::new()),
            kinds,
            push: Mutex::new(Vec::new()),
            broadcast: AtomicBool::new(false),
            warned_no_host: AtomicBool::new(false),
            warned_status: AtomicBool::new(false),
        }
    }

    pub(crate) fn stopped(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }
}

#[derive(Default)]
struct Threads {
    task: Option<TaskId>,
    build: Option<JoinHandle<()>>,
    http: Option<pack::http::HttpHandles>,
}

pub(crate) struct Plugin {
    pub(crate) shared: Arc<Shared>,
    threads: Mutex<Threads>,
}

/// The enabled plugin, for the services' calls.
static SHARED: RwLock<Option<Arc<Shared>>> = RwLock::new(None);

impl ConcurrentPlugin for Plugin {
    fn load(load: &mut Load<Self, Concurrent>) -> Result<Self> {
        let config = load.config(include_str!("../config.toml"))?;
        let settings = Settings::from_config(&config);
        let kinds = EventKinds {
            pack_state: load.event_kind(events::EVENT_PACK_STATE)?,
            pack_rebuilt: load.event_kind(events::EVENT_PACK_REBUILT)?,
            hud_toggled: load.event_kind(events::EVENT_HUD_TOGGLED)?,
            menu_click: load.event_kind(events::EVENT_MENU_CLICK)?,
            menu_close: load.event_kind(events::EVENT_MENU_CLOSE)?,
            menu_submit: load.event_kind(events::EVENT_MENU_SUBMIT)?,
            dialog_action: load.event_kind(events::EVENT_DIALOG_ACTION)?,
        };
        let shared = Arc::new(Shared::new(settings, kinds));

        load.on::<event::PlayerJoin>().handle(|this, _ctx, e| {
            this.shared.on_join(PlayerId::from(e.player()));
            Ok(())
        })?;
        load.on::<event::PlayerLeave>().handle(|this, _ctx, e| {
            this.shared.on_leave(PlayerId::from(e.player()));
            Ok(())
        })?;
        load.on::<event::PlayerResourcePack>()
            .handle(|this, _ctx, e| {
                let pack = e.pack();
                if (pack.hi, pack.lo) != (pack::build::PACK_ID.hi, pack::build::PACK_ID.lo) {
                    return Ok(());
                }
                this.shared
                    .on_resource_pack(PlayerId::from(e.player()), e.status());
                Ok(())
            })?;
        // Interactive UI: the core's menus are read-only; clicks, drags and closes are routed
        // to the menu service, and dialog buttons arrive as PlayerCustomClick.
        load.on::<event::InventoryClick>()
            .priority(Priority::LOWEST)
            .nested()
            .handle(|this, _ctx, e| {
                let cancel = this.shared.menu_click(
                    e.player(),
                    e.menu_type(),
                    e.slot(),
                    e.button(),
                    e.click(),
                );
                if cancel {
                    e.cancel();
                }
                Ok(())
            })?;
        load.on::<event::InventoryDrag>()
            .priority(Priority::LOWEST)
            .nested()
            .handle(|this, _ctx, e| {
                if this
                    .shared
                    .menu_drag(PlayerId::from(e.player()), e.menu_type())
                {
                    e.cancel();
                }
                Ok(())
            })?;
        load.on::<event::InventoryClose>()
            .nested()
            .handle(|this, _ctx, e| {
                this.shared.menu_closed(
                    PlayerId::from(e.player()),
                    e.menu_type(),
                    e.container(),
                    e.flags(),
                );
                Ok(())
            })?;
        load.on::<event::PlayerCustomClick>()
            .nested()
            .handle(|this, _ctx, e| {
                this.shared
                    .dialog_custom_click(e.player(), e.id(), e.payload());
                Ok(())
            })?;
        load.permission("soulshale-ui.use", PermissionDefault::True)?;
        load.command(commands::hud_command())?;
        load.command(commands::ui_command())?;

        Ok(Plugin {
            shared,
            threads: Mutex::new(Threads::default()),
        })
    }

    fn enable(&self, _ctx: &Ctx<'_>) -> Result<()> {
        let shared = &self.shared;
        shared.stop.store(false, Ordering::Release);
        hud::render::remove_all_bars();
        {
            lock(&shared.hud).players.clear();
            lock(&shared.fx).players.clear();
            lock(&shared.menu).by_player.clear();
            lock(&shared.maps).maps.clear();
        }
        lock(&shared.outbox).clear();
        lock(&shared.push).clear();
        shared.broadcast.store(false, Ordering::Release);

        *SHARED.write().unwrap_or_else(PoisonError::into_inner) = Some(Arc::clone(shared));
        let mut provided: Vec<&'static str> = Vec::new();
        let tables: [(&'static str, Result<(), Error>); 6] = [
            (
                "soulshale-ui-pack",
                soulshale_plugin::provide_service("soulshale-ui-pack", 1, &PACK_TABLE),
            ),
            (
                "soulshale-ui-hud",
                soulshale_plugin::provide_service("soulshale-ui-hud", 2, &HUD_TABLE),
            ),
            (
                "soulshale-ui-icons",
                soulshale_plugin::provide_service("soulshale-ui-icons", 2, &ICONS_TABLE),
            ),
            (
                "soulshale-ui-fx",
                soulshale_plugin::provide_service("soulshale-ui-fx", 1, &FX_TABLE),
            ),
            (
                "soulshale-ui-menu",
                soulshale_plugin::provide_service("soulshale-ui-menu", 1, &MENU_TABLE),
            ),
            (
                "soulshale-ui-map",
                soulshale_plugin::provide_service("soulshale-ui-map", 1, &MAP_TABLE),
            ),
        ];
        for (name, result) in tables {
            if let Err(e) = result {
                for done in provided {
                    let _ = soulshale_plugin::withdraw_service(done);
                }
                *SHARED.write().unwrap_or_else(PoisonError::into_inner) = None;
                return Err(Error::msg(format!("cannot provide {name}: {e}")));
            }
            provided.push(name);
        }

        let rollback = |provided: &[&'static str]| {
            for done in provided {
                let _ = soulshale_plugin::withdraw_service(done);
            }
            *SHARED.write().unwrap_or_else(PoisonError::into_inner) = None;
            shared.stop.store(true, Ordering::Release);
            shared.serving.store(false, Ordering::Release);
            lock(&shared.built).state = pack_info_state::OFF;
        };

        // Pack server and builder (only when a port is configured).
        if shared.settings.port == 0 {
            soulshale_plugin::warn!(
                "port = 0: resource pack disabled, HUD bars cannot be shown (fallbacks still work)"
            );
            lock(&shared.built).state = pack_info_state::OFF;
        } else {
            match pack::http::bind(shared) {
                Err(e) => {
                    soulshale_plugin::warn!(
                        "cannot serve the resource pack on {}:{}: {e}",
                        shared.settings.bind,
                        shared.settings.port
                    );
                    lock(&shared.built).state = pack_info_state::OFF;
                }
                Ok(listener) => {
                    shared.serving.store(true, Ordering::Release);
                    {
                        let mut built = lock(&shared.built);
                        built.state = if built.current.is_some() {
                            pack_info_state::READY
                        } else {
                            pack_info_state::BUILDING
                        };
                    }
                    {
                        let mut st = lock(&shared.rebuild);
                        st.stopped = false;
                        st.changed_at = Some(Instant::now());
                        st.delay_ms = 0;
                    }
                    shared.rebuild_cv.notify_all();
                    let build_shared = Arc::clone(shared);
                    let build = match std::thread::Builder::new()
                        .name("hud-build".into())
                        .spawn(move || pack::run_build(build_shared))
                    {
                        Ok(handle) => handle,
                        Err(e) => {
                            rollback(&provided);
                            return Err(Error::msg(format!(
                                "cannot start the hud-build thread: {e}"
                            )));
                        }
                    };
                    let http = match pack::http::start(shared, listener) {
                        Ok(http) => http,
                        Err(e) => {
                            shared.stop.store(true, Ordering::Release);
                            shared.serving.store(false, Ordering::Release);
                            {
                                let mut st = lock(&shared.rebuild);
                                st.stopped = true;
                            }
                            shared.rebuild_cv.notify_all();
                            let _ = build.join();
                            rollback(&provided);
                            return Err(Error::msg(format!(
                                "cannot start the pack HTTP threads: {e}"
                            )));
                        }
                    };
                    let mut threads = lock(&self.threads);
                    threads.build = Some(build);
                    threads.http = Some(http);
                }
            }
        }

        // The tick task: events, pack offers and the HUD flush.
        let tick_shared = Arc::clone(shared);
        let task = match scheduler::every(Owner::Global, 0, 1, move |ctx| {
            tick_shared.tick(ctx);
            Ok(())
        }) {
            Ok(task) => task,
            Err(e) => {
                shared.stop.store(true, Ordering::Release);
                shared.serving.store(false, Ordering::Release);
                {
                    let mut st = lock(&shared.rebuild);
                    st.stopped = true;
                }
                shared.rebuild_cv.notify_all();
                let threads = std::mem::take(&mut *lock(&self.threads));
                if let Some(handle) = threads.build {
                    let _ = handle.join();
                }
                if let Some(http) = threads.http {
                    http.join();
                }
                rollback(&provided);
                return Err(e);
            }
        };
        lock(&self.threads).task = Some(task);

        // Players already online (after a re-enable) get fresh HUD entries and a pack offer.
        if let Ok(players) = Player::online() {
            let uuids: Vec<Uuid> = players.iter().map(|p| p.uuid()).collect();
            shared.adopt_online(&uuids);
        }
        Ok(())
    }

    fn disable(&self, _ctx: &Ctx<'_>) -> Result<()> {
        let shared = &self.shared;
        for name in [
            "soulshale-ui-pack",
            "soulshale-ui-hud",
            "soulshale-ui-icons",
            "soulshale-ui-fx",
            "soulshale-ui-menu",
            "soulshale-ui-map",
        ] {
            let _ = soulshale_plugin::withdraw_service(name);
        }
        *SHARED.write().unwrap_or_else(PoisonError::into_inner) = None;
        shared.stop.store(true, Ordering::Release);
        shared.serving.store(false, Ordering::Release);
        let threads = std::mem::take(&mut *lock(&self.threads));
        if let Some(task) = threads.task {
            let _ = task.cancel();
        }
        {
            let mut st = lock(&shared.rebuild);
            st.stopped = true;
            st.changed_at = None;
        }
        shared.rebuild_cv.notify_all();
        if let Some(handle) = threads.build {
            let _ = handle.join();
        }
        if let Some(http) = threads.http {
            http.join();
        }
        hud::render::remove_all_bars();
        shared.fx_reset();
        shared.menu_reset();
        shared.map_reset();
        lock(&shared.outbox).clear();
        lock(&shared.push).clear();
        lock(&shared.hud).players.clear();
        lock(&shared.built).state = pack_info_state::OFF;
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------------
// ABI helpers

/// Reads `len` bytes at `ptr`; null with a non-zero length is `INVALID`.
unsafe fn raw_bytes<'a>(ptr: *const u8, len: usize) -> Result<&'a [u8], u32> {
    if len == 0 {
        return Ok(&[]);
    }
    if ptr.is_null() {
        return Err(code::INVALID);
    }
    // SAFETY: the caller of the service passes readable buffers for the duration of the call.
    Ok(unsafe { std::slice::from_raw_parts(ptr, len) })
}

unsafe fn raw_str<'a>(ptr: *const u8, len: usize) -> Result<&'a str, u32> {
    let bytes = unsafe { raw_bytes(ptr, len) }?;
    crate::validate::utf8(bytes)
}

/// Runs `f` on the enabled shared state; `DISABLED` when the plugin isn't enabled and `INTERNAL`
/// when it panics.
fn with_code(f: impl FnOnce(&Shared) -> u32) -> u32 {
    let shared = SHARED
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    let Some(shared) = shared else {
        return code::DISABLED;
    };
    match catch_unwind(AssertUnwindSafe(|| f(&shared))) {
        Ok(c) => c,
        Err(_) => {
            soulshale_plugin::warn!("internal panic in a service call");
            code::INTERNAL
        }
    }
}

fn with_value(f: impl FnOnce(&Shared) -> u32) -> u32 {
    let shared = SHARED
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    let Some(shared) = shared else {
        return 0;
    };
    catch_unwind(AssertUnwindSafe(|| f(&shared))).unwrap_or_else(|_| {
        soulshale_plugin::warn!("internal panic in a service call");
        0
    })
}

// ---------------------------------------------------------------------------------------------
// `soulshale-ui-pack` v1

unsafe extern "C" fn pack_put_abi(
    owner: *const u8,
    owner_len: usize,
    files: *const PackFile,
    count: usize,
) -> u32 {
    let owner = match unsafe { raw_str(owner, owner_len) } {
        Ok(owner) => owner,
        Err(c) => return c,
    };
    if count == 0 {
        return code::INVALID;
    }
    if count > 1024 {
        return code::LIMIT;
    }
    if files.is_null() {
        return code::INVALID;
    }
    // SAFETY: the caller passes `count` records.
    let records = unsafe { std::slice::from_raw_parts(files, count) };
    let mut entries: Vec<(&str, &[u8])> = Vec::with_capacity(count);
    for record in records {
        let path = match unsafe { raw_str(record.path, record.path_len) } {
            Ok(path) => path,
            Err(c) => return c,
        };
        let data = match unsafe { raw_bytes(record.data, record.data_len) } {
            Ok(data) => data,
            Err(c) => return c,
        };
        entries.push((path, data));
    }
    with_code(|s| s.pack_put(owner, &entries))
}

unsafe extern "C" fn pack_remove_abi(
    owner: *const u8,
    owner_len: usize,
    path: *const u8,
    path_len: usize,
) -> u32 {
    let (owner, path) = unsafe { (raw_str(owner, owner_len), raw_str(path, path_len)) };
    let (Ok(owner), Ok(path)) = (owner, path) else {
        return code::INVALID;
    };
    with_code(|s| s.pack_remove(owner, path))
}

unsafe extern "C" fn pack_clear_abi(owner: *const u8, owner_len: usize) -> u32 {
    let owner = match unsafe { raw_str(owner, owner_len) } {
        Ok(owner) => owner,
        Err(c) => return c,
    };
    with_code(|s| s.pack_clear(owner))
}

unsafe extern "C" fn pack_info_abi(out: *mut PackInfo) -> u32 {
    with_code(|s| unsafe { s.pack_info_into(out) })
}

static PACK_TABLE: UiPack = UiPack {
    put: pack_put_abi,
    remove: pack_remove_abi,
    clear: pack_clear_abi,
    info: pack_info_abi,
};

// ---------------------------------------------------------------------------------------------
// `soulshale-ui-hud` v2 (the same table; version 2 adds `trim` to widget specs)

unsafe extern "C" fn hud_set_widget_abi(
    player_hi: u64,
    player_lo: u64,
    owner: *const u8,
    owner_len: usize,
    key: *const u8,
    key_len: usize,
    spec_json: *const u8,
    spec_len: usize,
) -> u32 {
    let (owner, key) = unsafe { (raw_str(owner, owner_len), raw_str(key, key_len)) };
    let spec = unsafe { raw_bytes(spec_json, spec_len) };
    let (Ok(owner), Ok(key), Ok(spec)) = (owner, key, spec) else {
        return code::INVALID;
    };
    with_code(|s| s.hud_set_widget(PlayerId(player_hi, player_lo), owner, key, spec))
}

unsafe extern "C" fn hud_remove_widget_abi(
    player_hi: u64,
    player_lo: u64,
    owner: *const u8,
    owner_len: usize,
    key: *const u8,
    key_len: usize,
) -> u32 {
    let (owner, key) = unsafe { (raw_str(owner, owner_len), raw_str(key, key_len)) };
    let (Ok(owner), Ok(key)) = (owner, key) else {
        return code::INVALID;
    };
    with_code(|s| s.hud_remove_widget(PlayerId(player_hi, player_lo), owner, key))
}

unsafe extern "C" fn hud_set_visible_abi(
    player_hi: u64,
    player_lo: u64,
    owner: *const u8,
    owner_len: usize,
    key: *const u8,
    key_len: usize,
    visible: u32,
) -> u32 {
    let (owner, key) = unsafe { (raw_str(owner, owner_len), raw_str(key, key_len)) };
    let (Ok(owner), Ok(key)) = (owner, key) else {
        return code::INVALID;
    };
    with_code(|s| s.hud_set_visible(PlayerId(player_hi, player_lo), owner, key, visible))
}

unsafe extern "C" fn hud_clear_owner_abi(
    player_hi: u64,
    player_lo: u64,
    owner: *const u8,
    owner_len: usize,
) -> u32 {
    let owner = match unsafe { raw_str(owner, owner_len) } {
        Ok(owner) => owner,
        Err(c) => return c,
    };
    with_code(|s| s.hud_clear_owner(PlayerId(player_hi, player_lo), owner))
}

unsafe extern "C" fn hud_measure_abi(
    lines_json: *const u8,
    lines_len: usize,
    width: u32,
    out: *mut crate::abi::Measure,
) -> u32 {
    let lines = match unsafe { raw_bytes(lines_json, lines_len) } {
        Ok(lines) => lines,
        Err(c) => return c,
    };
    with_code(|s| unsafe { s.hud_measure(lines, width, out) })
}

unsafe extern "C" fn hud_pack_state_abi(player_hi: u64, player_lo: u64) -> u32 {
    with_value(|s| s.hud_pack_state(PlayerId(player_hi, player_lo)))
}

unsafe extern "C" fn hud_set_enabled_abi(player_hi: u64, player_lo: u64, enabled: u32) -> u32 {
    with_code(|s| s.hud_set_enabled(PlayerId(player_hi, player_lo), enabled != 0))
}

unsafe extern "C" fn hud_enabled_abi(player_hi: u64, player_lo: u64) -> u32 {
    with_value(|s| u32::from(s.hud_enabled(PlayerId(player_hi, player_lo))))
}

static HUD_TABLE: UiHud = UiHud {
    set_widget: hud_set_widget_abi,
    remove_widget: hud_remove_widget_abi,
    set_visible: hud_set_visible_abi,
    clear_owner: hud_clear_owner_abi,
    measure: hud_measure_abi,
    pack_state: hud_pack_state_abi,
    set_hud_enabled: hud_set_enabled_abi,
    hud_enabled: hud_enabled_abi,
};

// ---------------------------------------------------------------------------------------------
// `soulshale-ui-icons` v2 (v1 prefix + `register_ascent`)

#[allow(clippy::too_many_arguments)]
unsafe fn icons_register_common(
    owner: *const u8,
    owner_len: usize,
    font: *const u8,
    font_len: usize,
    name: *const u8,
    name_len: usize,
    png: *const u8,
    png_len: usize,
    height: u32,
    ascent: Option<u32>,
    out_char: *mut u32,
) -> u32 {
    if out_char.is_null() {
        return code::INVALID;
    }
    let (owner, font, name) = unsafe {
        (
            raw_str(owner, owner_len),
            raw_str(font, font_len),
            raw_str(name, name_len),
        )
    };
    let png = unsafe { raw_bytes(png, png_len) };
    let (Ok(owner), Ok(font), Ok(name), Ok(png)) = (owner, font, name, png) else {
        return code::INVALID;
    };
    with_code(|s| {
        let result = match ascent {
            Some(ascent) => s.icons_register_ascent(owner, font, name, png, height, ascent),
            None => s.icons_register(owner, font, name, png, height),
        };
        match result {
            Ok((cp, changed)) => {
                // SAFETY: checked non-null above.
                unsafe {
                    *out_char = cp;
                }
                if changed { code::OK } else { code::UNCHANGED }
            }
            Err(c) => c,
        }
    })
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn icons_register_abi(
    owner: *const u8,
    owner_len: usize,
    font: *const u8,
    font_len: usize,
    name: *const u8,
    name_len: usize,
    png: *const u8,
    png_len: usize,
    height: u32,
    out_char: *mut u32,
) -> u32 {
    // SAFETY: the pointers are passed through unchanged from the caller.
    unsafe {
        icons_register_common(
            owner, owner_len, font, font_len, name, name_len, png, png_len, height, None, out_char,
        )
    }
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn icons_register_ascent_abi(
    owner: *const u8,
    owner_len: usize,
    font: *const u8,
    font_len: usize,
    name: *const u8,
    name_len: usize,
    png: *const u8,
    png_len: usize,
    height: u32,
    ascent: u32,
    out_char: *mut u32,
) -> u32 {
    // SAFETY: the pointers are passed through unchanged from the caller.
    unsafe {
        icons_register_common(
            owner,
            owner_len,
            font,
            font_len,
            name,
            name_len,
            png,
            png_len,
            height,
            Some(ascent),
            out_char,
        )
    }
}

unsafe extern "C" fn icons_remove_abi(
    owner: *const u8,
    owner_len: usize,
    font: *const u8,
    font_len: usize,
    name: *const u8,
    name_len: usize,
) -> u32 {
    let (owner, font, name) = unsafe {
        (
            raw_str(owner, owner_len),
            raw_str(font, font_len),
            raw_str(name, name_len),
        )
    };
    let (Ok(owner), Ok(font), Ok(name)) = (owner, font, name) else {
        return code::INVALID;
    };
    with_code(|s| match s.icons_remove(owner, font, name) {
        Ok(()) => code::OK,
        Err(c) => c,
    })
}

unsafe extern "C" fn icons_clear_abi(owner: *const u8, owner_len: usize) -> u32 {
    let owner = match unsafe { raw_str(owner, owner_len) } {
        Ok(owner) => owner,
        Err(c) => return c,
    };
    with_code(|s| match s.icons_clear(owner) {
        Ok(true) => code::OK,
        Ok(false) => code::UNCHANGED,
        Err(c) => c,
    })
}

static ICONS_TABLE: UiIcons = UiIcons {
    register: icons_register_abi,
    remove: icons_remove_abi,
    clear: icons_clear_abi,
    register_ascent: icons_register_ascent_abi,
};

/// The enabled shared state, for the player-owner tasks.
pub(crate) fn shared_arc() -> Option<Arc<Shared>> {
    SHARED
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

// ---------------------------------------------------------------------------------------------
// `soulshale-ui-fx` v1

macro_rules! fx_wrapper {
    ($name:ident, $method:ident) => {
        unsafe extern "C" fn $name(
            player_hi: u64,
            player_lo: u64,
            owner: *const u8,
            owner_len: usize,
            spec_json: *const u8,
            spec_len: usize,
        ) -> u32 {
            let owner = match unsafe { raw_str(owner, owner_len) } {
                Ok(o) => o,
                Err(c) => return c,
            };
            let spec = match unsafe { raw_bytes(spec_json, spec_len) } {
                Ok(s) => s,
                Err(c) => return c,
            };
            with_code(|s| s.$method(PlayerId(player_hi, player_lo), owner, spec))
        }
    };
}

fx_wrapper!(fx_actionbar_abi, fx_actionbar);
fx_wrapper!(fx_title_abi, fx_title);
fx_wrapper!(fx_toast_abi, fx_toast);
fx_wrapper!(fx_sound_abi, fx_sound);
fx_wrapper!(fx_particle_abi, fx_particle);
fx_wrapper!(fx_sidebar_abi, fx_sidebar);
fx_wrapper!(fx_tab_abi, fx_tab);

unsafe extern "C" fn fx_clear_abi(
    player_hi: u64,
    player_lo: u64,
    owner: *const u8,
    owner_len: usize,
) -> u32 {
    let owner = match unsafe { raw_str(owner, owner_len) } {
        Ok(o) => o,
        Err(c) => return c,
    };
    with_code(|s| s.fx_clear(PlayerId(player_hi, player_lo), owner))
}

static FX_TABLE: UiFx = UiFx {
    actionbar: fx_actionbar_abi,
    title: fx_title_abi,
    toast: fx_toast_abi,
    sound: fx_sound_abi,
    particle: fx_particle_abi,
    sidebar: fx_sidebar_abi,
    tab: fx_tab_abi,
    clear: fx_clear_abi,
};

// ---------------------------------------------------------------------------------------------
// `soulshale-ui-menu` v1

unsafe extern "C" fn menu_open_abi(
    player_hi: u64,
    player_lo: u64,
    owner: *const u8,
    owner_len: usize,
    spec_json: *const u8,
    spec_len: usize,
    out_session: *mut u64,
) -> u32 {
    let owner = match unsafe { raw_str(owner, owner_len) } {
        Ok(o) => o,
        Err(c) => return c,
    };
    let spec = match unsafe { raw_bytes(spec_json, spec_len) } {
        Ok(s) => s,
        Err(c) => return c,
    };
    with_code(|s| s.menu_open(PlayerId(player_hi, player_lo), owner, spec, out_session))
}

unsafe extern "C" fn menu_update_abi(
    player_hi: u64,
    player_lo: u64,
    owner: *const u8,
    owner_len: usize,
    session: u64,
    spec_json: *const u8,
    spec_len: usize,
) -> u32 {
    let owner = match unsafe { raw_str(owner, owner_len) } {
        Ok(o) => o,
        Err(c) => return c,
    };
    let spec = match unsafe { raw_bytes(spec_json, spec_len) } {
        Ok(s) => s,
        Err(c) => return c,
    };
    with_code(|s| s.menu_update(PlayerId(player_hi, player_lo), owner, session, spec))
}

unsafe extern "C" fn menu_close_abi(
    player_hi: u64,
    player_lo: u64,
    owner: *const u8,
    owner_len: usize,
    session: u64,
) -> u32 {
    let owner = match unsafe { raw_str(owner, owner_len) } {
        Ok(o) => o,
        Err(c) => return c,
    };
    with_code(|s| s.menu_close(PlayerId(player_hi, player_lo), owner, session))
}

unsafe extern "C" fn menu_close_owner_abi(
    player_hi: u64,
    player_lo: u64,
    owner: *const u8,
    owner_len: usize,
) -> u32 {
    let owner = match unsafe { raw_str(owner, owner_len) } {
        Ok(o) => o,
        Err(c) => return c,
    };
    with_code(|s| s.menu_close_owner(PlayerId(player_hi, player_lo), owner))
}

static MENU_TABLE: UiMenu = UiMenu {
    open: menu_open_abi,
    update: menu_update_abi,
    close: menu_close_abi,
    close_owner: menu_close_owner_abi,
};

// ---------------------------------------------------------------------------------------------
// `soulshale-ui-map` v1

unsafe extern "C" fn map_create_abi(
    owner: *const u8,
    owner_len: usize,
    spec_json: *const u8,
    spec_len: usize,
    out_id: *mut i32,
) -> u32 {
    let owner = match unsafe { raw_str(owner, owner_len) } {
        Ok(o) => o,
        Err(c) => return c,
    };
    let spec = match unsafe { raw_bytes(spec_json, spec_len) } {
        Ok(s) => s,
        Err(c) => return c,
    };
    with_code(|s| s.map_create(owner, spec, out_id))
}

unsafe extern "C" fn map_destroy_abi(owner: *const u8, owner_len: usize, map_id: i32) -> u32 {
    let owner = match unsafe { raw_str(owner, owner_len) } {
        Ok(o) => o,
        Err(c) => return c,
    };
    with_code(|s| s.map_destroy(owner, map_id))
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn map_blit_abi(
    owner: *const u8,
    owner_len: usize,
    map_id: i32,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    rgba: *const u8,
    rgba_len: usize,
) -> u32 {
    let owner = match unsafe { raw_str(owner, owner_len) } {
        Ok(o) => o,
        Err(c) => return c,
    };
    let data = match unsafe { raw_bytes(rgba, rgba_len) } {
        Ok(d) => d,
        Err(c) => return c,
    };
    with_code(|s| s.map_blit(owner, map_id, x, y, width, height, data))
}

unsafe extern "C" fn map_present_abi(owner: *const u8, owner_len: usize, map_id: i32) -> u32 {
    let owner = match unsafe { raw_str(owner, owner_len) } {
        Ok(o) => o,
        Err(c) => return c,
    };
    with_code(|s| s.map_present(owner, map_id))
}

unsafe extern "C" fn map_cursors_abi(
    owner: *const u8,
    owner_len: usize,
    map_id: i32,
    cursors_json: *const u8,
    cursors_len: usize,
) -> u32 {
    let owner = match unsafe { raw_str(owner, owner_len) } {
        Ok(o) => o,
        Err(c) => return c,
    };
    let json = match unsafe { raw_bytes(cursors_json, cursors_len) } {
        Ok(d) => d,
        Err(c) => return c,
    };
    with_code(|s| s.map_cursors(owner, map_id, json))
}

unsafe extern "C" fn map_viewers_abi(
    owner: *const u8,
    owner_len: usize,
    map_id: i32,
    viewers_json: *const u8,
    viewers_len: usize,
) -> u32 {
    let owner = match unsafe { raw_str(owner, owner_len) } {
        Ok(o) => o,
        Err(c) => return c,
    };
    let json = match unsafe { raw_bytes(viewers_json, viewers_len) } {
        Ok(d) => d,
        Err(c) => return c,
    };
    with_code(|s| s.map_viewers(owner, map_id, json))
}

static MAP_TABLE: UiMap = UiMap {
    create: map_create_abi,
    destroy: map_destroy_abi,
    blit: map_blit_abi,
    present: map_present_abi,
    cursors: map_cursors_abi,
    viewers: map_viewers_abi,
};

soulshale_plugin::export_plugin!(concurrent Plugin);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn player_id_uuid_roundtrip() {
        let u = Uuid { hi: 1, lo: 2 };
        let p = PlayerId::from(u);
        assert_eq!((p.0, p.1), (1, 2));
        assert_eq!(p.uuid().hi, 1);
        assert_eq!(p.uuid().lo, 2);
    }
}
