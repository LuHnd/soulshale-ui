//! Building the resource pack: the files every pack has, the stored zip layout and its SHA-1.

use std::collections::BTreeMap;
use std::sync::Arc;

use soulshale_plugin::prelude::Uuid;

use crate::settings::Settings;
use crate::text::{self, FileMap};

/// The pack's id on clients (unchanged from v1 so clients replace the same pack).
pub const PACK_ID: Uuid = Uuid {
    hi: 0x736f_756c_7368_616c,
    lo: 0x6568_7564_0000_0001,
};

/// The files every pack has: the shader that moves boss bar text to the corner, the negative
/// space font, the invisible white boss bar and `pack.mcmeta`.
pub fn base_files(s: &Settings) -> BTreeMap<String, Vec<u8>> {
    let bar = include_bytes!("../../assets/bar.png").to_vec();
    let shader = include_str!("../../assets/text.vsh")
        .replace(
            "const float LINE = 10.0;",
            &format!("const float LINE = {}.0;", s.line),
        )
        .replace(
            "const vec2 CORNER = vec2(4.0, 4.0);",
            &format!("const vec2 CORNER = vec2({}.0, {}.0);", s.x, s.y),
        );
    [
        (
            "pack.mcmeta",
            br#"{"pack":{"description":"Server resources","pack_format":34,"supported_formats":{"min_inclusive":34,"max_inclusive":999},"min_format":34,"max_format":999}}"#.to_vec(),
        ),
        ("assets/minecraft/shaders/core/text.vsh", shader.into_bytes()),
        (
            "assets/soulshale-ui/font/space.json",
            text::space_font().into_bytes(),
        ),
        // White boss bars carry HUD text: their bars are invisible.
        (
            "assets/minecraft/textures/gui/sprites/boss_bar/white_background.png",
            bar.clone(),
        ),
        (
            "assets/minecraft/textures/gui/sprites/boss_bar/white_progress.png",
            bar,
        ),
    ]
    .into_iter()
    .map(|(path, data)| (path.to_owned(), data))
    .collect()
}

/// [`base_files`] as the shared file map of [`crate::pack::PackFiles`].
pub fn base_file_map(s: &Settings) -> FileMap {
    base_files(s)
        .into_iter()
        .map(|(path, data)| (path, Arc::from(data)))
        .collect()
}

/// A zip archive of stored (uncompressed) files, in path order and with zero timestamps, so
/// the same files always give the same bytes and SHA-1.
pub fn zip(files: &FileMap) -> Vec<u8> {
    fn u16le(out: &mut Vec<u8>, v: usize) {
        out.extend_from_slice(&u16::try_from(v).unwrap_or(u16::MAX).to_le_bytes());
    }
    fn u32le(out: &mut Vec<u8>, v: usize) {
        out.extend_from_slice(&u32::try_from(v).unwrap_or(u32::MAX).to_le_bytes());
    }
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data) in files {
        let crc = crc32fast::hash(data) as usize;
        let offset = out.len();
        // Local header, then the central directory's entry: version 10, stored, no time.
        for (h, extra) in [(&mut out, false), (&mut central, true)] {
            u32le(h, if extra { 0x0201_4b50 } else { 0x0403_4b50 });
            if extra {
                u16le(h, 10);
            }
            u16le(h, 10);
            u16le(h, 0);
            u16le(h, 0);
            u32le(h, 0);
            u32le(h, crc);
            u32le(h, data.len());
            u32le(h, data.len());
            u16le(h, name.len());
            u16le(h, 0);
            if extra {
                // Comment, disk, attributes, offset.
                u16le(h, 0);
                u16le(h, 0);
                u16le(h, 0);
                u32le(h, 0);
                u32le(h, offset);
            }
            h.extend_from_slice(name.as_bytes());
        }
        out.extend_from_slice(data);
    }
    let start = out.len();
    out.extend_from_slice(&central);
    u32le(&mut out, 0x0605_4b50);
    u16le(&mut out, 0);
    u16le(&mut out, 0);
    u16le(&mut out, files.len());
    u16le(&mut out, files.len());
    u32le(&mut out, central.len());
    u32le(&mut out, start);
    u16le(&mut out, 0);
    out
}

/// The zip and the lowercase hex SHA-1 of its bytes.
pub fn zip_and_sha1(files: &FileMap) -> (Vec<u8>, String) {
    let zip = zip(files);
    let sha1 = sha1_smol::Sha1::from(&zip).digest().to_string();
    (zip, sha1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> Settings {
        Settings {
            port: 0,
            prompt: String::new(),
            bind: "0.0.0.0".into(),
            public_url: String::new(),
            threads: 4,
            required: false,
            max_pack_bytes: 64 * 1024 * 1024,
            rebuild_delay_ms: 1000,
            keep_versions: 2,
            rows: 5,
            width: 250,
            x: 7,
            y: -2,
            line: 12,
            per_owner_rows: 0,
        }
    }

    #[test]
    fn base_pack_has_shader_and_meta() {
        let files = base_file_map(&settings());
        let shader = String::from_utf8_lossy(&files["assets/minecraft/shaders/core/text.vsh"]);
        assert!(shader.contains("LINE = 12.0;") && shader.contains("vec2(7.0, -2.0);"));
        assert!(files.contains_key("pack.mcmeta"));
        assert!(files.contains_key("assets/soulshale-ui/font/space.json"));
        assert!(files["pack.mcmeta"].starts_with(b"{\"pack\":"));
        let zip = zip(&files);
        assert!(zip.starts_with(b"PK\x03\x04"));
        assert!(zip.windows(4).any(|w| w == b"PK\x05\x06"));
        // Every base file name appears in the archive.
        for name in files.keys() {
            assert!(zip.windows(name.len()).any(|w| w == name.as_bytes()));
        }
    }

    #[test]
    fn zip_sha1_is_stable_and_sensitive() {
        let mut files = base_file_map(&settings());
        let (z1, s1) = zip_and_sha1(&files);
        let (z2, s2) = zip_and_sha1(&files);
        assert_eq!(z1, z2);
        assert_eq!(s1, s2);
        assert_eq!(s1.len(), 40);
        assert!(
            s1.bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        );
        // Insertion order doesn't matter: BTreeMap sorts paths.
        let mut reordered = FileMap::new();
        let reversed: Vec<_> = files
            .iter()
            .rev()
            .map(|(k, v)| (k.clone(), Arc::clone(v)))
            .collect();
        for (k, v) in reversed {
            reordered.insert(k, v);
        }
        assert_eq!(zip_and_sha1(&reordered).1, s1);
        files.insert("assets/a/x.txt".into(), Arc::from(&b"hello"[..]));
        let (_, s3) = zip_and_sha1(&files);
        assert_ne!(s3, s1);
    }
}
