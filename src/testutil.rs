//! Helpers shared by the unit tests.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::Shared;
use crate::events::EventKinds;
use crate::settings::Settings;

/// A solid-colour RGBA PNG.
pub(crate) fn png_rgba(width: u32, height: u32, rgba: [u8; 4]) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().expect("png header");
        let mut data = Vec::with_capacity((width as usize) * (height as usize) * 4);
        for _ in 0..(width as usize) * (height as usize) {
            data.extend_from_slice(&rgba);
        }
        writer.write_image_data(&data).expect("png data");
    }
    out
}

/// A [`Shared`] with no host attached; the pack store accepts changes when a port is set, as
/// it would while the plugin is enabled with a pack server.
pub(crate) fn test_shared(settings: Settings) -> Arc<Shared> {
    let serving = settings.port != 0;
    let shared = Shared::new(settings, EventKinds::default());
    shared.serving.store(serving, Ordering::Release);
    Arc::new(shared)
}

/// The visible characters of a rendered row: the text parts without the negative-space font.
pub(crate) fn row_text(json: &str) -> String {
    let v: serde_json::Value = serde_json::from_str(json).expect("row json");
    let mut out = String::new();
    if let Some(parts) = v["extra"].as_array() {
        for part in parts {
            if part["font"] == crate::text::SPACE_FONT {
                continue;
            }
            if let Some(text) = part["text"].as_str() {
                out.push_str(text);
            }
        }
    } else if let Some(text) = v["text"].as_str() {
        out.push_str(text);
    }
    out
}
