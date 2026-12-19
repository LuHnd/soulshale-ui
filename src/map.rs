//! `soulshale-ui-map`: 128×128 map canvases. A map is a session with its own colour buffer;
//! `blit` converts RGBA pixels to map colours and marks a dirty rectangle, `present` sends
//! only the dirty rectangle (and pending cursors) to the map's holders and extra viewers.

use std::collections::HashMap;
use std::sync::OnceLock;

use serde_json::{Value, json};
use soulshale_plugin::abi;
use soulshale_plugin::prelude::*;
use soulshale_plugin::raw;
use soulshale_plugin::{Key, Uuid};

use crate::PlayerId;
use crate::abi::code;
use crate::events::parse_uuid;
use crate::lock;
use crate::spec::{self, text_from_value};
use crate::validate::check_owner;

/// Side of a map canvas in pixels.
pub const SIZE: u32 = 128;
/// Colours of a full map.
pub const PIXELS: usize = (SIZE * SIZE) as usize;
pub const MAX_MAPS_PER_OWNER: usize = 32;
pub const MAX_MAPS: usize = 256;
pub const MAX_VIEWERS: usize = 64;
pub const MAX_CURSORS: usize = 32;

/// `MapColor` base colours (ids 1..=61) as RGB, from the map item format.
const BASE_COLORS: [[u8; 3]; 61] = [
    [127, 178, 56],  // 1 grass
    [247, 233, 163], // 2 sand
    [199, 199, 199], // 3 wool
    [255, 0, 0],     // 4 fire
    [160, 160, 255], // 5 ice
    [167, 167, 167], // 6 metal
    [0, 124, 0],     // 7 plant
    [255, 255, 255], // 8 snow
    [164, 168, 184], // 9 clay
    [151, 109, 77],  // 10 dirt
    [112, 112, 112], // 11 stone
    [64, 64, 255],   // 12 water
    [143, 119, 72],  // 13 wood
    [255, 252, 245], // 14 quartz
    [216, 127, 51],  // 15 orange
    [178, 76, 216],  // 16 magenta
    [102, 153, 216], // 17 light blue
    [229, 229, 51],  // 18 yellow
    [127, 204, 25],  // 19 lime
    [242, 127, 165], // 20 pink
    [76, 76, 76],    // 21 gray
    [153, 153, 153], // 22 light gray
    [76, 127, 153],  // 23 cyan
    [127, 63, 178],  // 24 purple
    [51, 76, 178],   // 25 blue
    [102, 76, 51],   // 26 brown
    [102, 127, 51],  // 27 green
    [153, 51, 51],   // 28 red
    [25, 25, 25],    // 29 black
    [250, 238, 77],  // 30 gold
    [92, 219, 213],  // 31 diamond
    [74, 128, 255],  // 32 lapis
    [0, 217, 58],    // 33 emerald
    [129, 86, 49],   // 34 podzol
    [112, 2, 0],     // 35 nether
    [209, 177, 161], // 36 white terracotta
    [159, 82, 36],   // 37 orange terracotta
    [149, 87, 108],  // 38 magenta terracotta
    [112, 108, 138], // 39 light blue terracotta
    [186, 133, 36],  // 40 yellow terracotta
    [103, 117, 53],  // 41 lime terracotta
    [160, 77, 78],   // 42 pink terracotta
    [57, 41, 35],    // 43 gray terracotta
    [135, 107, 98],  // 44 light gray terracotta
    [87, 92, 108],   // 45 cyan terracotta
    [122, 73, 88],   // 46 purple terracotta
    [76, 62, 92],    // 47 blue terracotta
    [76, 50, 35],    // 48 brown terracotta
    [76, 82, 42],    // 49 green terracotta
    [142, 60, 46],   // 50 red terracotta
    [37, 22, 16],    // 51 black terracotta
    [189, 48, 49],   // 52 crimson nylium
    [148, 63, 97],   // 53 crimson stem
    [92, 25, 29],    // 54 crimson hyphae
    [22, 126, 134],  // 55 warped nylium
    [58, 142, 140],  // 56 warped stem
    [86, 44, 62],    // 57 warped hyphae
    [20, 180, 133],  // 58 warped wart block
    [100, 100, 100], // 59 deepslate
    [216, 175, 147], // 60 raw iron
    [135, 107, 98],  // 61 (unused in older versions)
];

/// Map colour ids by 5-bit-per-channel RGB (32768 entries).
fn lookup() -> &'static [u8; 32768] {
    static TABLE: OnceLock<Box<[u8; 32768]>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let shade = [180.0f32 / 255.0, 220.0 / 255.0, 1.0, 135.0 / 255.0];
        let mut candidates: Vec<(u8, f32, f32, f32)> = Vec::with_capacity(BASE_COLORS.len() * 4);
        for (i, rgb) in BASE_COLORS.iter().enumerate() {
            for (level, m) in shade.iter().enumerate() {
                let id = ((i as u8 + 1) << 2) | level as u8;
                candidates.push((id, rgb[0] as f32 * m, rgb[1] as f32 * m, rgb[2] as f32 * m));
            }
        }
        let mut table = Box::new([0u8; 32768]);
        for (idx, slot) in table.iter_mut().enumerate() {
            let r = (((idx >> 10) & 31) as f32) * 8.0 + 4.0;
            let g = (((idx >> 5) & 31) as f32) * 8.0 + 4.0;
            let b = ((idx & 31) as f32) * 8.0 + 4.0;
            let mut best_id = 0u8;
            let mut best = f32::MAX;
            for &(id, cr, cg, cb) in &candidates {
                let d = (r - cr) * (r - cr) + (g - cg) * (g - cg) + (b - cb) * (b - cb);
                if d < best {
                    best = d;
                    best_id = id;
                }
            }
            *slot = best_id;
        }
        table
    })
}

/// The nearest opaque map colour id of an RGB colour.
pub fn nearest_color(r: u8, g: u8, b: u8) -> u8 {
    let idx = ((r as usize >> 3) << 10) | ((g as usize >> 3) << 5) | (b as usize >> 3);
    lookup()[idx]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl Rect {
    fn union(self, other: Rect) -> Rect {
        let x0 = self.x.min(other.x);
        let y0 = self.y.min(other.y);
        let x1 = (self.x + self.w).max(other.x + other.w);
        let y1 = (self.y + self.h).max(other.y + other.h);
        Rect {
            x: x0,
            y: y0,
            w: x1 - x0,
            h: y1 - y0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CursorSpec {
    pub kind: String,
    pub x: i32,
    pub z: i32,
    pub rotation: u32,
    pub name: Option<Value>,
}

pub struct MapSession {
    pub owner: String,
    pub scale: u32,
    pub locked: bool,
    pub canvas: Vec<u8>,
    pub dirty: Option<Rect>,
    pub cursors: Vec<CursorSpec>,
    pub cursors_json: String,
    pub cursors_dirty: bool,
    pub viewers: Vec<PlayerId>,
    pub viewers_json: String,
}

#[derive(Default)]
pub struct MapState {
    pub maps: HashMap<i32, MapSession>,
}

fn parse_viewers(v: Option<&Value>) -> Result<Vec<PlayerId>, u32> {
    let list = match v {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(a)) => a,
        Some(_) => return Err(code::BAD_SPEC),
    };
    if list.len() > MAX_VIEWERS {
        return Err(code::LIMIT);
    }
    let mut out = Vec::new();
    for item in list {
        let s = item.as_str().ok_or(code::BAD_SPEC)?;
        let id = parse_uuid(s).ok_or(code::BAD_SPEC)?;
        if !out.contains(&id) {
            out.push(id);
        }
    }
    Ok(out)
}

fn viewers_json(ids: &[PlayerId]) -> String {
    json!(
        ids.iter()
            .map(|p| crate::events::uuid_string(*p))
            .collect::<Vec<_>>()
    )
    .to_string()
}

fn parse_cursors(bytes: &[u8]) -> Result<(Vec<CursorSpec>, String), u32> {
    if bytes.len() > spec::MAX_SPEC_BYTES {
        return Err(code::LIMIT);
    }
    let value: Value = serde_json::from_slice(bytes).map_err(|_| code::BAD_JSON)?;
    let Value::Array(list) = value else {
        return Err(code::BAD_JSON);
    };
    if list.len() > MAX_CURSORS {
        return Err(code::LIMIT);
    }
    let mut out = Vec::with_capacity(list.len());
    for item in &list {
        let obj = item.as_object().ok_or(code::BAD_SPEC)?;
        let kind = spec::str_or(obj, "kind", "minecraft:player")?;
        let kind_ok = !kind.is_empty()
            && kind.len() <= 128
            && kind.bytes().all(|b| {
                b.is_ascii_lowercase()
                    || b.is_ascii_digit()
                    || matches!(b, b':' | b'_' | b'.' | b'-' | b'/')
            });
        if !kind_ok {
            return Err(code::BAD_SPEC);
        }
        let x = spec::i32_or(obj, "x", 0)?;
        let z = spec::i32_or(obj, "z", 0)?;
        if !(-128..=127).contains(&x) || !(-128..=127).contains(&z) {
            return Err(code::BAD_SPEC);
        }
        let rotation = spec::u32_or(obj, "rotation", 0)?;
        if rotation > 15 {
            return Err(code::BAD_SPEC);
        }
        let name = spec::opt_component(obj, "name")?;
        out.push(CursorSpec {
            kind,
            x,
            z,
            rotation,
            name,
        });
    }
    let canonical = json!(out
        .iter()
        .map(|c| json!({"kind": c.kind, "x": c.x, "z": c.z, "rotation": c.rotation, "name": c.name}))
        .collect::<Vec<_>>())
    .to_string();
    Ok((out, canonical))
}

impl super::Shared {
    pub(crate) fn map_create(&self, owner: &str, bytes: &[u8], out_id: *mut i32) -> u32 {
        if out_id.is_null() {
            return code::INVALID;
        }
        if let Err(c) = check_owner(owner) {
            return c;
        }
        let obj = match spec::object(bytes) {
            Ok(o) => o,
            Err(c) => return c,
        };
        let scale = match spec::u32_or(&obj, "scale", 0) {
            Ok(s) if s <= 4 => s,
            Ok(_) => return code::BAD_SPEC,
            Err(c) => return c,
        };
        let locked = match spec::bool_or(&obj, "locked", true) {
            Ok(v) => v,
            Err(c) => return c,
        };
        let dimension = match spec::str_or(&obj, "dimension", "minecraft:overworld") {
            Ok(d) if !d.is_empty() && d.len() <= 128 && !d.chars().any(char::is_control) => d,
            Ok(_) => return code::BAD_SPEC,
            Err(c) => return c,
        };
        let x = match spec::i32_or(&obj, "x", 0) {
            Ok(v) => v,
            Err(c) => return c,
        };
        let z = match spec::i32_or(&obj, "z", 0) {
            Ok(v) => v,
            Err(c) => return c,
        };
        let viewers = match parse_viewers(obj.get("viewers")) {
            Ok(v) => v,
            Err(c) => return c,
        };
        {
            let st = lock(&self.maps);
            if st.maps.len() >= MAX_MAPS {
                return code::LIMIT;
            }
            if st.maps.values().filter(|m| m.owner == owner).count() >= MAX_MAPS_PER_OWNER {
                return code::LIMIT;
            }
        }
        let key = match Key::of(&dimension) {
            Ok(k) => k,
            Err(e) => {
                soulshale_plugin::warn!("ui-map: unknown dimension {dimension}: {e}");
                return code::BAD_SPEC;
            }
        };
        let id = match raw::maps::create(key.raw(), x, z, scale, 0) {
            Ok(id) => id,
            Err(e) => {
                soulshale_plugin::warn!("ui-map: cannot create a map: {e}");
                return code::INTERNAL;
            }
        };
        let info = abi::maps::MapInfo {
            size: abi::size_of::<abi::maps::MapInfo>(),
            flags: if locked {
                abi::maps::map_flag::LOCKED
            } else {
                0
            },
            scale,
            center_x: x,
            center_z: z,
            dimension: key.raw(),
        };
        if let Err(e) = raw::maps::set_info(id, &info) {
            soulshale_plugin::warn!("ui-map: cannot configure map {id}: {e}");
            return code::INTERNAL;
        }
        if let Err(e) = raw::maps::set_plugin_drawn(id, true) {
            soulshale_plugin::warn!("ui-map: cannot mark map {id} plugin-drawn: {e}");
            return code::INTERNAL;
        }
        {
            let mut st = lock(&self.maps);
            // The counters were checked before the host calls; hold the lock for the insert.
            if st.maps.len() >= MAX_MAPS
                || st.maps.values().filter(|m| m.owner == owner).count() >= MAX_MAPS_PER_OWNER
            {
                return code::LIMIT;
            }
            st.maps.insert(
                id,
                MapSession {
                    owner: owner.to_owned(),
                    scale,
                    locked,
                    canvas: vec![0u8; PIXELS],
                    dirty: None,
                    cursors: Vec::new(),
                    cursors_json: "[]".to_owned(),
                    cursors_dirty: false,
                    viewers_json: viewers_json(&viewers),
                    viewers,
                },
            );
        }
        // SAFETY: `out_id` is non-null (checked above) and writable per the ABI contract.
        unsafe {
            *out_id = id;
        }
        code::OK
    }

    pub(crate) fn map_destroy(&self, owner: &str, id: i32) -> u32 {
        if let Err(c) = check_owner(owner) {
            return c;
        }
        let mut st = lock(&self.maps);
        match st.maps.get(&id) {
            None => code::NOT_FOUND,
            Some(m) if m.owner != owner => code::NOT_OWNER,
            Some(_) => {
                st.maps.remove(&id);
                code::OK
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn map_blit(
        &self,
        owner: &str,
        id: i32,
        x: u32,
        y: u32,
        w: u32,
        h: u32,
        rgba: &[u8],
    ) -> u32 {
        if let Err(c) = check_owner(owner) {
            return c;
        }
        if w == 0 || h == 0 || x >= SIZE || y >= SIZE {
            return code::INVALID;
        }
        let Some(x1) = x.checked_add(w) else {
            return code::INVALID;
        };
        let Some(y1) = y.checked_add(h) else {
            return code::INVALID;
        };
        if x1 > SIZE || y1 > SIZE {
            return code::INVALID;
        }
        let need = (w as usize).saturating_mul(h as usize).saturating_mul(4);
        if rgba.len() != need {
            return code::INVALID;
        }
        let mut st = lock(&self.maps);
        let Some(session) = st.maps.get_mut(&id) else {
            return code::NOT_FOUND;
        };
        if session.owner != owner {
            return code::NOT_OWNER;
        }
        let mut changed: Option<Rect> = None;
        let mut any = false;
        for row in 0..h {
            let py = y + row;
            for col in 0..w {
                let px = x + col;
                let i = ((row * w + col) * 4) as usize;
                let (r, g, b, a) = (rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]);
                let color = if a < 128 { 0 } else { nearest_color(r, g, b) };
                let at = (py * SIZE + px) as usize;
                if session.canvas[at] != color {
                    session.canvas[at] = color;
                    any = true;
                    let cell = Rect {
                        x: px,
                        y: py,
                        w: 1,
                        h: 1,
                    };
                    changed = Some(match changed {
                        Some(r) => r.union(cell),
                        None => cell,
                    });
                }
            }
        }
        if !any {
            return code::UNCHANGED;
        }
        if let Some(rect) = changed {
            session.dirty = Some(match session.dirty {
                Some(r) => r.union(rect),
                None => rect,
            });
        }
        code::OK
    }

    pub(crate) fn map_present(&self, owner: &str, id: i32) -> u32 {
        use abi::client::map_update_flag as flag;
        if let Err(c) = check_owner(owner) {
            return c;
        }
        let mut st = lock(&self.maps);
        let Some(session) = st.maps.get_mut(&id) else {
            return code::NOT_FOUND;
        };
        if session.owner != owner {
            return code::NOT_OWNER;
        }
        if session.dirty.is_none() && !session.cursors_dirty {
            return code::UNCHANGED;
        }
        // Viewers: holders of the map plus the session's extra viewers.
        let mut viewers: Vec<PlayerId> = session.viewers.clone();
        if let Err(e) = raw::maps::holders(id, &mut |u: &Uuid| {
            let pid = PlayerId::from(*u);
            if !viewers.contains(&pid) {
                viewers.push(pid);
            }
        }) {
            soulshale_plugin::debug!("ui-map: holders of map {id}: {e}");
        }
        if viewers.is_empty() {
            // Keep the dirty area pending until someone looks at the map.
            return code::OK;
        }
        let mut flags = 0u32;
        if session.locked {
            flags |= flag::LOCKED;
        }
        let (x, z, width, height, colors) = match session.dirty {
            Some(rect) => {
                flags |= flag::COLORS;
                let mut colors = Vec::with_capacity((rect.w * rect.h) as usize);
                for row in 0..rect.h {
                    let start = ((rect.y + row) * SIZE + rect.x) as usize;
                    colors.extend_from_slice(&session.canvas[start..start + rect.w as usize]);
                }
                (rect.x, rect.y, rect.w, rect.h, colors)
            }
            None => (0, 0, 0, 0, Vec::new()),
        };
        // Cursors: keep the component strings alive for the call.
        let mut cursor_texts: Vec<Text> = Vec::new();
        let mut cursor_specs: Vec<abi::client::MapCursor> = Vec::new();
        if session.cursors_dirty {
            flags |= flag::CURSORS;
            for c in &session.cursors {
                let kind = match Key::of(&c.kind) {
                    Ok(k) => k.raw(),
                    Err(e) => {
                        soulshale_plugin::warn!("ui-map: cursor kind {}: {e}", c.kind);
                        continue;
                    }
                };
                let name =
                    text_from_value(c.name.as_ref().unwrap_or(&Value::String(String::new())));
                cursor_texts.push(name);
                let name_ref = cursor_texts.last().unwrap().raw();
                cursor_specs.push(abi::client::MapCursor {
                    kind,
                    x: c.x,
                    z: c.z,
                    rotation: c.rotation,
                    name: name_ref,
                });
            }
        }
        let update = abi::client::MapUpdate {
            size: abi::size_of::<abi::client::MapUpdate>(),
            flags,
            scale: session.scale,
            x,
            z,
            width,
            height,
            colors: abi::Items::new(&colors),
            cursors: abi::Items::new(&cursor_specs),
        };
        let viewer_uuids: Vec<Uuid> = viewers.iter().map(|p| p.uuid()).collect();
        match raw::client::map_update(id, &update, &viewer_uuids) {
            Ok(()) => {
                // Re-borrow: host calls do not touch our state, but the borrow checker needs it.
                if let Some(session) = st.maps.get_mut(&id) {
                    session.dirty = None;
                    session.cursors_dirty = false;
                }
                code::OK
            }
            Err(e) => {
                soulshale_plugin::debug!("ui-map: map_update of {id}: {e}");
                code::INTERNAL
            }
        }
    }

    pub(crate) fn map_cursors(&self, owner: &str, id: i32, bytes: &[u8]) -> u32 {
        if let Err(c) = check_owner(owner) {
            return c;
        }
        let (cursors, canonical) = match parse_cursors(bytes) {
            Ok(v) => v,
            Err(c) => return c,
        };
        let mut st = lock(&self.maps);
        let Some(session) = st.maps.get_mut(&id) else {
            return code::NOT_FOUND;
        };
        if session.owner != owner {
            return code::NOT_OWNER;
        }
        if session.cursors_json == canonical {
            return code::UNCHANGED;
        }
        session.cursors = cursors;
        session.cursors_json = canonical;
        session.cursors_dirty = true;
        code::OK
    }

    pub(crate) fn map_viewers(&self, owner: &str, id: i32, bytes: &[u8]) -> u32 {
        if let Err(c) = check_owner(owner) {
            return c;
        }
        if bytes.len() > spec::MAX_SPEC_BYTES {
            return code::LIMIT;
        }
        let value: Value = match serde_json::from_slice(bytes) {
            Ok(v) => v,
            Err(_) => return code::BAD_JSON,
        };
        let viewers = match parse_viewers(Some(&value)) {
            Ok(v) => v,
            Err(c) => return c,
        };
        let canonical = viewers_json(&viewers);
        let mut st = lock(&self.maps);
        let Some(session) = st.maps.get_mut(&id) else {
            return code::NOT_FOUND;
        };
        if session.owner != owner {
            return code::NOT_OWNER;
        }
        if session.viewers_json == canonical {
            return code::UNCHANGED;
        }
        session.viewers = viewers;
        session.viewers_json = canonical;
        code::OK
    }

    pub(crate) fn map_reset(&self) {
        lock(&self.maps).maps.clear();
    }

    pub(crate) fn map_debug(&self) -> String {
        let st = lock(&self.maps);
        if st.maps.is_empty() {
            return "maps: none".to_owned();
        }
        let mut parts: Vec<String> = st
            .maps
            .iter()
            .map(|(id, m)| {
                format!(
                    "map {id} owner={} scale={} {}x128 dirty={} viewers={}",
                    m.owner,
                    m.scale,
                    "128",
                    m.dirty.is_some(),
                    m.viewers.len()
                )
            })
            .collect();
        parts.sort();
        format!("maps: {}", parts.join("; "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;
    use crate::testutil::test_shared;

    #[test]
    fn palette_maps_known_colors() {
        // White, black, red, blue, green are the exact palette colours.
        let white = nearest_color(255, 255, 255);
        assert_eq!(white, (8 << 2) | 2);
        assert_eq!(nearest_color(250, 250, 250), white);
        let black = nearest_color(0, 0, 0);
        assert_eq!(black >> 2, 29);
        let red = nearest_color(153, 51, 51);
        assert_eq!(red & 3, 2);
        assert_eq!((red >> 2) as usize, 28);
        let blue = nearest_color(51, 76, 178);
        assert_eq!((blue >> 2) as usize, 25);
        assert_eq!(blue & 3, 2);
        // Every table entry is a valid opaque id (1..=61 base).
        let table = lookup();
        assert!(
            table
                .iter()
                .all(|&id| id != 0 && (id >> 2) as usize <= BASE_COLORS.len())
        );
    }

    #[test]
    fn rect_union_bounds_dirty_and_viewers() {
        let sh = test_shared(Settings::parse(|_| None, |_| None, |_| None));
        let session = MapSession {
            owner: "plug".into(),
            scale: 0,
            locked: true,
            canvas: vec![0u8; PIXELS],
            dirty: None,
            cursors: Vec::new(),
            cursors_json: "[]".into(),
            cursors_dirty: false,
            viewers: Vec::new(),
            viewers_json: "[]".into(),
        };
        lock(&sh.maps).maps.insert(1, session);
        // Full-canvas blit is out of bounds / wrong buffer.
        let full = vec![255u8; PIXELS * 4];
        assert_eq!(sh.map_blit("plug", 1, 0, 0, 129, 1, &[]), code::INVALID);
        assert_eq!(sh.map_blit("plug", 1, 120, 0, 9, 1, &full), code::INVALID);
        assert_eq!(sh.map_blit("plug", 1, 0, 0, 1, 1, &[]), code::INVALID);
        assert_eq!(
            sh.map_blit("plug", 1, 0, 0, 1, 1, &[1, 2, 3]),
            code::INVALID
        );
        assert_eq!(
            sh.map_blit("Bad", 1, 0, 0, 1, 1, &[255, 255, 255, 255]),
            code::INVALID
        );
        assert_eq!(
            sh.map_blit("other", 1, 0, 0, 1, 1, &[255, 255, 255, 255]),
            code::NOT_OWNER
        );
        assert_eq!(
            sh.map_blit("plug", 2, 0, 0, 1, 1, &[255, 255, 255, 255]),
            code::NOT_FOUND
        );
        // A 2x2 white block changes the canvas and marks a dirty rect.
        let white = [255u8, 255, 255, 255].repeat(4);
        assert_eq!(sh.map_blit("plug", 1, 5, 7, 2, 2, &white), code::OK);
        {
            let st = lock(&sh.maps);
            let m = st.maps.get(&1).unwrap();
            assert_eq!(
                m.dirty,
                Some(Rect {
                    x: 5,
                    y: 7,
                    w: 2,
                    h: 2
                })
            );
            assert_eq!(m.canvas[(7 * 128 + 5) as usize], (8 << 2) | 2);
        }
        // Same pixels again: UNCHANGED and the old dirty rect stays.
        assert_eq!(sh.map_blit("plug", 1, 5, 7, 2, 2, &white), code::UNCHANGED);
        // A transparent pixel clears it back to 0; dirty rects merge as their bounding box.
        let clear = [0u8, 0, 0, 0];
        assert_eq!(
            sh.map_blit("plug", 1, 10, 20, 1, 1, &clear),
            code::UNCHANGED
        );
        assert_eq!(
            sh.map_blit("plug", 1, 10, 20, 1, 1, &[10, 200, 10, 255]),
            code::OK
        );
        {
            let st = lock(&sh.maps);
            let m = st.maps.get(&1).unwrap();
            assert_eq!(
                m.dirty,
                Some(Rect {
                    x: 5,
                    y: 7,
                    w: 6,
                    h: 14
                })
            );
        }
        assert_eq!(
            sh.map_blit("other", 1, 0, 0, 1, 1, &white[..4]),
            code::NOT_OWNER
        );
        assert_eq!(sh.map_destroy("other", 1), code::NOT_OWNER);
        assert_eq!(sh.map_destroy("plug", 1), code::OK);
        assert_eq!(sh.map_destroy("plug", 1), code::NOT_FOUND);
    }

    #[test]
    fn spec_parsing_of_cursors_and_viewers() {
        let (c, canon) = parse_cursors(
            br#"[{"kind":"minecraft:player","x":-10,"z":20,"rotation":4,"name":{"text":"Me"}},{"x":0,"z":0}]"#,
        )
        .unwrap();
        assert_eq!(c.len(), 2);
        assert_eq!(c[0].x, -10);
        assert_eq!(c[1].kind, "minecraft:player");
        assert_eq!(canon, parse_cursors(&canon.as_bytes()).unwrap().1);
        assert_eq!(parse_cursors(b"{}").unwrap_err(), code::BAD_JSON);
        assert_eq!(parse_cursors(b"[{\"x\":200}]").unwrap_err(), code::BAD_SPEC);
        assert_eq!(
            parse_cursors(b"[{\"rotation\":16}]").unwrap_err(),
            code::BAD_SPEC
        );
        assert_eq!(
            parse_cursors(b"[{\"kind\":\"Bad\"}]").unwrap_err(),
            code::BAD_SPEC
        );
        let too_many = format!("[{}]", vec!["{}"; 33].join(","));
        assert_eq!(parse_cursors(too_many.as_bytes()).unwrap_err(), code::LIMIT);
        let v = parse_viewers(Some(&json!(["069a79f4-44e9-4726-a5be-fca90e38aaf5"]))).unwrap();
        assert_eq!(v.len(), 1);
        assert_eq!(v[0], PlayerId(0x069a_79f4_44e9_4726, 0xa5be_fca9_0e38_aaf5));
        assert_eq!(
            parse_viewers(Some(&json!(["nope"]))).unwrap_err(),
            code::BAD_SPEC
        );
        assert_eq!(
            parse_viewers(Some(&json!(["069a79f444e94726a5befca90e38aaf5"]))).unwrap_err(),
            code::BAD_SPEC
        );
        let too_many = Value::Array(
            (0..65)
                .map(|_| json!("069a79f4-44e9-4726-a5be-fca90e38aaf5"))
                .collect(),
        );
        assert_eq!(parse_viewers(Some(&too_many)).unwrap_err(), code::LIMIT);
    }
}
