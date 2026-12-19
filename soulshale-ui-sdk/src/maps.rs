//! `soulshale-ui-map`: 128×128 map canvases and map cursors.

use serde_json::{Map, Value, json};

use crate::abi::{self, UiMap};
use crate::canvas::SIZE;
use crate::text::UiText;
use crate::{Error, Result, Uuid, settle, settle_unit, uuid_to_string};

/// How a map is created. The map is locked and plugin-drawn by default: the world never
/// overwrites its pixels, only [`Canvas::flush`](crate::Canvas::flush) and [`MapService::present`]
/// change it.
#[derive(Clone, Debug)]
pub struct MapSpec {
    pub scale: u32,
    pub locked: bool,
    pub dimension: String,
    pub x: i32,
    pub z: i32,
    pub viewers: Vec<Uuid>,
}

impl Default for MapSpec {
    fn default() -> MapSpec {
        MapSpec {
            scale: 0,
            locked: true,
            dimension: "minecraft:overworld".to_owned(),
            x: 0,
            z: 0,
            viewers: Vec::new(),
        }
    }
}

impl MapSpec {
    pub fn new() -> MapSpec {
        MapSpec::default()
    }

    /// 0 (1:1, one pixel per block) to 4 (1:16).
    pub fn scale(mut self, scale: u32) -> Self {
        self.scale = scale;
        self
    }

    pub fn locked(mut self, locked: bool) -> Self {
        self.locked = locked;
        self
    }

    pub fn dimension(mut self, dimension: &str) -> Self {
        self.dimension = dimension.to_owned();
        self
    }

    pub fn center(mut self, x: i32, z: i32) -> Self {
        self.x = x;
        self.z = z;
        self
    }

    /// Players that get updates even when they do not hold the map (holders get them anyway).
    pub fn viewers(mut self, viewers: impl IntoIterator<Item = Uuid>) -> Self {
        self.viewers = viewers.into_iter().collect();
        self
    }

    pub fn to_json(&self) -> String {
        let mut obj = Map::new();
        obj.insert("scale".into(), json!(self.scale));
        obj.insert("locked".into(), json!(self.locked));
        obj.insert("dimension".into(), json!(self.dimension));
        obj.insert("x".into(), json!(self.x));
        obj.insert("z".into(), json!(self.z));
        if !self.viewers.is_empty() {
            obj.insert(
                "viewers".into(),
                Value::Array(
                    self.viewers
                        .iter()
                        .map(|u| json!(uuid_to_string(*u)))
                        .collect(),
                ),
            );
        }
        Value::Object(obj).to_string()
    }
}

/// A decoration on the map (e.g. `minecraft:player` or `minecraft:red_x`).
#[derive(Clone, Debug)]
pub struct Cursor {
    pub kind: String,
    /// Map coordinate: -128..=127 (two units per pixel, the centre is 0).
    pub x: i32,
    pub z: i32,
    /// 0..=15, in 16ths of a full turn.
    pub rotation: u32,
    pub name: Option<UiText>,
}

impl Cursor {
    pub fn new(kind: &str) -> Cursor {
        Cursor {
            kind: kind.to_owned(),
            x: 0,
            z: 0,
            rotation: 0,
            name: None,
        }
    }

    /// A `minecraft:player` cursor at a canvas pixel (0..128).
    pub fn at_pixel(px: u32, py: u32) -> Cursor {
        Cursor::new("minecraft:player").pixel(px, py)
    }

    /// Moves the cursor to a canvas pixel (0..128); the centre (64, 64) is (0, 0).
    pub fn pixel(mut self, px: u32, py: u32) -> Self {
        let px = px.min(SIZE - 1) as i32 - 64;
        let py = py.min(SIZE - 1) as i32 - 64;
        self.x = (px * 2).clamp(-128, 127);
        self.z = (py * 2).clamp(-128, 127);
        self
    }

    pub fn rotation(mut self, rotation: u32) -> Self {
        self.rotation = rotation;
        self
    }

    pub fn name(mut self, name: impl Into<UiText>) -> Self {
        self.name = Some(name.into());
        self
    }

    pub fn to_json(&self) -> Value {
        let mut obj = Map::new();
        obj.insert("kind".into(), json!(self.kind));
        obj.insert("x".into(), json!(self.x));
        obj.insert("z".into(), json!(self.z));
        obj.insert("rotation".into(), json!(self.rotation));
        if let Some(n) = &self.name {
            obj.insert("name".into(), n.value().clone());
        }
        Value::Object(obj)
    }
}

#[derive(Clone, Copy)]
pub struct MapService {
    table: &'static UiMap,
}

impl MapService {
    pub(crate) fn new(table: &'static UiMap) -> MapService {
        MapService { table }
    }

    /// Allocates a new map canvas; the returned map id goes into a `filled_map` item's
    /// `minecraft:map_id` component for a player to hold.
    pub fn create(&self, owner: &str, spec: &MapSpec) -> Result<i32> {
        let json = spec.to_json();
        let mut id = 0i32;
        // SAFETY: the strings and `id` are valid for the call; the table is version 1.
        let code = unsafe {
            (self.table.create)(
                owner.as_ptr(),
                owner.len(),
                json.as_ptr(),
                json.len(),
                &mut id,
            )
        };
        if code == abi::code::OK {
            Ok(id)
        } else {
            Err(Error(code))
        }
    }

    /// Releases the canvas session (the map id stays in the world's map store).
    pub fn destroy(&self, owner: &str, map: i32) -> Result<()> {
        // SAFETY: the string is valid for the call; the table is version 1.
        let code = unsafe { (self.table.destroy)(owner.as_ptr(), owner.len(), map) };
        settle_unit(code)
    }

    /// Uploads `width * height * 4` RGBA bytes to a rectangle of the canvas. Map colours are
    /// matched from the pixels (alpha below 128 is transparent). `Ok(false)`: no pixel changed.
    #[allow(clippy::too_many_arguments)]
    pub fn blit(
        &self,
        owner: &str,
        map: i32,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
        rgba: &[u8],
    ) -> Result<bool> {
        // SAFETY: the buffers are valid for the call; the table is version 1.
        let code = unsafe {
            (self.table.blit)(
                owner.as_ptr(),
                owner.len(),
                map,
                x,
                y,
                width,
                height,
                rgba.as_ptr(),
                rgba.len(),
            )
        };
        settle(code)
    }

    /// Sends the pending dirty rectangle (and cursors) to the map's holders and extra viewers.
    /// `Ok(false)`: nothing was pending.
    pub fn present(&self, owner: &str, map: i32) -> Result<bool> {
        // SAFETY: the string is valid for the call; the table is version 1.
        let code = unsafe { (self.table.present)(owner.as_ptr(), owner.len(), map) };
        settle(code)
    }

    /// Replaces the cursors of the map (sent on the next `present`).
    pub fn cursors(&self, owner: &str, map: i32, cursors: &[Cursor]) -> Result<bool> {
        let json = Value::Array(cursors.iter().map(Cursor::to_json).collect()).to_string();
        // SAFETY: as above.
        let code = unsafe {
            (self.table.cursors)(owner.as_ptr(), owner.len(), map, json.as_ptr(), json.len())
        };
        settle(code)
    }

    /// Replaces the extra viewers of the map (players without the map item).
    pub fn viewers(&self, owner: &str, map: i32, viewers: &[Uuid]) -> Result<bool> {
        let json =
            Value::Array(viewers.iter().map(|u| json!(uuid_to_string(*u))).collect()).to_string();
        // SAFETY: as above.
        let code = unsafe {
            (self.table.viewers)(owner.as_ptr(), owner.len(), map, json.as_ptr(), json.len())
        };
        settle(code)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_and_spec_json() {
        let c = Cursor::at_pixel(64, 64)
            .rotation(8)
            .name(UiText::plain("Me"));
        let v = c.to_json();
        assert_eq!(v["kind"], "minecraft:player");
        assert_eq!(v["x"], 0);
        assert_eq!(v["z"], 0);
        assert_eq!(v["rotation"], 8);
        assert_eq!(v["name"], "Me");
        let v = Cursor::at_pixel(0, 127).to_json();
        assert_eq!(v["x"], -128);
        assert_eq!(v["z"], 126);
        let spec = MapSpec::new()
            .scale(1)
            .locked(false)
            .center(10, -20)
            .dimension("minecraft:the_nether");
        let v: Value = serde_json::from_str(&spec.to_json()).unwrap();
        assert_eq!(v["scale"], 1);
        assert_eq!(v["locked"], false);
        assert_eq!(v["x"], 10);
        assert_eq!(v["z"], -20);
        assert_eq!(v["dimension"], "minecraft:the_nether");
        assert!(v.get("viewers").is_none());
    }
}
