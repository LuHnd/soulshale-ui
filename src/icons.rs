//! `soulshale-ui-icons`: register PNG images as bitmap-font glyphs in the resource pack.
//!
//! Each icon becomes a one-character bitmap provider in `<owner>:<font>` and a texture file
//! under `textures/ui/<font>/`; the code point (`U+E000..U+E3FF`) is handed back to be used in
//! text components as `{"text": "\uE000", "font": "<owner>:<font>"}`.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::{Value, json};

use crate::Shared;
use crate::abi::code;
use crate::lock;
use crate::validate::{check_owner, valid_rel_name};

/// First and one-past-last code points of the icon font.
pub const FIRST: u32 = 0xE000;
pub const END: u32 = 0xE400;

#[derive(Clone, Debug)]
pub struct IconEntry {
    pub name: String,
    pub codepoint: u32,
    pub png: Arc<[u8]>,
    pub height: u32,
    pub ascent: u32,
}

#[derive(Clone, Debug)]
pub struct IconFont {
    pub icons: Vec<IconEntry>,
    pub next_codepoint: u32,
}

impl IconFont {
    fn new() -> IconFont {
        IconFont {
            icons: Vec::new(),
            next_codepoint: FIRST,
        }
    }
}

#[derive(Debug, Default)]
pub struct IconRegistry {
    /// `(owner, font)` -> its icons.
    pub fonts: BTreeMap<(String, String), IconFont>,
}

fn texture_rel(font: &str, name: &str) -> String {
    format!("textures/ui/{font}/{name}.png")
}

fn font_rel(font: &str) -> String {
    format!("font/{font}.json")
}

fn full_path(owner: &str, rel: &str) -> String {
    format!("assets/{owner}/{rel}")
}

/// The JSON of a font with one bitmap provider per icon.
fn font_json(owner: &str, font: &str, icons: &[IconEntry]) -> String {
    let providers: Vec<Value> = icons
        .iter()
        .map(|icon| {
            let ch = char::from_u32(icon.codepoint).unwrap_or('\u{FFFD}');
            json!({
                "type": "bitmap",
                "file": format!("{owner}:ui/{font}/{}.png", icon.name),
                "height": icon.height,
                "ascent": icon.ascent,
                "chars": [ch.to_string()],
            })
        })
        .collect();
    json!({ "providers": providers }).to_string()
}

/// Checks that the bytes are a complete PNG within 1..=256 pixels on each side and 64 KiB.
pub fn validate_png(png: &[u8]) -> Result<(), u32> {
    if png.len() > 64 * 1024 {
        return Err(code::TOO_LARGE);
    }
    if png.is_empty() {
        return Err(code::BAD_SPEC);
    }
    let mut decoder = png::Decoder::new(png);
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(|_| code::BAD_SPEC)?;
    {
        let info = reader.info();
        if info.width == 0 || info.height == 0 || info.width > 256 || info.height > 256 {
            return Err(code::TOO_LARGE);
        }
    }
    let mut buf = vec![0; reader.output_buffer_size()];
    reader.next_frame(&mut buf).map_err(|_| code::BAD_SPEC)?;
    Ok(())
}

impl Shared {
    /// Registers (or replaces) an icon. Returns `(code point, changed)`; `changed == false` means
    /// the same PNG, height and ascent were already registered. The ascent defaults to
    /// `height - 1`.
    pub(crate) fn icons_register(
        &self,
        owner: &str,
        font: &str,
        name: &str,
        png: &[u8],
        height: u32,
    ) -> Result<(u32, bool), u32> {
        self.icons_register_ascent(owner, font, name, png, height, height - 1)
    }

    /// Registers (or replaces) an icon with an explicit `ascent` (0..=64): the GUI pixels from
    /// the baseline up to the glyph top. The default is `height - 1`; a smaller ascent lets a
    /// tall glyph start at the top of its line and hang down across the following rows.
    pub(crate) fn icons_register_ascent(
        &self,
        owner: &str,
        font: &str,
        name: &str,
        png: &[u8],
        height: u32,
        ascent: u32,
    ) -> Result<(u32, bool), u32> {
        check_owner(owner)?;
        if !valid_rel_name(font, 32) || !valid_rel_name(name, 64) {
            return Err(code::BAD_PATH);
        }
        if !(1..=64).contains(&height) || ascent > 64 {
            return Err(code::BAD_SPEC);
        }
        if png.len() > 64 * 1024 {
            return Err(code::TOO_LARGE);
        }
        if !self.pack_enabled() {
            return Err(code::NO_PACK);
        }
        validate_png(png)?;

        let png: Arc<[u8]> = Arc::from(png);
        let key = (owner.to_owned(), font.to_owned());
        let mut icons = lock(&self.icons);
        let mut next = icons.fonts.get(&key).cloned().unwrap_or_else(IconFont::new);
        let codepoint = match next.icons.iter().position(|i| i.name == name) {
            Some(idx) => {
                let old = &next.icons[idx];
                if old.height == height && old.ascent == ascent && old.png.as_ref() == png.as_ref()
                {
                    return Ok((old.codepoint, false));
                }
                let cp = old.codepoint;
                next.icons[idx] = IconEntry {
                    name: name.to_owned(),
                    codepoint: cp,
                    png: Arc::clone(&png),
                    height,
                    ascent,
                };
                cp
            }
            None => {
                if next.next_codepoint >= END {
                    return Err(code::LIMIT);
                }
                let cp = next.next_codepoint;
                next.next_codepoint += 1;
                next.icons.push(IconEntry {
                    name: name.to_owned(),
                    codepoint: cp,
                    png: Arc::clone(&png),
                    height,
                    ascent,
                });
                cp
            }
        };
        let json = font_json(owner, font, &next.icons);
        let puts: Vec<(String, Arc<[u8]>)> = vec![
            (full_path(owner, &texture_rel(font, name)), png),
            (
                full_path(owner, &font_rel(font)),
                Arc::from(json.into_bytes()),
            ),
        ];
        self.pack_apply_owned(owner, &puts, &[])?;
        icons.fonts.insert(key, next);
        Ok((codepoint, true))
    }

    /// Removes an icon and its provider; drops the font file when no icons are left in it.
    pub(crate) fn icons_remove(&self, owner: &str, font: &str, name: &str) -> Result<(), u32> {
        check_owner(owner)?;
        if !valid_rel_name(font, 32) || !valid_rel_name(name, 64) {
            return Err(code::BAD_PATH);
        }
        if !self.pack_enabled() {
            return Err(code::NO_PACK);
        }
        let key = (owner.to_owned(), font.to_owned());
        let mut icons = lock(&self.icons);
        let Some(current) = icons.fonts.get(&key) else {
            return Err(code::NOT_FOUND);
        };
        let Some(idx) = current.icons.iter().position(|i| i.name == name) else {
            return Err(code::NOT_FOUND);
        };
        let mut next = current.clone();
        next.icons.remove(idx);
        let mut puts: Vec<(String, Arc<[u8]>)> = Vec::new();
        let mut removes = vec![full_path(owner, &texture_rel(font, name))];
        if next.icons.is_empty() {
            removes.push(full_path(owner, &font_rel(font)));
        } else {
            let json = font_json(owner, font, &next.icons);
            puts.push((
                full_path(owner, &font_rel(font)),
                Arc::from(json.into_bytes()),
            ));
        }
        self.pack_apply_owned(owner, &puts, &removes)?;
        if next.icons.is_empty() {
            icons.fonts.remove(&key);
        } else {
            icons.fonts.insert(key, next);
        }
        Ok(())
    }

    /// Removes all icons of the owner. Returns whether there was anything to remove.
    pub(crate) fn icons_clear(&self, owner: &str) -> Result<bool, u32> {
        check_owner(owner)?;
        if !self.pack_enabled() {
            return Err(code::NO_PACK);
        }
        let mut icons = lock(&self.icons);
        let keys: Vec<(String, String)> = icons
            .fonts
            .keys()
            .filter(|(o, _)| o == owner)
            .cloned()
            .collect();
        if keys.is_empty() {
            return Ok(false);
        }
        let mut removes = Vec::new();
        for key in &keys {
            if let Some(font) = icons.fonts.get(key) {
                for icon in &font.icons {
                    removes.push(full_path(owner, &texture_rel(&key.1, &icon.name)));
                }
                removes.push(full_path(owner, &font_rel(&key.1)));
            }
        }
        self.pack_apply_owned(owner, &[], &removes)?;
        for key in keys {
            icons.fonts.remove(&key);
        }
        Ok(true)
    }

    /// Whether `rel` (the path after `assets/<owner>/`) is managed by the icons service.
    #[cfg(test)]
    pub(crate) fn icons_reserves(&self, owner: &str, rel: &str) -> bool {
        reserves(&lock(&self.icons), owner, rel)
    }
}

/// Whether the icons service manages `rel` (the path after `assets/<owner>/`) for `owner`.
pub(crate) fn reserves(icons: &IconRegistry, owner: &str, rel: &str) -> bool {
    icons.fonts.keys().any(|(o, font)| {
        o == owner && (rel == font_rel(font) || rel.starts_with(&format!("textures/ui/{font}/")))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;
    use crate::testutil::{png_rgba, test_shared};

    fn shared() -> Arc<Shared> {
        let s = Settings::parse(|_| None, |_| None, |_| None);
        let s = Settings { port: 25565, ..s };
        let sh = test_shared(s);
        sh.serving.store(true, std::sync::atomic::Ordering::Release);
        sh
    }

    #[test]
    fn registers_replaces_and_removes() {
        let sh = shared();
        let png = png_rgba(8, 8, [255, 0, 0, 255]);
        let (cp, changed) = sh
            .icons_register("myplug", "icons", "gem", &png, 8)
            .unwrap();
        assert_eq!(cp, 0xE000);
        assert!(changed);
        {
            let files = sh.files.read().unwrap_or_else(|e| e.into_inner());
            let font = files
                .map
                .get("assets/myplug/font/icons.json")
                .map(|b| String::from_utf8(b.to_vec()).unwrap())
                .unwrap();
            let v: Value = serde_json::from_str(&font).unwrap();
            assert_eq!(v["providers"][0]["type"], "bitmap");
            assert_eq!(v["providers"][0]["file"], "myplug:ui/icons/gem.png");
            assert_eq!(v["providers"][0]["height"], 8);
            assert_eq!(v["providers"][0]["ascent"], 7);
            assert_eq!(
                v["providers"][0]["chars"][0],
                char::from_u32(0xE000).unwrap().to_string()
            );
            assert!(
                files
                    .map
                    .contains_key("assets/myplug/textures/ui/icons/gem.png")
            );
        }
        // Same PNG and height: unchanged, same code point.
        let (cp2, changed) = sh
            .icons_register("myplug", "icons", "gem", &png, 8)
            .unwrap();
        assert_eq!(cp2, 0xE000);
        assert!(!changed);
        // Different height: same code point, replaced.
        let (cp3, changed) = sh
            .icons_register("myplug", "icons", "gem", &png, 10)
            .unwrap();
        assert_eq!(cp3, 0xE000);
        assert!(changed);
        // A second icon gets the next code point and a second provider.
        let png2 = png_rgba(4, 4, [0, 255, 0, 255]);
        let (cp4, _) = sh
            .icons_register("myplug", "icons", "leaf", &png2, 4)
            .unwrap();
        assert_eq!(cp4, 0xE001);
        {
            let files = sh.files.read().unwrap_or_else(|e| e.into_inner());
            let font: Value =
                serde_json::from_slice(files.map.get("assets/myplug/font/icons.json").unwrap())
                    .unwrap();
            let providers = font["providers"].as_array().unwrap();
            assert_eq!(providers.len(), 2);
            assert_eq!(providers[0]["height"], 10);
            assert_eq!(providers[1]["file"], "myplug:ui/icons/leaf.png");
            assert_eq!(providers[1]["chars"][0], "\u{E001}");
        }
        // Reserved paths for the registered font.
        assert!(sh.icons_reserves("myplug", "font/icons.json"));
        assert!(sh.icons_reserves("myplug", "textures/ui/icons/gem.png"));
        assert!(!sh.icons_reserves("myplug", "font/other.json"));
        assert!(!sh.icons_reserves("other", "font/icons.json"));
        // Other files of the owner are not reserved.
        assert_eq!(
            sh.pack_put("myplug", &[("assets/myplug/a.txt", &b"x"[..])]),
            code::OK
        );
        assert_eq!(
            sh.pack_put("myplug", &[("assets/myplug/font/icons.json", b"{}")]),
            code::NOT_OWNER
        );

        sh.icons_remove("myplug", "icons", "gem").unwrap();
        {
            let files = sh.files.read().unwrap_or_else(|e| e.into_inner());
            assert!(
                !files
                    .map
                    .contains_key("assets/myplug/textures/ui/icons/gem.png")
            );
            assert!(files.map.contains_key("assets/myplug/font/icons.json"));
        }
        sh.icons_remove("myplug", "icons", "leaf").unwrap();
        {
            let files = sh.files.read().unwrap_or_else(|e| e.into_inner());
            assert!(!files.map.contains_key("assets/myplug/font/icons.json"));
            assert!(
                !files
                    .map
                    .contains_key("assets/myplug/textures/ui/icons/leaf.png")
            );
            assert!(files.map.contains_key("assets/myplug/a.txt"));
        }
        assert_eq!(
            sh.icons_remove("myplug", "icons", "leaf"),
            Err(code::NOT_FOUND)
        );
        // The font entry is gone, so its paths are no longer reserved.
        assert!(!sh.icons_reserves("myplug", "font/icons.json"));
    }

    #[test]
    fn explicit_ascent_is_written_and_compared() {
        let sh = shared();
        let png = png_rgba(16, 8, [10, 20, 30, 255]);
        let (cp, changed) = sh
            .icons_register_ascent("myplug", "icons", "card", &png, 8, 1)
            .unwrap();
        assert!(changed);
        let font = |sh: &Shared| -> Value {
            let files = sh.files.read().unwrap_or_else(|e| e.into_inner());
            serde_json::from_slice(files.map.get("assets/myplug/font/icons.json").unwrap()).unwrap()
        };
        assert_eq!(font(&sh)["providers"][0]["ascent"], 1);
        assert_eq!(font(&sh)["providers"][0]["height"], 8);
        // Same PNG, height and ascent: unchanged.
        let (cp2, changed) = sh
            .icons_register_ascent("myplug", "icons", "card", &png, 8, 1)
            .unwrap();
        assert_eq!((cp2, changed), (cp, false));
        // Another ascent replaces the provider and keeps the code point.
        let (cp3, changed) = sh
            .icons_register_ascent("myplug", "icons", "card", &png, 8, 3)
            .unwrap();
        assert_eq!((cp3, changed), (cp, true));
        assert_eq!(font(&sh)["providers"][0]["ascent"], 3);
        // The plain register uses `height - 1` as the ascent.
        let (_, changed) = sh
            .icons_register("myplug", "icons", "card", &png, 8)
            .unwrap();
        assert!(changed);
        assert_eq!(font(&sh)["providers"][0]["ascent"], 7);
        assert_eq!(
            sh.icons_register_ascent("myplug", "icons", "card", &png, 8, 65),
            Err(code::BAD_SPEC)
        );
    }

    #[test]
    fn limits_and_validation() {
        let sh = shared();
        let png = png_rgba(2, 2, [1, 2, 3, 255]);
        assert_eq!(
            sh.icons_register("Bad", "icons", "a", &png, 8),
            Err(code::INVALID)
        );
        assert_eq!(
            sh.icons_register("soulshale-ui", "icons", "a", &png, 8),
            Err(code::NOT_OWNER)
        );
        assert_eq!(
            sh.icons_register("p", "Bad", "a", &png, 8),
            Err(code::BAD_PATH)
        );
        assert_eq!(
            sh.icons_register("p", "icons", "a//b", &png, 8),
            Err(code::BAD_PATH)
        );
        assert_eq!(
            sh.icons_register("p", "icons", "/a", &png, 8),
            Err(code::BAD_PATH)
        );
        assert_eq!(
            sh.icons_register("p", "icons", "a", &png, 0),
            Err(code::BAD_SPEC)
        );
        assert_eq!(
            sh.icons_register("p", "icons", "a", &png, 65),
            Err(code::BAD_SPEC)
        );
        assert_eq!(
            sh.icons_register("p", "icons", "a", b"not a png", 8),
            Err(code::BAD_SPEC)
        );
        assert_eq!(
            sh.icons_register("p", "icons", "a", &[], 8),
            Err(code::BAD_SPEC)
        );
        // Too large: PNG over 64 KiB, and a 300x1 PNG.
        let big = png_rgba(64, 64, [0; 4]);
        let mut huge = big.clone();
        // Padding inside the file doesn't matter: raw length is checked first.
        huge.resize(64 * 1024 + 1, 0);
        assert_eq!(
            sh.icons_register("p", "icons", "big", &huge, 8),
            Err(code::TOO_LARGE)
        );
        let wide = png_rgba(300, 1, [255; 4]);
        assert_eq!(
            sh.icons_register("p", "icons", "wide", &wide, 8),
            Err(code::TOO_LARGE)
        );
        // 1024 code points per font; the 1025th fails; no reuse after removal.
        for i in 0..1024 {
            let (cp, _) = sh
                .icons_register("p", "many", &format!("i{i}"), &png, 4)
                .unwrap();
            assert_eq!(cp, 0xE000 + i);
        }
        assert_eq!(
            sh.icons_register("p", "many", "over", &png, 4),
            Err(code::LIMIT)
        );
        sh.icons_remove("p", "many", "i0").unwrap();
        assert_eq!(
            sh.icons_register("p", "many", "new", &png, 4),
            Err(code::LIMIT)
        );
        // clear removes every icon and file of that owner only.
        sh.icons_register("p2", "icons", "x", &png, 4).unwrap();
        assert!(sh.icons_clear("p").unwrap());
        assert!(!sh.icons_clear("p").unwrap());
        {
            let files = sh.files.read().unwrap_or_else(|e| e.into_inner());
            assert!(files.map.keys().all(|k| !k.starts_with("assets/p/")));
            assert!(files.map.contains_key("assets/p2/font/icons.json"));
            assert!(files.map.contains_key("assets/p2/textures/ui/icons/x.png"));
        }
        assert_eq!(sh.icons_clear("Bad"), Err(code::INVALID));
        assert_eq!(sh.icons_clear("minecraft"), Err(code::NOT_OWNER));
    }

    #[test]
    fn icon_width_is_measured() {
        let sh = shared();
        // An 8x8 opaque icon at height 8: 8 px wide, plus the 0.5+1 advance rounding.
        let png = png_rgba(8, 8, [255, 0, 0, 255]);
        let (cp, _) = sh
            .icons_register("myplug", "icons", "gem", &png, 8)
            .unwrap();
        let line = format!(
            r#"[{{"text":"{}","font":"myplug:icons"}}]"#,
            char::from_u32(cp).unwrap()
        );
        let mut m = crate::abi::Measure::default();
        assert_eq!(
            unsafe { sh.hud_measure(line.as_bytes(), 250, &mut m) },
            code::OK
        );
        assert_eq!(m.rows, 1);
        assert_eq!(m.widest_px, 9);
    }

    #[test]
    fn no_pack() {
        let s = Settings::parse(|_| None, |_| None, |_| None);
        let sh = test_shared(s);
        let png = png_rgba(2, 2, [1, 2, 3, 255]);
        assert_eq!(
            sh.icons_register("p", "icons", "a", &png, 8),
            Err(code::NO_PACK)
        );
        assert_eq!(sh.icons_remove("p", "icons", "a"), Err(code::NO_PACK));
        assert_eq!(sh.icons_clear("p"), Err(code::NO_PACK));
    }
}
