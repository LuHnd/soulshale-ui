//! The C ABI the plugin offers to other plugins: service tables and status codes.
//!
//! Strings and byte slices are `(ptr: *const u8, len: usize)`, UTF-8 where text is expected. A
//! null `ptr` with `len == 0` is allowed; a null `ptr` with `len > 0` is `INVALID`. All functions
//! are safe to call from any thread; panics never cross the boundary (they answer `INTERNAL`).

#![allow(dead_code)]

/// Status codes returned by service functions.
pub mod code {
    /// Success, the change was applied.
    pub const OK: u32 = 0;
    /// The value was already the same; nothing was rebuilt or updated.
    pub const UNCHANGED: u32 = 1;
    /// Null pointer with a non-zero length, non-UTF-8 text, a bad argument.
    pub const INVALID: u32 = 2;
    /// A path outside `assets/<owner>/...` or with invalid segments.
    pub const BAD_PATH: u32 = 10;
    /// Invalid JSON.
    pub const BAD_JSON: u32 = 11;
    /// Valid JSON that does not match the schema.
    pub const BAD_SPEC: u32 = 12;
    /// The path or key belongs to another owner or is reserved by the core.
    pub const NOT_OWNER: u32 = 13;
    /// No such widget, file, icon or font.
    pub const NOT_FOUND: u32 = 14;
    /// A size limit was exceeded.
    pub const TOO_LARGE: u32 = 15;
    /// A count limit was exceeded.
    pub const LIMIT: u32 = 16;
    /// `port = 0` or the pack server is not running.
    pub const NO_PACK: u32 = 17;
    /// The plugin is not enabled (or already disabled).
    pub const DISABLED: u32 = 18;
    /// An internal error or a caught panic.
    pub const INTERNAL: u32 = 19;
}

/// The pack state of a player (`UiHud::pack_state`).
pub mod pack_state {
    /// The pack was never offered to the player (or `port = 0`).
    pub const NONE: u32 = 0;
    /// Offered; waiting for the client to accept and load it.
    pub const PENDING: u32 = 1;
    /// Loaded and active.
    pub const LOADED: u32 = 2;
    /// The client declined the pack.
    pub const DECLINED: u32 = 3;
    /// Loading or the offer failed.
    pub const FAILED: u32 = 4;
    /// The client discarded the pack.
    pub const DISCARDED: u32 = 5;

    pub fn name(state: u32) -> &'static str {
        match state {
            NONE => "none",
            PENDING => "pending",
            LOADED => "loaded",
            DECLINED => "declined",
            FAILED => "failed",
            DISCARDED => "discarded",
            _ => "none",
        }
    }
}

// ---------------------------------------------------------------------------------------------
// `soulshale-ui-pack`, version 1.

/// One file of a batch passed to `UiPack::put`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PackFile {
    pub path: *const u8,
    pub path_len: usize,
    pub data: *const u8,
    pub data_len: usize,
}

/// The `out` record of `UiPack::info`. The caller sets `size`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct PackInfo {
    /// `size_of::<PackInfo>()` of the caller's version; the callee writes only fields inside it.
    pub size: u32,
    /// 0: no pack server (`port = 0` or bind failed); 1: the first build is pending; 2: ready.
    pub state: u32,
    /// Bumped on each published pack.
    pub revision: u64,
    /// Files in the current pack.
    pub files: u32,
    /// Uncompressed bytes in the current pack.
    pub bytes: u64,
    /// SHA-1 of the current zip, 40 lowercase hex ASCII bytes; zeros until `state == 2`.
    pub sha1: [u8; 40],
}

pub mod pack_info_state {
    pub const OFF: u32 = 0;
    pub const BUILDING: u32 = 1;
    pub const READY: u32 = 2;
}

#[repr(C)]
pub struct UiPack {
    /// Atomically add or replace a batch of the owner's files.
    pub put: unsafe extern "C" fn(
        owner: *const u8,
        owner_len: usize,
        files: *const PackFile,
        count: usize,
    ) -> u32,
    /// Remove one file of the owner.
    pub remove: unsafe extern "C" fn(
        owner: *const u8,
        owner_len: usize,
        path: *const u8,
        path_len: usize,
    ) -> u32,
    /// Remove all files of the owner (`assets/<owner>/...`).
    pub clear: unsafe extern "C" fn(owner: *const u8, owner_len: usize) -> u32,
    /// Current pack state.
    pub info: unsafe extern "C" fn(out: *mut PackInfo) -> u32,
}

// ---------------------------------------------------------------------------------------------
// `soulshale-ui-hud`, version 1.

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Measure {
    /// Rows after wrapping at the width.
    pub rows: u32,
    /// Width of the widest row in GUI pixels.
    pub widest_px: u32,
    /// `rows * line` (the `line` from `config.toml`).
    pub height_px: u32,
}

#[repr(C)]
pub struct UiHud {
    /// Create or fully replace the widget `(owner, key)` of a player.
    pub set_widget: unsafe extern "C" fn(
        player_hi: u64,
        player_lo: u64,
        owner: *const u8,
        owner_len: usize,
        key: *const u8,
        key_len: usize,
        spec_json: *const u8,
        spec_len: usize,
    ) -> u32,
    /// Remove a widget.
    pub remove_widget: unsafe extern "C" fn(
        player_hi: u64,
        player_lo: u64,
        owner: *const u8,
        owner_len: usize,
        key: *const u8,
        key_len: usize,
    ) -> u32,
    /// Show or hide a widget without removing it (`visible` non-zero: show).
    pub set_visible: unsafe extern "C" fn(
        player_hi: u64,
        player_lo: u64,
        owner: *const u8,
        owner_len: usize,
        key: *const u8,
        key_len: usize,
        visible: u32,
    ) -> u32,
    /// Remove every widget of the owner for the player.
    pub clear_owner: unsafe extern "C" fn(
        player_hi: u64,
        player_lo: u64,
        owner: *const u8,
        owner_len: usize,
    ) -> u32,
    /// Measure a JSON array of text components; `width == 0` uses the configured width.
    pub measure: unsafe extern "C" fn(
        lines_json: *const u8,
        lines_len: usize,
        width: u32,
        out: *mut Measure,
    ) -> u32,
    /// Last known pack state of the player (`abi::pack_state::*`).
    pub pack_state: unsafe extern "C" fn(player_hi: u64, player_lo: u64) -> u32,
    /// Personal HUD switch (non-zero: show).
    pub set_hud_enabled: unsafe extern "C" fn(player_hi: u64, player_lo: u64, enabled: u32) -> u32,
    /// 1 when the player's HUD is on (the default), else 0.
    pub hud_enabled: unsafe extern "C" fn(player_hi: u64, player_lo: u64) -> u32,
}

// ---------------------------------------------------------------------------------------------
// `soulshale-ui-icons`, version 2 (the version 1 prefix is unchanged; version 2 appends
// `register_ascent`).

#[repr(C)]
pub struct UiIcons {
    /// Register a PNG as an icon of the font `<owner>:<font>`; writes the code point to `out_char`
    /// (when not null). `height` is 1..=64 GUI pixels, the ascent defaults to `height - 1`.
    #[allow(clippy::too_many_arguments)]
    pub register: unsafe extern "C" fn(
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
    ) -> u32,
    /// Remove an icon (its texture and its provider in the font).
    pub remove: unsafe extern "C" fn(
        owner: *const u8,
        owner_len: usize,
        font: *const u8,
        font_len: usize,
        name: *const u8,
        name_len: usize,
    ) -> u32,
    /// Remove every icon and font file of the owner.
    pub clear: unsafe extern "C" fn(owner: *const u8, owner_len: usize) -> u32,
    /// Register a PNG with an explicit `ascent` (0..=64 GUI pixels from the baseline up to the
    /// glyph top).
    #[allow(clippy::too_many_arguments)]
    pub register_ascent: unsafe extern "C" fn(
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
    ) -> u32,
}

// ---------------------------------------------------------------------------------------------
// `soulshale-ui-fx`, version 1.

/// The signature of an FX call taking a JSON spec (`actionbar`, `title`, `toast`, `sound`,
/// `particle`, `sidebar`, `tab`).
pub type FxSet = unsafe extern "C" fn(
    player_hi: u64,
    player_lo: u64,
    owner: *const u8,
    owner_len: usize,
    spec_json: *const u8,
    spec_len: usize,
) -> u32;

#[repr(C)]
pub struct UiFx {
    /// Show or clear (`{"clear": true}`) the owner's action bar entry.
    pub actionbar: FxSet,
    /// Show a title/subtitle or clear it (`{"clear": true}`).
    pub title: FxSet,
    /// A toast: a title (or action bar) with a sound.
    pub toast: FxSet,
    /// Play a sound to the player.
    pub sound: FxSet,
    /// Show particles to the player.
    pub particle: FxSet,
    /// Show a per-player sidebar scoreboard or clear it.
    pub sidebar: FxSet,
    /// Set the tab list header/footer or clear it.
    pub tab: FxSet,
    /// Remove everything the owner shows through the FX service for the player.
    pub clear: unsafe extern "C" fn(
        player_hi: u64,
        player_lo: u64,
        owner: *const u8,
        owner_len: usize,
    ) -> u32,
}

// ---------------------------------------------------------------------------------------------
// `soulshale-ui-menu`, version 1.

#[repr(C)]
pub struct UiMenu {
    /// Open a menu, an input prompt or a dialog; writes the session id.
    pub open: unsafe extern "C" fn(
        player_hi: u64,
        player_lo: u64,
        owner: *const u8,
        owner_len: usize,
        spec_json: *const u8,
        spec_len: usize,
        out_session: *mut u64,
    ) -> u32,
    /// Replace the contents of an open session in place (menus and dialogs).
    pub update: unsafe extern "C" fn(
        player_hi: u64,
        player_lo: u64,
        owner: *const u8,
        owner_len: usize,
        session: u64,
        spec_json: *const u8,
        spec_len: usize,
    ) -> u32,
    /// Close an open session.
    pub close: unsafe extern "C" fn(
        player_hi: u64,
        player_lo: u64,
        owner: *const u8,
        owner_len: usize,
        session: u64,
    ) -> u32,
    /// Close whichever session of the owner the player has.
    pub close_owner: unsafe extern "C" fn(
        player_hi: u64,
        player_lo: u64,
        owner: *const u8,
        owner_len: usize,
    ) -> u32,
}

// ---------------------------------------------------------------------------------------------
// `soulshale-ui-map`, version 1.

#[repr(C)]
pub struct UiMap {
    /// Allocate a 128×128 map canvas; writes the map id.
    pub create: unsafe extern "C" fn(
        owner: *const u8,
        owner_len: usize,
        spec_json: *const u8,
        spec_len: usize,
        out_id: *mut i32,
    ) -> u32,
    /// Release a canvas session.
    pub destroy: unsafe extern "C" fn(owner: *const u8, owner_len: usize, map_id: i32) -> u32,
    /// Upload RGBA pixels (`width * height * 4` bytes) to a rectangle of the canvas.
    pub blit: unsafe extern "C" fn(
        owner: *const u8,
        owner_len: usize,
        map_id: i32,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
        rgba: *const u8,
        rgba_len: usize,
    ) -> u32,
    /// Send the pending dirty rectangle and cursors to the map's viewers.
    pub present: unsafe extern "C" fn(owner: *const u8, owner_len: usize, map_id: i32) -> u32,
    /// Replace the map cursors (JSON array).
    pub cursors: unsafe extern "C" fn(
        owner: *const u8,
        owner_len: usize,
        map_id: i32,
        cursors_json: *const u8,
        cursors_len: usize,
    ) -> u32,
    /// Replace the extra viewers of the map (JSON array of player UUIDs).
    pub viewers: unsafe extern "C" fn(
        owner: *const u8,
        owner_len: usize,
        map_id: i32,
        viewers_json: *const u8,
        viewers_len: usize,
    ) -> u32,
}

#[cfg(test)]
mod layout_tests {
    use super::*;
    use std::mem::{offset_of, size_of};

    #[test]
    fn new_tables_layout() {
        let p = size_of::<usize>();
        assert_eq!(size_of::<UiFx>(), 8 * p);
        assert_eq!(size_of::<UiMenu>(), 4 * p);
        assert_eq!(size_of::<UiMap>(), 6 * p);
    }

    #[test]
    fn pack_info_layout() {
        assert_eq!(offset_of!(PackInfo, size), 0);
        assert_eq!(offset_of!(PackInfo, state), 4);
        assert_eq!(offset_of!(PackInfo, revision), 8);
        assert_eq!(offset_of!(PackInfo, files), 16);
        assert_eq!(offset_of!(PackInfo, bytes), 24);
        assert_eq!(offset_of!(PackInfo, sha1), 32);
        assert_eq!(size_of::<PackInfo>(), 72);
        assert_eq!(size_of::<Measure>(), 12);
        assert_eq!(offset_of!(Measure, rows), 0);
        assert_eq!(offset_of!(Measure, widest_px), 4);
        assert_eq!(offset_of!(Measure, height_px), 8);
        // Every table is plain pointer fields in declaration order.
        let p = size_of::<usize>();
        assert_eq!(size_of::<PackFile>(), 4 * p);
        assert_eq!(offset_of!(PackFile, path), 0);
        assert_eq!(offset_of!(PackFile, path_len), p);
        assert_eq!(offset_of!(PackFile, data), 2 * p);
        assert_eq!(offset_of!(PackFile, data_len), 3 * p);
        assert_eq!(size_of::<UiPack>(), 4 * p);
        assert_eq!(size_of::<UiHud>(), 8 * p);
        assert_eq!(size_of::<UiIcons>(), 4 * p);
    }
}
