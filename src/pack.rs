//! The server's resource pack: this plugin's files and those other plugins add, zipped and served
//! over HTTP, then offered to each player at the address it connected to.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::time::{Duration, Instant};

use soulshale_plugin::abi;
use soulshale_plugin::prelude::*;

use crate::{Shared, lock, text};

/// The pack's id on clients.
pub const PACK_ID: Uuid = Uuid {
    hi: 0x736f_756c_7368_616c,
    lo: 0x6568_7564_0000_0001,
};

/// The files every pack has.
pub fn base_files(s: &crate::Settings) -> BTreeMap<String, Vec<u8>> {
    let bar = include_bytes!("../assets/bar.png").to_vec();
    let shader = include_str!("../assets/text.vsh")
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
        ("assets/soulshale-hud/font/space.json", text::space_font().into_bytes()),
        // White boss bars carry HUD text: their bars are invisible.
        ("assets/minecraft/textures/gui/sprites/boss_bar/white_background.png", bar.clone()),
        ("assets/minecraft/textures/gui/sprites/boss_bar/white_progress.png", bar),
    ]
    .into_iter()
    .map(|(path, data)| (path.to_owned(), data))
    .collect()
}

/// The built pack: the zip and its SHA-1.
pub struct Pack {
    pub zip: Vec<u8>,
    pub sha1: String,
}

impl Shared {
    /// Builds the pack and serves it until the plugin is disabled, rebuilding it a second after
    /// other plugins stop changing its files.
    pub(crate) fn run_pack(&self) {
        let port = self.settings.port;
        let listener = match TcpListener::bind(("0.0.0.0", port))
            .and_then(|l| l.set_nonblocking(true).map(|()| l))
        {
            Ok(listener) => listener,
            Err(e) => {
                soulshale_plugin::warn!("cannot serve the resource pack on port {port}: {e}");
                return;
            }
        };
        while !self.stopped() {
            let due = lock(&self.changed).is_some_and(|t| t.elapsed() >= Duration::from_secs(1));
            if due {
                *lock(&self.changed) = None;
                self.build();
            }
            match listener.accept() {
                Ok((stream, _)) => {
                    let pack = lock(&self.pack).clone();
                    if let Some(pack) = pack {
                        serve(stream, &pack.zip, || self.stopped());
                    }
                }
                Err(_) => std::thread::sleep(Duration::from_millis(250)),
            }
        }
    }

    fn build(&self) {
        let zip = zip(&lock(&self.files));
        let sha1 = sha1_smol::Sha1::from(&zip).digest().to_string();
        let size = zip.len();
        let old = lock(&self.pack).replace(Arc::new(Pack { zip, sha1 }));
        if old.is_none() {
            soulshale_plugin::info!(
                "resource pack: {} KB, port {}",
                size / 1024,
                self.settings.port
            );
        }
        if let Ok(players) = Player::online() {
            for player in players {
                self.push_pack(&player);
            }
        }
    }

    /// Adds or replaces a file of the pack; the pack follows a second after the last change.
    pub(crate) fn add_file(&self, path: String, data: Vec<u8>) {
        lock(&self.files).insert(path, data);
        lock(&self.glyphs).forget();
        *lock(&self.changed) = Some(Instant::now());
    }

    /// Offers the pack, at the address the player connected to.
    pub(crate) fn push_pack(&self, player: &Player) {
        let Some(pack) = lock(&self.pack).clone() else {
            return;
        };
        let mut virtual_host = String::new();
        let _ = player.client(|info| {
            let offset = std::mem::offset_of!(abi::players::ClientInfo, virtual_host);
            // Servers before ABI 1.8 don't have the field.
            if info.size as usize >= offset + size_of::<abi::Str>() && info.virtual_host.len > 0 {
                // SAFETY: the host lends the string for the call.
                let bytes = unsafe {
                    std::slice::from_raw_parts(info.virtual_host.ptr, info.virtual_host.len)
                };
                virtual_host = String::from_utf8_lossy(bytes).into_owned();
            }
        });
        let host = host(&virtual_host);
        if host.is_empty() {
            return;
        }
        let url = format!(
            "http://{host}:{}/pack-{}.zip",
            self.settings.port,
            &pack.sha1[..8]
        );
        let prompt = Text::plain(&self.settings.prompt);
        let spec = abi::players::ResourcePackSpec {
            size: abi::size_of::<abi::players::ResourcePackSpec>(),
            id: PACK_ID,
            url: abi::Str::new(&url),
            hash: abi::Str::new(&pack.sha1),
            prompt: prompt.raw(),
            required: 0,
        };
        if let Err(e) = soulshale_plugin::raw::players::push_resource_pack(player.uuid(), &spec) {
            soulshale_plugin::warn!("resource pack: {e}");
        }
    }
}

/// The host a player connected to, from its handshake's `host:port`; Forge and BungeeCord
/// append data after a NUL.
fn host(virtual_host: &str) -> &str {
    let host = virtual_host.split('\0').next().unwrap_or_default();
    host.rsplit_once(':').map_or(host, |(host, _)| host)
}

/// A zip archive of stored (uncompressed) files: PNGs don't compress anyway.
fn zip(files: &BTreeMap<String, Vec<u8>>) -> Vec<u8> {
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

/// Answers one HTTP request with the pack, whatever was asked, within 30 seconds: a client
/// that trickles bytes can't hold the thread, or the plugin's shutdown, any longer.
// ponytail: one client at a time; a thread per client if many players join at once.
fn serve(mut stream: TcpStream, pack: &[u8], stopped: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    let left = || {
        deadline
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero() && !stopped())
    };
    let _ = stream.set_nonblocking(false);
    let mut request = Vec::new();
    let mut buf = [0; 1024];
    while !request.windows(4).any(|w| w == b"\r\n\r\n") && request.len() < 8192 {
        let Some(time) = left() else { return };
        let _ = stream.set_read_timeout(Some(time));
        match stream.read(&mut buf) {
            Ok(0) | Err(_) => return,
            Ok(n) => request.extend_from_slice(&buf[..n]),
        }
    }
    if !request.starts_with(b"GET ") {
        let _ = stream.write_all(b"HTTP/1.1 405 Method Not Allowed\r\nConnection: close\r\n\r\n");
        return;
    }
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/zip\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        pack.len()
    );
    for chunk in std::iter::once(head.as_bytes()).chain(pack.chunks(16 * 1024)) {
        let Some(time) = left() else { return };
        let _ = stream.set_write_timeout(Some(time));
        if stream.write_all(chunk).is_err() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts() {
        assert_eq!(host("play.example.com:26759"), "play.example.com");
        assert_eq!(host("example.com\0FML3\0:25565"), "example.com");
        assert_eq!(host(""), "");
    }

    #[test]
    fn zips() {
        let settings = crate::Settings {
            port: 0,
            prompt: String::new(),
            rows: 5,
            width: 250,
            x: 7,
            y: -2,
            line: 12,
        };
        let files = base_files(&settings);
        let shader = String::from_utf8_lossy(&files["assets/minecraft/shaders/core/text.vsh"]);
        assert!(shader.contains("LINE = 12.0;") && shader.contains("vec2(7.0, -2.0);"));
        let zip = zip(&files);
        assert!(zip.starts_with(b"PK\x03\x04"));
        assert!(zip.windows(4).any(|w| w == b"PK\x05\x06"));
    }
}
