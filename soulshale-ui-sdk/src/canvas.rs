//! A 128×128 RGBA drawing buffer that tracks its dirty rectangle and flushes it through
//! `soulshale-ui-map`. Text uses the bundled 5×8 bitmap font ([`crate::font`]).

use crate::Result;
use crate::font::{self, ADVANCE, GLYPH_W};
use crate::maps::MapService;

/// The side of a map in pixels.
pub const SIZE: u32 = 128;

/// An RGBA colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color(pub u8, pub u8, pub u8, pub u8);

impl Color {
    pub const TRANSPARENT: Color = Color(0, 0, 0, 0);
    pub const WHITE: Color = Color(255, 255, 255, 255);
    pub const BLACK: Color = Color(0, 0, 0, 255);
    pub const RED: Color = Color(255, 85, 85, 255);
    pub const GREEN: Color = Color(85, 255, 85, 255);
    pub const BLUE: Color = Color(85, 85, 255, 255);
    pub const YELLOW: Color = Color(255, 255, 85, 255);
    pub const AQUA: Color = Color(85, 255, 255, 255);
    pub const GOLD: Color = Color(255, 170, 0, 255);
    pub const GRAY: Color = Color(128, 128, 128, 255);
    pub const DARK: Color = Color(32, 32, 40, 255);

    pub const fn rgb(r: u8, g: u8, b: u8) -> Color {
        Color(r, g, b, 255)
    }

    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color {
        Color(r, g, b, a)
    }

    /// `0xRRGGBB`.
    pub const fn hex(rgb: u32) -> Color {
        Color(
            ((rgb >> 16) & 0xFF) as u8,
            ((rgb >> 8) & 0xFF) as u8,
            (rgb & 0xFF) as u8,
            255,
        )
    }
}

/// A clipped rectangle on the canvas: `(x, y, width, height)`.
pub type Rect = (u32, u32, u32, u32);

/// An RGBA image (from a PNG) for drawing on a canvas.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    /// `width * height * 4` bytes, RGBA row by row.
    pub rgba: Vec<u8>,
}

impl Image {
    /// Decodes an 8-bit PNG (RGB or RGBA) into RGBA.
    pub fn from_png(png: &[u8]) -> std::result::Result<Image, String> {
        let mut decoder = png::Decoder::new(std::io::Cursor::new(png));
        decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
        let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
        let mut buf = vec![0u8; reader.output_buffer_size()];
        let info = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
        let (w, h) = (info.width, info.height);
        let bytes = &buf[..info.buffer_size()];
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        match info.color_type {
            png::ColorType::Rgba => rgba.extend_from_slice(bytes),
            png::ColorType::Rgb => {
                for px in bytes.chunks_exact(3) {
                    rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
                }
            }
            png::ColorType::GrayscaleAlpha => {
                for px in bytes.chunks_exact(2) {
                    rgba.extend_from_slice(&[px[0], px[0], px[0], px[1]]);
                }
            }
            png::ColorType::Grayscale => {
                for &g in bytes {
                    rgba.extend_from_slice(&[g, g, g, 255]);
                }
            }
            other => return Err(format!("unsupported PNG colour type {other:?}")),
        }
        if rgba.len() != (w * h * 4) as usize {
            return Err("the PNG has an unexpected pixel count".to_owned());
        }
        Ok(Image {
            width: w,
            height: h,
            rgba,
        })
    }
}

#[derive(Clone)]
pub struct Canvas {
    pixels: Vec<u8>,
    dirty: Option<Rect>,
}

impl Default for Canvas {
    fn default() -> Canvas {
        Canvas::new()
    }
}

impl Canvas {
    /// A transparent 128×128 canvas.
    pub fn new() -> Canvas {
        Canvas {
            pixels: vec![0u8; (SIZE * SIZE * 4) as usize],
            dirty: None,
        }
    }

    /// The RGBA pixels (`128 * 128 * 4` bytes, row by row).
    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    /// The area changed since the last [`Canvas::flush`].
    pub fn dirty_rect(&self) -> Option<Rect> {
        self.dirty
    }

    fn mark(&mut self, x: u32, y: u32, w: u32, h: u32) {
        if w == 0 || h == 0 {
            return;
        }
        let r = (x, y, w, h);
        self.dirty = Some(match self.dirty {
            None => r,
            Some((dx, dy, dw, dh)) => {
                let x0 = dx.min(x);
                let y0 = dy.min(y);
                let x1 = (dx + dw).max(x + w);
                let y1 = (dy + dh).max(y + h);
                (x0, y0, x1 - x0, y1 - y0)
            }
        });
    }

    /// Clips a rectangle to the canvas and returns `(x, y, w, h)`.
    fn clip(x: i32, y: i32, w: u32, h: u32) -> Option<(u32, u32, u32, u32)> {
        if w == 0 || h == 0 {
            return None;
        }
        let x0 = x.max(0);
        let y0 = y.max(0);
        let x1 = (x as i64 + w as i64).min(SIZE as i64);
        let y1 = (y as i64 + h as i64).min(SIZE as i64);
        if x1 <= x0 as i64 || y1 <= y0 as i64 {
            return None;
        }
        Some((
            x0 as u32,
            y0 as u32,
            (x1 - x0 as i64) as u32,
            (y1 - y0 as i64) as u32,
        ))
    }

    /// Fills the whole canvas with a colour.
    pub fn clear(&mut self, color: Color) {
        self.fill_rect(0, 0, SIZE, SIZE, color);
    }

    /// Paints a pixel (`x`/`y` outside the canvas are ignored).
    pub fn pixel(&mut self, x: i32, y: i32, color: Color) {
        if x < 0 || y < 0 || x >= SIZE as i32 || y >= SIZE as i32 {
            return;
        }
        let at = ((y as u32 * SIZE + x as u32) * 4) as usize;
        self.pixels[at..at + 4].copy_from_slice(&[color.0, color.1, color.2, color.3]);
        self.mark(x as u32, y as u32, 1, 1);
    }

    /// Fills a rectangle (overwrites pixels, alpha included).
    pub fn fill_rect(&mut self, x: i32, y: i32, w: u32, h: u32, color: Color) {
        let Some((cx, cy, cw, ch)) = Self::clip(x, y, w, h) else {
            return;
        };
        let px = [color.0, color.1, color.2, color.3];
        for row in cy..cy + ch {
            let start = ((row * SIZE + cx) * 4) as usize;
            for col in 0..cw {
                let at = start + (col * 4) as usize;
                self.pixels[at..at + 4].copy_from_slice(&px);
            }
        }
        self.mark(cx, cy, cw, ch);
    }

    /// Draws a rectangular outline `thickness` pixels thick.
    pub fn frame(&mut self, x: i32, y: i32, w: u32, h: u32, thickness: u32, color: Color) {
        if w == 0 || h == 0 || thickness == 0 {
            return;
        }
        let t = thickness.min(w).min(h);
        self.fill_rect(x, y, w, t, color);
        self.fill_rect(x, y + (h - t) as i32, w, t, color);
        self.fill_rect(x, y, t, h, color);
        self.fill_rect(x + (w - t) as i32, y, t, h, color);
    }

    /// A filled/empty progress bar.
    pub fn progress(
        &mut self,
        x: i32,
        y: i32,
        w: u32,
        h: u32,
        fraction: f32,
        background: Color,
        fill: Color,
    ) {
        self.fill_rect(x, y, w, h, background);
        let f = fraction.clamp(0.0, 1.0);
        let filled = (f * w as f32).round() as u32;
        if filled > 0 {
            self.fill_rect(x, y, filled.min(w), h, fill);
        }
    }

    /// The width of a string in pixels at a scale.
    pub fn text_width(text: &str, scale: u32) -> u32 {
        let scale = scale.max(1);
        let chars = text.chars().count() as u32;
        if chars == 0 {
            0
        } else {
            (chars * ADVANCE - 1) * scale
        }
    }

    /// Draws text with the 5×8 font (scale 1: 6 px per character, 128 px fits 21 characters).
    /// Returns the width drawn.
    pub fn text(&mut self, x: i32, y: i32, text: &str, color: Color, scale: u32) -> u32 {
        let scale = scale.max(1);
        let mut cx = x;
        for ch in text.chars() {
            let rows = font::glyph(ch);
            for (ry, bits) in rows.iter().enumerate() {
                for rx in 0..GLYPH_W {
                    if *bits & (1 << rx) != 0 {
                        self.fill_rect(
                            cx + (rx * scale) as i32,
                            y + (ry as u32 * scale) as i32,
                            scale,
                            scale,
                            color,
                        );
                    }
                }
            }
            cx += (ADVANCE * scale) as i32;
        }
        Self::text_width(text, scale)
    }

    /// Draws text centred horizontally at `y`.
    pub fn text_centered(&mut self, y: i32, text: &str, color: Color, scale: u32) {
        let width = Self::text_width(text, scale);
        let x = (SIZE as i32 - width as i32) / 2;
        self.text(x, y, text, color, scale);
    }

    /// Draws `image` scaled to `w`×`h` (nearest neighbour), alpha-blended onto the canvas.
    pub fn image(&mut self, x: i32, y: i32, w: u32, h: u32, image: &Image) {
        if image.width == 0 || image.height == 0 {
            return;
        }
        let Some((cx, cy, cw, ch)) = Self::clip(x, y, w, h) else {
            return;
        };
        for row in cy..cy + ch {
            let sy = (((row as i64 - y as i64) * image.height as i64) / h as i64) as u32;
            let sy = sy.min(image.height - 1);
            for col in cx..cx + cw {
                let sx = (((col as i64 - x as i64) * image.width as i64) / w as i64) as u32;
                let sx = sx.min(image.width - 1);
                let si = ((sy * image.width + sx) * 4) as usize;
                let (sr, sg, sb, sa) = (
                    image.rgba[si],
                    image.rgba[si + 1],
                    image.rgba[si + 2],
                    image.rgba[si + 3],
                );
                if sa == 0 {
                    continue;
                }
                let at = ((row * SIZE + col) * 4) as usize;
                if sa == 255 || self.pixels[at + 3] == 0 {
                    // Opaque source, or drawing over a still-transparent pixel: keep the
                    // source's straight RGBA (a soft icon on a fresh canvas stays soft).
                    self.pixels[at..at + 4].copy_from_slice(&[sr, sg, sb, sa]);
                } else {
                    let a = sa as u32;
                    let inv = 255 - a;
                    for (k, src) in [sr, sg, sb].into_iter().enumerate() {
                        let dst = self.pixels[at + k] as u32;
                        self.pixels[at + k] = ((src as u32 * a + dst * inv + 127) / 255) as u8;
                    }
                    self.pixels[at + 3] = 255;
                }
            }
        }
        self.mark(cx, cy, cw, ch);
    }

    /// Decodes a PNG and draws it scaled to `w`×`h`.
    pub fn image_png(
        &mut self,
        x: i32,
        y: i32,
        w: u32,
        h: u32,
        png: &[u8],
    ) -> std::result::Result<(), String> {
        let image = Image::from_png(png)?;
        self.image(x, y, w, h, &image);
        Ok(())
    }

    /// Uploads the dirty rectangle to the map service and presents it. `Ok(false)`: nothing
    /// was dirty and nothing was pending.
    pub fn flush(&mut self, maps: &MapService, owner: &str, map: i32) -> Result<bool> {
        if let Some((x, y, w, h)) = self.dirty {
            let mut sub = Vec::with_capacity((w * h * 4) as usize);
            for row in y..y + h {
                let start = ((row * SIZE + x) * 4) as usize;
                sub.extend_from_slice(&self.pixels[start..start + (w * 4) as usize]);
            }
            maps.blit(owner, map, x, y, w, h, &sub)?;
            self.dirty = None;
        }
        maps.present(owner, map)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn px(c: &Canvas, x: u32, y: u32) -> [u8; 4] {
        let at = ((y * SIZE + x) * 4) as usize;
        [
            c.pixels()[at],
            c.pixels()[at + 1],
            c.pixels()[at + 2],
            c.pixels()[at + 3],
        ]
    }

    #[test]
    fn drawing_tracks_dirty_rectangles() {
        let mut c = Canvas::new();
        assert_eq!(c.dirty_rect(), None);
        c.fill_rect(10, 20, 4, 5, Color::WHITE);
        assert_eq!(c.dirty_rect(), Some((10, 20, 4, 5)));
        assert_eq!(px(&c, 10, 20), [255, 255, 255, 255]);
        assert_eq!(px(&c, 13, 24), [255, 255, 255, 255]);
        assert_eq!(px(&c, 14, 24), [0, 0, 0, 0]);
        // Clipping: a rectangle crossing the edges only paints the inside.
        c.pixel(100, 100, Color::RED);
        c.fill_rect(126, 126, 10, 10, Color::BLUE);
        assert_eq!(c.dirty_rect(), Some((10, 20, 118, 108)));
        assert_eq!(px(&c, 127, 127), [85, 85, 255, 255]);
        assert_eq!(px(&c, 126, 127), [85, 85, 255, 255]);
        // Progress bar: half filled.
        let mut p = Canvas::new();
        p.progress(0, 0, 100, 4, 0.5, Color::BLACK, Color::GREEN);
        assert_eq!(px(&p, 49, 0), [85, 255, 85, 255]);
        assert_eq!(px(&p, 50, 0), [0, 0, 0, 255]);
        assert_eq!(p.dirty_rect(), Some((0, 0, 100, 4)));
        // Frame.
        let mut f = Canvas::new();
        f.frame(2, 2, 10, 8, 1, Color::AQUA);
        assert_eq!(px(&f, 2, 2), [85, 255, 255, 255]);
        assert_eq!(px(&f, 11, 9), [85, 255, 255, 255]);
        assert_eq!(px(&f, 6, 5), [0, 0, 0, 0]);
    }

    #[test]
    fn text_and_images() {
        assert_eq!(Canvas::text_width("", 1), 0);
        assert_eq!(Canvas::text_width("A", 1), 5);
        assert_eq!(Canvas::text_width("AB", 2), (12 - 1) * 2);
        let mut c = Canvas::new();
        // "A" in the font: row 0 is ..#.. (bit 2) → pixel (2,0) is set.
        let w = c.text(0, 0, "A", Color::WHITE, 1);
        assert_eq!(w, 5);
        assert_eq!(px(&c, 2, 0), [255, 255, 255, 255]);
        assert_eq!(px(&c, 0, 0), [0, 0, 0, 0]);
        assert_eq!(px(&c, 0, 4), [255, 255, 255, 255]);
        // Unknown characters render as '?'.
        let mut q = Canvas::new();
        q.text(0, 0, "\u{4f60}", Color::WHITE, 1);
        let mut real = Canvas::new();
        real.text(0, 0, "?", Color::WHITE, 1);
        assert_eq!(q.pixels(), real.pixels());
        // Scaled text: each font pixel becomes 2×2.
        let mut s = Canvas::new();
        s.text(0, 0, "A", Color::WHITE, 2);
        assert_eq!(px(&s, 4, 0), [255, 255, 255, 255]);
        assert_eq!(px(&s, 5, 1), [255, 255, 255, 255]);
        assert_eq!(px(&s, 0, 0), [0, 0, 0, 0]);
        // Centred text is inside the canvas.
        let mut t = Canvas::new();
        t.text_centered(0, "HI", Color::WHITE, 1);
        assert!(t.dirty_rect().is_some());

        // A 2×1 image: opaque red then transparent, scaled to 4×1 over white.
        let img = Image {
            width: 2,
            height: 1,
            rgba: vec![255, 0, 0, 255, 0, 0, 0, 0],
        };
        let mut i = Canvas::new();
        i.clear(Color::WHITE);
        i.image(0, 0, 4, 1, &img);
        assert_eq!(px(&i, 0, 0), [255, 0, 0, 255]);
        assert_eq!(px(&i, 1, 0), [255, 0, 0, 255]);
        assert_eq!(px(&i, 2, 0), [255, 255, 255, 255]);
        // Alpha blending: half transparent black over white gives grey.
        let img = Image {
            width: 1,
            height: 1,
            rgba: vec![0, 0, 0, 128],
        };
        let mut a = Canvas::new();
        a.clear(Color::WHITE);
        a.image(0, 0, 1, 1, &img);
        assert_eq!(px(&a, 0, 0), [127, 127, 127, 255]);
    }

    #[test]
    fn png_decoding() {
        // A 1×1 RGBA PNG (red, alpha 200), built by the png crate.
        let mut out = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut out, 1, 1);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut w = enc.write_header().unwrap();
            w.write_image_data(&[200, 10, 20, 200]).unwrap();
        }
        let img = Image::from_png(&out).unwrap();
        assert_eq!((img.width, img.height), (1, 1));
        assert_eq!(img.rgba, vec![200, 10, 20, 200]);
        assert!(Image::from_png(b"not a png").is_err());
        let mut c = Canvas::new();
        c.image_png(5, 5, 1, 1, &out).unwrap();
        assert_eq!(px(&c, 5, 5), [200, 10, 20, 200]);
    }
}
