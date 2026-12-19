//! Validation shared by the services: owners, keys, UTF-8 and pack paths.

use crate::abi::code;

/// Owner ids reserved for the core itself and for Minecraft's own namespace.
pub const RESERVED_OWNERS: [&str; 2] = ["soulshale-ui", "minecraft"];

/// `[a-z0-9_-]{1,64}` without the reservation check.
pub fn valid_owner_chars(owner: &str) -> bool {
    !owner.is_empty()
        && owner.len() <= 64
        && owner
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

/// An owner a plugin may write as: valid characters and not reserved.
pub fn check_owner(owner: &str) -> Result<(), u32> {
    if !valid_owner_chars(owner) {
        return Err(code::INVALID);
    }
    if RESERVED_OWNERS.contains(&owner) {
        return Err(code::NOT_OWNER);
    }
    Ok(())
}

/// A widget key: 1..=64 bytes, printable characters only (no control characters).
pub fn valid_key(key: &str) -> bool {
    !key.is_empty() && key.len() <= 64 && !key.chars().any(char::is_control)
}

/// A relative name used for icon fonts and icons: `seg/seg/...`, each segment `[a-z0-9_-]+`,
/// total length at most `max`.
pub fn valid_rel_name(name: &str, max: usize) -> bool {
    !name.is_empty()
        && name.len() <= max
        && name.split('/').all(|seg| {
            !seg.is_empty()
                && seg
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
        })
}

/// A pack path of a consumer: `assets/<owner>/<seg>/...`.
///
/// Checks the syntax (`BAD_PATH`) and that the namespace is `owner` (`NOT_OWNER`); core
/// namespaces (`minecraft`, `soulshale-ui`) are someone else's and answer `NOT_OWNER`.
/// Returns the part after `assets/<owner>/`.
pub fn check_pack_path<'a>(owner: &str, path: &'a str) -> Result<&'a str, u32> {
    if path.is_empty() || path.len() > 255 || !path.starts_with("assets/") {
        return Err(code::BAD_PATH);
    }
    let rest = &path["assets/".len()..];
    let mut segments = rest.split('/');
    let Some(ns) = segments.next() else {
        return Err(code::BAD_PATH);
    };
    let mut count = 0;
    for seg in rest.split('/') {
        count += 1;
        if seg.is_empty()
            || seg == "."
            || seg == ".."
            || !seg
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_' || b == b'-')
        {
            return Err(code::BAD_PATH);
        }
    }
    // At least `assets/<ns>/<file>`.
    if count < 2 {
        return Err(code::BAD_PATH);
    }
    if ns != owner {
        return Err(code::NOT_OWNER);
    }
    Ok(&rest[ns.len() + 1..])
}

/// UTF-8 of a byte slice from the ABI boundary.
pub fn utf8(bytes: &[u8]) -> Result<&str, u32> {
    std::str::from_utf8(bytes).map_err(|_| code::INVALID)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owners() {
        assert!(check_owner("soulshale-twitch").is_ok());
        assert_eq!(check_owner(""), Err(code::INVALID));
        assert_eq!(check_owner("Bad"), Err(code::INVALID));
        assert_eq!(check_owner(&"a".repeat(65)), Err(code::INVALID));
        assert_eq!(check_owner("soulshale-ui"), Err(code::NOT_OWNER));
        assert_eq!(check_owner("minecraft"), Err(code::NOT_OWNER));
    }

    #[test]
    fn paths() {
        assert_eq!(check_pack_path("a", "assets/a/b.png"), Ok("b.png"));
        assert_eq!(check_pack_path("a", "assets/a/ui/x.png"), Ok("ui/x.png"));
        assert_eq!(check_pack_path("a", "assets/a/../b"), Err(code::BAD_PATH));
        assert_eq!(check_pack_path("a", "assets/a//b"), Err(code::BAD_PATH));
        assert_eq!(check_pack_path("a", "assets/a/./b"), Err(code::BAD_PATH));
        assert_eq!(check_pack_path("a", "assets/a/"), Err(code::BAD_PATH));
        assert_eq!(check_pack_path("a", "assets/a"), Err(code::BAD_PATH));
        assert_eq!(check_pack_path("a", "assets/a\\b"), Err(code::BAD_PATH));
        assert_eq!(check_pack_path("a", "/assets/a/b"), Err(code::BAD_PATH));
        assert_eq!(check_pack_path("a", "pack.mcmeta"), Err(code::BAD_PATH));
        assert_eq!(
            check_pack_path("a", "assets/minecraft/x"),
            Err(code::NOT_OWNER)
        );
        assert_eq!(check_pack_path("a", "assets/b/x.png"), Err(code::NOT_OWNER));
        assert_eq!(
            check_pack_path("a", "assets/a/x y.png"),
            Err(code::BAD_PATH)
        );
        assert_eq!(
            check_pack_path("a", &format!("assets/a/{}", "x".repeat(300))),
            Err(code::BAD_PATH)
        );
    }

    #[test]
    fn keys_and_names() {
        assert!(valid_key("chat"));
        assert!(valid_key("ключ"));
        assert!(!valid_key(""));
        assert!(!valid_key("a\nb"));
        assert!(!valid_key(&"k".repeat(65)));
        assert!(valid_rel_name("icons", 32));
        assert!(valid_rel_name("my-icons_1/sub", 64));
        assert!(!valid_rel_name("Bad", 32));
        assert!(!valid_rel_name("a//b", 32));
        assert!(!valid_rel_name("/a", 32));
        assert!(!valid_rel_name("a/", 32));
    }
}
