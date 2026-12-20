//! The C ABI tables of the Soulshale UI core (`soulshale-ui` 0.7.0).
//!
//! `soulshale-ui-hud` is provided as service version 2 (same table, widget specs add `trim`),
//! and `soulshale-ui-icons` as version 2 (the version 1 table prefix plus `register_ascent`).
//!
//! The layouts match `../src/abi.rs`; the layout tests at the bottom pin them.

#![allow(dead_code)]

use std::ffi::c_void;

/// The `soulshale-ui-hud` service version that understands `trim` in widget specs.
pub const HUD_TRIM_VERSION: u32 = 2;
/// The `soulshale-ui-icons` service version that appends `register_ascent` to the table.
pub const ICONS_ASCENT_VERSION: u32 = 2;

/// Status codes returned by the UI core services.
pub mod code {
    pub const OK: u32 = 0;
    pub const UNCHANGED: u32 = 1;
    pub const INVALID: u32 = 2;
    pub const BAD_PATH: u32 = 10;
    pub const BAD_JSON: u32 = 11;
    pub const BAD_SPEC: u32 = 12;
    pub const NOT_OWNER: u32 = 13;
    pub const NOT_FOUND: u32 = 14;
    pub const TOO_LARGE: u32 = 15;
    pub const LIMIT: u32 = 16;
    pub const NO_PACK: u32 = 17;
    pub const DISABLED: u32 = 18;
    pub const INTERNAL: u32 = 19;
}

/// Pack states (`UiHud::pack_state`).
pub mod pack_state {
    pub const NONE: u32 = 0;
    pub const PENDING: u32 = 1;
    pub const LOADED: u32 = 2;
    pub const DECLINED: u32 = 3;
    pub const FAILED: u32 = 4;
    pub const DISCARDED: u32 = 5;
}

/// Pack info states (`UiPack::info`).
pub mod pack_info_state {
    pub const OFF: u32 = 0;
    pub const BUILDING: u32 = 1;
    pub const READY: u32 = 2;
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PackFile {
    pub path: *const u8,
    pub path_len: usize,
    pub data: *const u8,
    pub data_len: usize,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct PackInfo {
    pub size: u32,
    pub state: u32,
    pub revision: u64,
    pub files: u32,
    pub bytes: u64,
    pub sha1: [u8; 40],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Measure {
    pub rows: u32,
    pub widest_px: u32,
    pub height_px: u32,
}

#[repr(C)]
pub struct UiPack {
    pub put: unsafe extern "C" fn(
        owner: *const u8,
        owner_len: usize,
        files: *const PackFile,
        count: usize,
    ) -> u32,
    pub remove: unsafe extern "C" fn(
        owner: *const u8,
        owner_len: usize,
        path: *const u8,
        path_len: usize,
    ) -> u32,
    pub clear: unsafe extern "C" fn(owner: *const u8, owner_len: usize) -> u32,
    pub info: unsafe extern "C" fn(out: *mut PackInfo) -> u32,
}

#[repr(C)]
pub struct UiHud {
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
    pub remove_widget: unsafe extern "C" fn(
        player_hi: u64,
        player_lo: u64,
        owner: *const u8,
        owner_len: usize,
        key: *const u8,
        key_len: usize,
    ) -> u32,
    pub set_visible: unsafe extern "C" fn(
        player_hi: u64,
        player_lo: u64,
        owner: *const u8,
        owner_len: usize,
        key: *const u8,
        key_len: usize,
        visible: u32,
    ) -> u32,
    pub clear_owner: unsafe extern "C" fn(
        player_hi: u64,
        player_lo: u64,
        owner: *const u8,
        owner_len: usize,
    ) -> u32,
    pub measure: unsafe extern "C" fn(
        lines_json: *const u8,
        lines_len: usize,
        width: u32,
        out: *mut Measure,
    ) -> u32,
    pub pack_state: unsafe extern "C" fn(player_hi: u64, player_lo: u64) -> u32,
    pub set_hud_enabled: unsafe extern "C" fn(player_hi: u64, player_lo: u64, enabled: u32) -> u32,
    pub hud_enabled: unsafe extern "C" fn(player_hi: u64, player_lo: u64) -> u32,
}

#[repr(C)]
pub struct UiIcons {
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
    pub remove: unsafe extern "C" fn(
        owner: *const u8,
        owner_len: usize,
        font: *const u8,
        font_len: usize,
        name: *const u8,
        name_len: usize,
    ) -> u32,
    pub clear: unsafe extern "C" fn(owner: *const u8, owner_len: usize) -> u32,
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
    pub actionbar: FxSet,
    pub title: FxSet,
    pub toast: FxSet,
    pub sound: FxSet,
    pub particle: FxSet,
    pub sidebar: FxSet,
    pub tab: FxSet,
    pub clear: unsafe extern "C" fn(
        player_hi: u64,
        player_lo: u64,
        owner: *const u8,
        owner_len: usize,
    ) -> u32,
}

#[repr(C)]
pub struct UiMenu {
    pub open: unsafe extern "C" fn(
        player_hi: u64,
        player_lo: u64,
        owner: *const u8,
        owner_len: usize,
        spec_json: *const u8,
        spec_len: usize,
        out_session: *mut u64,
    ) -> u32,
    pub update: unsafe extern "C" fn(
        player_hi: u64,
        player_lo: u64,
        owner: *const u8,
        owner_len: usize,
        session: u64,
        spec_json: *const u8,
        spec_len: usize,
    ) -> u32,
    pub close: unsafe extern "C" fn(
        player_hi: u64,
        player_lo: u64,
        owner: *const u8,
        owner_len: usize,
        session: u64,
    ) -> u32,
    pub close_owner: unsafe extern "C" fn(
        player_hi: u64,
        player_lo: u64,
        owner: *const u8,
        owner_len: usize,
    ) -> u32,
}

#[repr(C)]
pub struct UiMap {
    pub create: unsafe extern "C" fn(
        owner: *const u8,
        owner_len: usize,
        spec_json: *const u8,
        spec_len: usize,
        out_id: *mut i32,
    ) -> u32,
    pub destroy: unsafe extern "C" fn(owner: *const u8, owner_len: usize, map_id: i32) -> u32,
    #[allow(clippy::too_many_arguments)]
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
    pub present: unsafe extern "C" fn(owner: *const u8, owner_len: usize, map_id: i32) -> u32,
    pub cursors: unsafe extern "C" fn(
        owner: *const u8,
        owner_len: usize,
        map_id: i32,
        cursors_json: *const u8,
        cursors_len: usize,
    ) -> u32,
    pub viewers: unsafe extern "C" fn(
        owner: *const u8,
        owner_len: usize,
        map_id: i32,
        viewers_json: *const u8,
        viewers_len: usize,
    ) -> u32,
}

/// A type-erased pointer, for tests.
pub type Raw = *const c_void;

#[cfg(test)]
mod layout_tests {
    use super::*;
    use std::mem::size_of;

    #[test]
    fn tables_match_the_core() {
        let p = size_of::<usize>();
        assert_eq!(size_of::<PackFile>(), 4 * p);
        assert_eq!(size_of::<PackInfo>(), 72);
        assert_eq!(size_of::<Measure>(), 12);
        assert_eq!(size_of::<UiPack>(), 4 * p);
        assert_eq!(size_of::<UiHud>(), 8 * p);
        assert_eq!(size_of::<UiIcons>(), 4 * p);
        assert_eq!(size_of::<UiFx>(), 8 * p);
        assert_eq!(size_of::<UiMenu>(), 4 * p);
        assert_eq!(size_of::<UiMap>(), 6 * p);
    }
}
