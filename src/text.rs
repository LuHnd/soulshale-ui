//! HUD lines: a text component flattened to characters with their style, measured with the
//! client's glyph advances, wrapped, and marked for the shader.
//!
//! The shader moves GUI text whose color channels all end in binary 011 from its boss bar to the
//! top-left corner. It can't know how wide a line is, so each line ends with negative space as
//! wide as its text: Minecraft centers a line of width 0 on the screen's middle, where the shader
//! expects it.
//!
//! Plain rows (for the action bar and chat fallback without the pack) carry the real colors and
//! no negative space.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use serde_json::{Value, json};

/// The files of the pack: path -> bytes.
pub type FileMap = BTreeMap<String, Arc<[u8]>>;

/// The font of the negative space: `U+E000 + i` moves back `2^i` pixels.
pub const SPACE_FONT: &str = "soulshale-ui:space";
const SPACES: u32 = 11;

/// `assets/soulshale-ui/font/space.json`.
pub fn space_font() -> String {
    let advances: serde_json::Map<String, Value> = (0..SPACES)
        .map(|i| (char_at(i).to_string(), json!(-(1 << i))))
        .collect();
    json!({"providers": [{"type": "space", "advances": advances}]}).to_string()
}

fn char_at(i: u32) -> char {
    char::from_u32(0xE000 + i).unwrap_or(' ')
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Style {
    color: Option<u32>,
    bold: bool,
    italic: bool,
    underlined: bool,
    strikethrough: bool,
    font: Option<String>,
}

const NAMED: [(&str, u32); 16] = [
    ("black", 0x000000),
    ("dark_blue", 0x0000AA),
    ("dark_green", 0x00AA00),
    ("dark_aqua", 0x00AAAA),
    ("dark_red", 0xAA0000),
    ("dark_purple", 0xAA00AA),
    ("gold", 0xFFAA00),
    ("gray", 0xAAAAAA),
    ("dark_gray", 0x555555),
    ("blue", 0x5555FF),
    ("green", 0x55FF55),
    ("aqua", 0x55FFFF),
    ("red", 0xFF5555),
    ("light_purple", 0xFF55FF),
    ("yellow", 0xFFFF55),
    ("white", 0xFFFFFF),
];

fn color(name: &str) -> Option<u32> {
    match name.strip_prefix('#') {
        Some(hex) => u32::from_str_radix(hex, 16).ok(),
        None => NAMED.iter().find(|(n, _)| *n == name).map(|(_, c)| *c),
    }
}

/// Characters of a text component with indexes into `styles`; returns the component's style.
/// Only literal text counts: `translate`, `keybind` and the like depend on the client and can't
/// be measured here.
fn flatten(
    v: &Value,
    parent: &Style,
    chars: &mut Vec<(char, usize)>,
    styles: &mut Vec<Style>,
) -> Style {
    match v {
        Value::String(text) => {
            push(text, parent, chars, styles);
            parent.clone()
        }
        // As in Minecraft, the first element is the parent of the rest: they take its style.
        Value::Array(parts) => {
            let Some((first, rest)) = parts.split_first() else {
                return parent.clone();
            };
            let style = flatten(first, parent, chars, styles);
            for part in rest {
                flatten(part, &style, chars, styles);
            }
            style
        }
        Value::Object(o) => {
            let flag = |key: &str, inherited: bool| {
                o.get(key).and_then(Value::as_bool).unwrap_or(inherited)
            };
            let style = Style {
                color: o
                    .get("color")
                    .and_then(Value::as_str)
                    .and_then(color)
                    .or(parent.color),
                bold: flag("bold", parent.bold),
                italic: flag("italic", parent.italic),
                underlined: flag("underlined", parent.underlined),
                strikethrough: flag("strikethrough", parent.strikethrough),
                font: o
                    .get("font")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .or_else(|| parent.font.clone()),
            };
            if let Some(text) = o.get("text").and_then(Value::as_str) {
                push(text, &style, chars, styles);
            }
            for part in o
                .get("extra")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                flatten(part, &style, chars, styles);
            }
            style
        }
        _ => parent.clone(),
    }
}

fn push(text: &str, style: &Style, chars: &mut Vec<(char, usize)>, styles: &mut Vec<Style>) {
    if styles.last() != Some(style) {
        styles.push(style.clone());
    }
    let i = styles.len() - 1;
    chars.extend(text.chars().filter(|c| !c.is_control()).map(|c| (c, i)));
}

/// One rendered row: its JSON text component and its width in GUI pixels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rendered {
    pub json: String,
    pub width: u32,
}

/// Glyph advances: Minecraft's default font, and the fonts other plugins add to the pack.
pub struct Glyphs {
    default: HashMap<char, f32>,
    fonts: HashMap<String, HashMap<char, f32>>,
    /// The pack generation the cached fonts were read at.
    generation: Option<u64>,
}

impl Glyphs {
    pub fn new() -> Glyphs {
        let mut default = HashMap::new();
        for line in include_str!("../assets/widths.txt").lines() {
            if let Some((advance, chars)) = line.split_once('\t')
                && let Ok(advance) = advance.parse::<f32>()
            {
                default.extend(chars.chars().map(|c| (c, advance)));
            }
        }
        Glyphs {
            default,
            fonts: HashMap::new(),
            generation: None,
        }
    }

    /// Drops cached fonts when the pack files changed since they were read.
    pub fn sync(&mut self, generation: u64) {
        if self.generation != Some(generation) {
            self.fonts.clear();
            self.generation = Some(generation);
        }
    }

    fn advance(&mut self, files: &FileMap, font: Option<&str>, c: char) -> f32 {
        let custom = match font {
            None | Some("minecraft:default" | "default") => None,
            Some(id) => self
                .fonts
                .entry(id.to_owned())
                .or_insert_with(|| load_font(id, files))
                .get(&c)
                .copied(),
        };
        custom
            .or_else(|| self.default.get(&c).copied())
            // Unifont, which the client falls back to: wide for CJK and emoji.
            .unwrap_or(if c >= '\u{2E80}' { 9.0 } else { 6.0 })
    }

    /// Flattens, measures and wraps one line; returns the characters, their styles and advances.
    fn layout(
        &mut self,
        files: &FileMap,
        line: &Value,
        _width: f32,
    ) -> (Vec<(char, usize)>, Vec<Style>, Vec<f32>) {
        let (mut chars, mut styles) = (Vec::new(), Vec::new());
        flatten(line, &Style::default(), &mut chars, &mut styles);
        let advances: Vec<f32> = chars
            .iter()
            .map(|&(c, s)| {
                let style = &styles[s];
                self.advance(files, style.font.as_deref(), c) + if style.bold { 1.0 } else { 0.0 }
            })
            .collect();
        (chars, styles, advances)
    }

    /// The rows of one line of text, as JSON text for boss bars, at most `width` pixels each.
    pub fn rows(&mut self, files: &FileMap, line: &Value, width: f32) -> Vec<Rendered> {
        let (chars, styles, advances) = self.layout(files, line, width);
        wrap(&chars, &advances, width)
            .into_iter()
            .map(|range| row_marked(&chars[range.clone()], &advances[range], &styles))
            .collect()
    }

    /// The rows of one line as plain JSON text components: real colors, no negative space.
    pub fn rows_plain(&mut self, files: &FileMap, line: &Value, width: f32) -> Vec<Rendered> {
        let (chars, styles, advances) = self.layout(files, line, width);
        wrap(&chars, &advances, width)
            .into_iter()
            .map(|range| row_plain(&chars[range.clone()], &advances[range], &styles))
            .collect()
    }
}

/// Breaks at the last space that fits, or anywhere in a word longer than a row.
fn wrap(chars: &[(char, usize)], advances: &[f32], width: f32) -> Vec<std::ops::Range<usize>> {
    let mut rows = Vec::new();
    let (mut start, mut used) = (0, 0.0);
    for i in 0..chars.len() {
        if used + advances[i] > width && i > start {
            let space = (start + 1..=i).rev().find(|&j| chars[j].0 == ' ');
            let (end, next) = space.map_or((i, i), |j| (j, j + 1));
            rows.push(start..end);
            start = next;
            // The space that didn't fit starts no row.
            if start > i {
                used = 0.0;
                continue;
            }
            used = advances[start..i].iter().sum();
        }
        used += advances[i];
    }
    if start < chars.len() || rows.is_empty() {
        rows.push(start..chars.len());
    }
    rows
}

/// A color the shader takes for HUD text: each channel ends in binary 011.
fn mark(rgb: u32) -> u32 {
    rgb & 0xF8_F8F8 | 0x03_0303
}

fn row_width(advances: &[f32]) -> u32 {
    advances.iter().sum::<f32>().round().max(0.0) as u32
}

/// One row as JSON text: runs of one style in marked colors, then the negative space.
fn row_marked(chars: &[(char, usize)], advances: &[f32], styles: &[Style]) -> Rendered {
    let mut parts = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let s = chars[i].1;
        let text: String = chars[i..]
            .iter()
            .take_while(|c| c.1 == s)
            .map(|c| c.0)
            .collect();
        i += text.chars().count();
        let style = &styles[s];
        let rgb = mark(style.color.unwrap_or(0xFF_FFFF));
        // Minecraft's shadow is a quarter of the color; the shader must see the mark on it too.
        let shadow = mark((rgb >> 2) & 0x3F_3F3F) | 0xFF00_0000;
        let mut part = json!({
            "text": text,
            "color": format!("#{rgb:06X}"),
            "shadow_color": shadow.cast_signed(),
        });
        for (key, on) in [
            ("bold", style.bold),
            ("italic", style.italic),
            ("underlined", style.underlined),
            ("strikethrough", style.strikethrough),
        ] {
            if on {
                part[key] = json!(true);
            }
        }
        if let Some(font) = &style.font {
            part["font"] = json!(font);
        }
        parts.push(part);
    }
    let width = row_width(advances);
    let back: String = (0..SPACES)
        .filter(|i| width >> i & 1 == 1)
        .map(char_at)
        .collect();
    parts.push(json!({"text": back, "font": SPACE_FONT}));
    // Under an empty root: the parts of an array would take the first one's style.
    Rendered {
        json: json!({"text": "", "extra": parts}).to_string(),
        width,
    }
}

/// One row as a plain JSON text component: no mark, no negative space.
fn row_plain(chars: &[(char, usize)], advances: &[f32], styles: &[Style]) -> Rendered {
    let width = row_width(advances);
    let mut parts = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let s = chars[i].1;
        let text: String = chars[i..]
            .iter()
            .take_while(|c| c.1 == s)
            .map(|c| c.0)
            .collect();
        i += text.chars().count();
        let style = &styles[s];
        let mut part = json!({"text": text});
        if let Some(rgb) = style.color {
            part["color"] = json!(format!("#{rgb:06X}"));
        }
        for (key, on) in [
            ("bold", style.bold),
            ("italic", style.italic),
            ("underlined", style.underlined),
            ("strikethrough", style.strikethrough),
        ] {
            if on {
                part[key] = json!(true);
            }
        }
        if let Some(font) = &style.font {
            part["font"] = json!(font);
        }
        parts.push(part);
    }
    let json = if parts.is_empty() {
        json!({"text": ""}).to_string()
    } else {
        json!({"text": "", "extra": parts}).to_string()
    };
    Rendered { json, width }
}

/// Advances of a font in the pack (`ns:path` is `assets/ns/font/path.json`): its bitmap and
/// space providers. The first provider with a character wins, as in the client.
fn load_font(id: &str, files: &FileMap) -> HashMap<char, f32> {
    let mut out = HashMap::new();
    let path = |id: &str, dir: &str, ext: &str| {
        let (ns, path) = id.split_once(':').unwrap_or(("minecraft", id));
        format!("assets/{ns}/{dir}/{path}{ext}")
    };
    let Some(font) = files
        .get(&path(id, "font", ".json"))
        .and_then(|f| serde_json::from_slice::<Value>(f).ok())
    else {
        return out;
    };
    for p in font["providers"].as_array().into_iter().flatten() {
        match p["type"].as_str() {
            Some("space") => {
                for (k, advance) in p["advances"].as_object().into_iter().flatten() {
                    if let (Some(c), Some(a)) = (k.chars().next(), advance.as_f64()) {
                        out.entry(c).or_insert(a as f32);
                    }
                }
            }
            Some("bitmap") => {
                let rows: Vec<Vec<char>> = p["chars"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(|r| r.chars().collect())
                    .collect();
                let image = p["file"]
                    .as_str()
                    .and_then(|f| files.get(&path(f, "textures", "")))
                    .and_then(|png| alpha(png));
                let (Some((w, h, alpha)), Some(cols)) = (image, rows.first().map(Vec::len)) else {
                    continue;
                };
                if cols == 0 {
                    continue;
                }
                let (cell_w, cell_h) = (w / cols, h / rows.len());
                if cell_w == 0 || cell_h == 0 {
                    continue;
                }
                let scale = p["height"].as_f64().unwrap_or(8.0) as f32 / cell_h as f32;
                for (r, row) in rows.iter().enumerate() {
                    for (col, &c) in row.iter().enumerate() {
                        if c == '\0' {
                            continue;
                        }
                        // The rightmost column with a pixel that isn't fully transparent.
                        let used = (0..cell_w)
                            .rev()
                            .find(|&x| {
                                (0..cell_h)
                                    .any(|y| alpha[(r * cell_h + y) * w + col * cell_w + x] != 0)
                            })
                            .map_or(0, |x| x + 1);
                        out.entry(c)
                            .or_insert((0.5 + used as f32 * scale).floor() + 1.0);
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// A PNG's width, height and alpha (or gray level, for images without alpha) per pixel.
fn alpha(png: &[u8]) -> Option<(usize, usize, Vec<u8>)> {
    let mut decoder = png::Decoder::new(png);
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).ok()?;
    let (w, h) = (info.width as usize, info.height as usize);
    let (step, at) = match info.color_type {
        png::ColorType::Rgba => (4, 3),
        png::ColorType::GrayscaleAlpha => (2, 1),
        png::ColorType::Grayscale => (1, 0),
        _ => return Some((w, h, vec![255; w * h])),
    };
    Some((
        w,
        h,
        buf[..w * h * step]
            .iter()
            .skip(at)
            .step_by(step)
            .copied()
            .collect(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(row: &str) -> Vec<(String, String)> {
        let v: Value = serde_json::from_str(row).unwrap();
        v["extra"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| {
                let text = p["text"].as_str().unwrap().to_owned();
                (text, p["color"].as_str().unwrap_or("").to_owned())
            })
            .collect()
    }

    #[test]
    fn measures_marks_and_wraps() {
        let mut g = Glyphs::new();
        let files = FileMap::new();
        // The rest of an array takes its first element's style.
        let red = g.rows(&files, &json!([{"text": "a", "color": "red"}, "b"]), 250.0);
        assert_eq!(texts(&red[0].json)[0], ("ab".into(), "#FB5353".into()));
        let line = json!(["", {"text": "ab ", "color": "red"}, {"text": "cd", "extra": [{"text": "!", "bold": true}]}]);
        let rows = g.rows(&files, &line, 250.0);
        assert_eq!(rows.len(), 1);
        let parts = texts(&rows[0].json);
        assert_eq!(parts[0], ("ab ".into(), "#FB5353".into()));
        assert_eq!(parts[1], ("cd".into(), "#FBFBFB".into()));
        // a, b, c, d: 6; space: 4; bold !: 2 + 1. 31 = 16 + 8 + 4 + 2 + 1.
        assert_eq!(
            parts.last().unwrap().0,
            "\u{E000}\u{E001}\u{E002}\u{E003}\u{E004}"
        );

        let rows = g.rows(&files, &json!("aaaa bbbb cccc"), 55.0);
        let row_texts: Vec<String> = rows.iter().map(|r| texts(&r.json)[0].0.clone()).collect();
        assert_eq!(row_texts, ["aaaa bbbb", "cccc"]);
        assert_eq!(rows[0].width, 52);
        let rows = g.rows(&files, &json!("aaaaaaaaaaaa"), 30.0);
        assert_eq!(texts(&rows[0].json)[0].0, "aaaaa");
        assert_eq!(g.rows(&files, &json!(""), 30.0).len(), 1);
        // Unknown wide glyphs (emoji, CJK) take the 9 px fallback, two of them wrap.
        let rows = g.rows(&files, &json!("\u{1F600}\u{1F600}"), 11.0);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].width, 9);
    }

    #[test]
    fn plain_rows_keep_real_colors_and_no_space_suffix() {
        let mut g = Glyphs::new();
        let files = FileMap::new();
        let rows = g.rows_plain(
            &files,
            &json!([{"text": "ab", "color": "red"}, {"text": " c", "bold": true}]),
            250.0,
        );
        assert_eq!(rows.len(), 1);
        let v: Value = serde_json::from_str(&rows[0].json).unwrap();
        let parts = v["extra"].as_array().unwrap();
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0]["text"], "ab");
        assert_eq!(parts[0]["color"], "#FF5555");
        assert_eq!(parts[1]["text"], " c");
        assert_eq!(parts[1]["bold"], true);
        // a, b: 6 + 6; bold space and c: (4 + 1) + (6 + 1).
        assert_eq!(rows[0].width, 24);
        let v = rows[0].json.to_lowercase();
        assert!(!v.contains("soulshale-ui:space"));
        assert!(!v.contains("shadow_color"));
    }

    #[test]
    fn reads_fonts_of_the_pack() {
        let mut files = FileMap::new();
        files.insert(
            "assets/soulshale-ui/font/space.json".to_owned(),
            space_font().into_bytes().into(),
        );
        let mut g = Glyphs::new();
        assert_eq!(g.advance(&files, Some(SPACE_FONT), '\u{E003}'), -8.0);
        assert_eq!(g.advance(&files, Some("x:missing"), 'a'), 6.0);
        assert_eq!(mark(0xFF_FFFF), 0xFB_FBFB);
        // Marking a marked color changes nothing (the shader must see the mark on any input).
        let marked = mark(0x12_3456);
        assert_eq!(mark(marked), marked);
        assert_eq!(marked & 0x07_0707, 0x03_0303);

        // A cached font is dropped when the generation changes.
        g.sync(1);
        assert_eq!(g.advance(&files, Some(SPACE_FONT), '\u{E003}'), -8.0);
        files.remove("assets/soulshale-ui/font/space.json");
        assert_eq!(g.advance(&files, Some(SPACE_FONT), '\u{E003}'), -8.0);
        g.sync(2);
        // The removed font is gone: the private-use char falls back to the wide default.
        assert_eq!(g.advance(&files, Some(SPACE_FONT), '\u{E003}'), 9.0);
    }
}
