//! Typed wrappers and builders for the [Soulshale](https://github.com/hthoene/soulshale) UI core
//! services provided by `soulshale-ui`:
//!
//! - `pack` — the shared resource pack bus (`soulshale-ui-pack`),
//! - `hud` — HUD widgets (`soulshale-ui-hud`),
//! - `icons` — bitmap icon fonts (`soulshale-ui-icons`),
//! - `fx` — action bar, titles, toasts, sounds, particles, sidebar, tab list (`soulshale-ui-fx`),
//! - `menu` — chest menus, anvil text input, native dialogs (`soulshale-ui-menu`),
//! - `map` — 128×128 map canvases with a drawing helper (`soulshale-ui-map`).
//!
//! ```no_run
//! use soulshale_ui_sdk::prelude::*;
//!
//! let ui = SoulUi::find();
//! let fx = ui.fx.ok_or(Error::new(code::DISABLED))?;
//! let player = Uuid { hi: 0, lo: 0 }; // an online player's UUID
//! fx.actionbar(player, "my-plugin", &ActionBar::new(UiText::plain("Hello")))?;
//! # Ok::<(), soulshale_ui_sdk::Error>(())
//! ```

pub mod abi;
pub mod canvas;
pub mod events;
pub mod font;
pub mod fx;
pub mod hud;
pub mod icons;
pub mod maps;
pub mod menu;
pub mod pack;
pub mod text;

pub use canvas::{Canvas, Color, Image, Rect};
pub use events::{DialogAction, MenuClick, MenuClose, MenuSubmit};
pub use fx::{ActionBar, FxService, Particle, Sidebar, Sound, Tab, Title, Toast, ToastStyle};
pub use hud::{Fallback, HudService, Measure, PackState, Trim, Widget};
pub use icons::{IconChar, IconsService};
pub use maps::{Cursor, MapService, MapSpec};
pub use menu::{
    AfterAction, DialogButton, DialogSpec, DialogType, InputSpec, MenuService, MenuSlot, MenuSpec,
};
pub use pack::{PackInfo, PackService};
pub use soulshale_plugin::Uuid;
pub use text::UiText;

/// A menu/input/dialog session id returned by `MenuService::open*`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Session(pub u64);

/// The error of a UI core call: a raw status code (`code::*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Error(pub u32);

impl Error {
    pub const fn new(code: u32) -> Error {
        Error(code)
    }

    pub const fn code(self) -> u32 {
        self.0
    }

    pub fn name(self) -> &'static str {
        match self.0 {
            abi::code::OK => "OK",
            abi::code::UNCHANGED => "UNCHANGED",
            abi::code::INVALID => "INVALID",
            abi::code::BAD_PATH => "BAD_PATH",
            abi::code::BAD_JSON => "BAD_JSON",
            abi::code::BAD_SPEC => "BAD_SPEC",
            abi::code::NOT_OWNER => "NOT_OWNER",
            abi::code::NOT_FOUND => "NOT_FOUND",
            abi::code::TOO_LARGE => "TOO_LARGE",
            abi::code::LIMIT => "LIMIT",
            abi::code::NO_PACK => "NO_PACK",
            abi::code::DISABLED => "DISABLED",
            abi::code::INTERNAL => "INTERNAL",
            _ => "UNKNOWN",
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({})", self.name(), self.0)
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

/// Turns a status code into `Ok(true)` for `OK`, `Ok(false)` for `UNCHANGED`, or `Err`.
pub fn settle(code: u32) -> Result<bool> {
    match code {
        abi::code::OK => Ok(true),
        abi::code::UNCHANGED => Ok(false),
        other => Err(Error(other)),
    }
}

/// Like [`settle`] but forgets whether the value changed.
pub fn settle_unit(code: u32) -> Result<()> {
    settle(code).map(|_| ())
}

/// A `Uuid` from `069a79f4-44e9-4726-a5be-fca90e38aaf5`.
pub fn uuid_from_str(s: &str) -> Option<Uuid> {
    let bytes = s.as_bytes();
    if bytes.len() != 36 {
        return None;
    }
    let mut hex = [0u8; 32];
    let mut n = 0;
    for (i, &b) in bytes.iter().enumerate() {
        if matches!(i, 8 | 13 | 18 | 23) {
            if b != b'-' {
                return None;
            }
            continue;
        }
        hex[n] = b;
        n += 1;
    }
    let hex_str = std::str::from_utf8(&hex).ok()?;
    let hi = u64::from_str_radix(&hex_str[..16], 16).ok()?;
    let lo = u64::from_str_radix(&hex_str[16..], 16).ok()?;
    Some(Uuid { hi, lo })
}

/// `069a79f4-44e9-4726-a5be-fca90e38aaf5` for a `Uuid`.
pub fn uuid_to_string(u: Uuid) -> String {
    format!(
        "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
        u.hi >> 32,
        (u.hi >> 16) & 0xffff,
        u.hi & 0xffff,
        u.lo >> 48,
        u.lo & 0xffff_ffff_ffff
    )
}

/// The UI core services found in the running server (`None`: that service is not provided).
#[derive(Clone, Copy)]
pub struct SoulUi {
    pub pack: Option<PackService>,
    pub hud: Option<HudService>,
    pub icons: Option<IconsService>,
    pub fx: Option<FxService>,
    pub menu: Option<MenuService>,
    pub map: Option<MapService>,
}

impl SoulUi {
    /// Finds the UI core services: version 1 of every table, and `soulshale-ui-hud` version 2
    /// or newer (widget specs with `trim`). `soulshale-ui-icons` version 1 is enough for
    /// [`IconsService::register`]; version 2 adds [`IconsService::register_ascent`]. Call it in
    /// `enable` of the plugin.
    pub fn find() -> SoulUi {
        SoulUi {
            pack: find::<abi::UiPack>("soulshale-ui-pack", 1).map(PackService::new),
            hud: find::<abi::UiHud>("soulshale-ui-hud", abi::HUD_TRIM_VERSION).map(HudService::new),
            icons: find_versioned::<abi::UiIcons>("soulshale-ui-icons", 1)
                .map(|(table, version)| IconsService::new(table, version)),
            fx: find::<abi::UiFx>("soulshale-ui-fx", 1).map(FxService::new),
            menu: find::<abi::UiMenu>("soulshale-ui-menu", 1).map(MenuService::new),
            map: find::<abi::UiMap>("soulshale-ui-map", 1).map(MapService::new),
        }
    }

    /// Finds one service table by its `find_service` name (version 1 or newer).
    pub fn find_one<T>(name: &str) -> Option<&'static T> {
        find::<T>(name, 1)
    }
}

fn find<T>(name: &str, min_version: u32) -> Option<&'static T> {
    find_versioned::<T>(name, min_version).map(|(table, _)| table)
}

fn find_versioned<T>(name: &str, min_version: u32) -> Option<(&'static T, u32)> {
    // SAFETY: the caller uses only the table layout its version promises (pinned by the layout tests).
    match unsafe { soulshale_plugin::find_service::<T>(name) } {
        Ok(Some((table, version))) if version >= min_version => Some((table, version)),
        _ => None,
    }
}

/// Everything a consumer usually imports.
pub mod prelude {
    pub use crate::abi::code;
    pub use crate::{
        ActionBar, AfterAction, Canvas, Color, Cursor, DialogAction, DialogButton, DialogSpec,
        DialogType, Error, Fallback, FxService, HudService, IconChar, IconsService, Image,
        InputSpec, MapService, MapSpec, MenuClick, MenuClose, MenuService, MenuSlot, MenuSpec,
        MenuSubmit, PackInfo, PackService, PackState, Particle, Result, Session, Sidebar, SoulUi,
        Sound, Tab, Title, Toast, ToastStyle, Trim, UiText, Uuid, Widget, settle, settle_unit,
        uuid_from_str, uuid_to_string,
    };
    pub use soulshale_plugin::prelude::*;
}
