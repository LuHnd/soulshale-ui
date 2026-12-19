//! `config.toml`, read once at load. Old v1 keys keep their ranges; new keys have defaults.

use soulshale_plugin::Config;

#[derive(Clone, Debug)]
pub struct Settings {
    // Pack
    pub port: u16,
    pub prompt: String,
    pub bind: String,
    /// Base URL without a trailing `/`, or empty when the address comes from the handshake.
    pub public_url: String,
    pub threads: usize,
    pub required: bool,
    pub max_pack_bytes: usize,
    pub rebuild_delay_ms: u64,
    pub keep_versions: usize,
    // HUD
    pub rows: usize,
    pub width: u32,
    /// Where the first line starts, in GUI pixels from the top-left corner.
    pub x: i64,
    pub y: i64,
    /// Distance between lines in GUI pixels.
    pub line: i64,
    pub per_owner_rows: usize,
}

fn clamp(v: i64, lo: i64, hi: i64) -> i64 {
    v.clamp(lo, hi)
}

impl Settings {
    pub fn from_config(c: &Config) -> Settings {
        Settings::parse(|k| c.int(k).ok(), |k| c.string(k).ok(), |k| c.bool(k).ok())
    }

    pub fn parse(
        int: impl Fn(&str) -> Option<i64>,
        string: impl Fn(&str) -> Option<String>,
        flag: impl Fn(&str) -> Option<bool>,
    ) -> Settings {
        let max_mb = clamp(int("max-pack-mb").unwrap_or(64), 1, 512);
        let public_url = string("public-url")
            .unwrap_or_default()
            .trim()
            .trim_end_matches('/')
            .to_owned();
        let bind = string("bind").unwrap_or_default();
        Settings {
            port: clamp(int("port").unwrap_or(0), 0, 65535) as u16,
            prompt: string("prompt").unwrap_or_default(),
            bind: if bind.trim().is_empty() {
                "0.0.0.0".to_owned()
            } else {
                bind.trim().to_owned()
            },
            public_url,
            threads: clamp(int("threads").unwrap_or(4), 1, 16) as usize,
            required: flag("required").unwrap_or(false),
            max_pack_bytes: (max_mb as usize) * 1024 * 1024,
            rebuild_delay_ms: clamp(int("rebuild-delay-ms").unwrap_or(1000), 0, 10_000) as u64,
            keep_versions: clamp(int("keep-versions").unwrap_or(2), 1, 8) as usize,
            rows: clamp(int("rows").unwrap_or(5), 1, 20) as usize,
            width: clamp(int("width").unwrap_or(250), 50, 1000) as u32,
            x: clamp(int("x").unwrap_or(4), -1000, 1000),
            y: clamp(int("y").unwrap_or(4), -1000, 1000),
            line: clamp(int("line").unwrap_or(10), 0, 100),
            per_owner_rows: clamp(int("per-owner-rows").unwrap_or(0), 0, 1000) as usize,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_clamps() {
        let mut ints = std::collections::HashMap::new();
        ints.insert("port", 25565i64);
        ints.insert("rows", 100);
        ints.insert("width", 10);
        ints.insert("threads", 99);
        ints.insert("line", -5);
        ints.insert("max-pack-mb", 1000);
        let s = Settings::parse(
            |k| ints.get(k).copied(),
            |k| (k == "public-url").then(|| " https://play.example.com/pack/ ".to_owned()),
            |_| None,
        );
        assert_eq!(s.port, 25565);
        assert_eq!(s.rows, 20);
        assert_eq!(s.width, 50);
        assert_eq!(s.threads, 16);
        assert_eq!(s.line, 0);
        assert_eq!(s.max_pack_bytes, 512 * 1024 * 1024);
        assert_eq!(s.public_url, "https://play.example.com/pack");
        assert_eq!(s.bind, "0.0.0.0");
        assert_eq!(s.keep_versions, 2);
        assert_eq!(s.rebuild_delay_ms, 1000);
        assert_eq!(s.per_owner_rows, 0);
        assert!(!s.required);

        let d = Settings::parse(|_| None, |_| None, |_| None);
        assert_eq!(d.port, 0);
        assert_eq!(d.rows, 5);
        assert_eq!(d.width, 250);
        assert_eq!(d.x, 4);
        assert_eq!(d.y, 4);
        assert_eq!(d.line, 10);
        assert_eq!(d.threads, 4);
    }
}
