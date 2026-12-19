//! JSON helpers shared by the FX, menu and map specs: size checks, field accessors and the
//! conversion of a JSON text component to an SDK `Text`.

use serde_json::{Map, Value};
use soulshale_plugin::prelude::Text;

use crate::abi::code;

/// Largest accepted spec JSON for the FX, menu and map services.
pub const MAX_SPEC_BYTES: usize = 64 * 1024;

/// Parses a spec as a JSON object (`LIMIT` over size, `BAD_JSON` otherwise).
pub fn object(bytes: &[u8]) -> Result<Map<String, Value>, u32> {
    if bytes.len() > MAX_SPEC_BYTES {
        return Err(code::LIMIT);
    }
    let value: Value = serde_json::from_slice(bytes).map_err(|_| code::BAD_JSON)?;
    match value {
        Value::Object(obj) => Ok(obj),
        _ => Err(code::BAD_JSON),
    }
}

pub fn opt_i32(o: &Map<String, Value>, key: &str) -> Result<Option<i32>, u32> {
    match o.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_i64()
            .and_then(|n| i32::try_from(n).ok())
            .map(Some)
            .ok_or(code::BAD_SPEC),
    }
}

pub fn opt_u32(o: &Map<String, Value>, key: &str) -> Result<Option<u32>, u32> {
    match o.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .map(Some)
            .ok_or(code::BAD_SPEC),
    }
}

pub fn opt_u64(o: &Map<String, Value>, key: &str) -> Result<Option<u64>, u32> {
    match o.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_u64().map(Some).ok_or(code::BAD_SPEC),
    }
}

pub fn opt_i64(o: &Map<String, Value>, key: &str) -> Result<Option<i64>, u32> {
    match o.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_i64().map(Some).ok_or(code::BAD_SPEC),
    }
}

pub fn i64_or(o: &Map<String, Value>, key: &str, default: i64) -> Result<i64, u32> {
    Ok(opt_i64(o, key)?.unwrap_or(default))
}

pub fn opt_f32(o: &Map<String, Value>, key: &str) -> Result<Option<f32>, u32> {
    match o.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_f64()
            .filter(|f| f.is_finite())
            .map(|f| Some(f as f32))
            .ok_or(code::BAD_SPEC),
    }
}

pub fn opt_bool(o: &Map<String, Value>, key: &str) -> Result<Option<bool>, u32> {
    match o.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(code::BAD_SPEC),
    }
}

pub fn opt_str(o: &Map<String, Value>, key: &str) -> Result<Option<String>, u32> {
    match o.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(code::BAD_SPEC),
    }
}

pub fn i32_or(o: &Map<String, Value>, key: &str, default: i32) -> Result<i32, u32> {
    Ok(opt_i32(o, key)?.unwrap_or(default))
}

pub fn u32_or(o: &Map<String, Value>, key: &str, default: u32) -> Result<u32, u32> {
    Ok(opt_u32(o, key)?.unwrap_or(default))
}

pub fn u64_or(o: &Map<String, Value>, key: &str, default: u64) -> Result<u64, u32> {
    Ok(opt_u64(o, key)?.unwrap_or(default))
}

pub fn f32_or(o: &Map<String, Value>, key: &str, default: f32) -> Result<f32, u32> {
    Ok(opt_f32(o, key)?.unwrap_or(default))
}

pub fn bool_or(o: &Map<String, Value>, key: &str, default: bool) -> Result<bool, u32> {
    Ok(opt_bool(o, key)?.unwrap_or(default))
}

pub fn str_or(o: &Map<String, Value>, key: &str, default: &str) -> Result<String, u32> {
    Ok(opt_str(o, key)?.unwrap_or_else(|| default.to_owned()))
}

/// An optional text component field.
pub fn opt_component(o: &Map<String, Value>, key: &str) -> Result<Option<Value>, u32> {
    match o.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(
            v @ (Value::String(_)
            | Value::Object(_)
            | Value::Array(_)
            | Value::Number(_)
            | Value::Bool(_)),
        ) => Ok(Some(v.clone())),
    }
}

/// Validates a text component value that came from a nested field.
pub fn valid_component(v: &Value) -> bool {
    !v.is_null()
}

/// Converts a JSON text component to the SDK's `Text`: a JSON string is plain text (so
/// `<gold>` is not interpreted), anything else is a JSON component.
pub fn text_from_value(v: &Value) -> Text {
    match v {
        Value::String(s) => Text::plain(s),
        other => Text::json(other.to_string()),
    }
}

/// `[a-z0-9_-]{1,max}` (ids of menus, buttons, dialog actions).
pub fn valid_id(s: &str, max: usize) -> bool {
    !s.is_empty()
        && s.len() <= max
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

/// A key: 1..=64 bytes, no control characters.
pub fn valid_text_key(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && !s.chars().any(char::is_control)
}

/// A resource location-ish name (`namespace:path`, or a plain name the host qualifies).
pub fn valid_item_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.bytes().all(|b| {
            b.is_ascii_lowercase()
                || b.is_ascii_digit()
                || matches!(b, b':' | b'_' | b'.' | b'-' | b'/')
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn field_helpers() {
        let o = object(br#"{"a":1,"b":-2,"c":"x","d":true,"e":1.5,"f":null}"#).unwrap();
        assert_eq!(i32_or(&o, "a", 0), Ok(1));
        assert_eq!(i32_or(&o, "b", 0), Ok(-2));
        assert_eq!(u32_or(&o, "b", 0), Err(code::BAD_SPEC));
        assert_eq!(str_or(&o, "c", ""), Ok("x".to_owned()));
        assert_eq!(bool_or(&o, "d", false), Ok(true));
        assert_eq!(f32_or(&o, "e", 0.0), Ok(1.5));
        assert_eq!(opt_str(&o, "f"), Ok(None));
        assert_eq!(opt_i32(&o, "c"), Err(code::BAD_SPEC));
        assert_eq!(object(b"[]").unwrap_err(), code::BAD_JSON);
        assert_eq!(object(b"nope").unwrap_err(), code::BAD_JSON);
        assert_eq!(
            object(&vec![b' '; MAX_SPEC_BYTES + 1]).unwrap_err(),
            code::LIMIT
        );
        assert_eq!(opt_component(&o, "c"), Ok(Some(json!("x"))));
        assert_eq!(opt_component(&o, "f"), Ok(None));
        assert!(valid_id("page_next-1", 64));
        assert!(!valid_id("Page", 64));
        assert!(!valid_id("", 64));
        assert!(valid_item_name("minecraft:diamond_sword"));
        assert!(!valid_item_name("Diamond Sword"));
        assert!(!valid_item_name(""));
    }

    #[test]
    fn text_conversion() {
        assert_eq!(text_from_value(&json!("hi")).as_str(), "hi");
        assert!(!text_from_value(&json!("hi")).is_json());
        let t = text_from_value(&json!({"text":"hi","color":"red"}));
        assert!(t.is_json());
        assert_eq!(t.as_str(), r#"{"color":"red","text":"hi"}"#);
    }
}
