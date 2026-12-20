//! The JSON widget spec of `UiHud::set_widget`: parsing, defaults and validation.

use serde_json::{Value, json};

use crate::abi::code;

/// Largest accepted `spec_json`.
pub const MAX_SPEC_BYTES: usize = 64 * 1024;
/// Most lines a widget may have.
pub const MAX_WIDGET_LINES: usize = 64;
/// Most lines `measure` accepts.
pub const MAX_MEASURE_LINES: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fallback {
    None,
    Actionbar,
    Chat,
}

impl Fallback {
    pub fn name(self) -> &'static str {
        match self {
            Fallback::None => "none",
            Fallback::Actionbar => "actionbar",
            Fallback::Chat => "chat",
        }
    }

    fn parse(s: &str) -> Option<Fallback> {
        match s {
            "none" => Some(Fallback::None),
            "actionbar" => Some(Fallback::Actionbar),
            "chat" => Some(Fallback::Chat),
            _ => None,
        }
    }
}

/// Which rows of a widget are dropped when it has more rows than `max_rows` or the HUD has
/// room for: `end` (the default) keeps the first rows, `start` keeps the last ones.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trim {
    End,
    Start,
}

impl Trim {
    pub fn name(self) -> &'static str {
        match self {
            Trim::End => "end",
            Trim::Start => "start",
        }
    }

    fn parse(s: &str) -> Option<Trim> {
        match s {
            "end" => Some(Trim::End),
            "start" => Some(Trim::Start),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct WidgetSpec {
    pub slot: String,
    pub priority: i32,
    pub order: i32,
    pub max_rows: u32,
    pub visible: bool,
    pub fallback: Fallback,
    pub trim: Trim,
    pub lines: Vec<Value>,
    /// Canonical JSON of the known fields, for "identical content" checks.
    pub canonical: String,
}

fn i32_field(obj: &serde_json::Map<String, Value>, name: &str) -> Result<i32, u32> {
    match obj.get(name) {
        None => Ok(0),
        Some(v) => v
            .as_i64()
            .and_then(|n| i32::try_from(n).ok())
            .ok_or(code::BAD_SPEC),
    }
}

impl WidgetSpec {
    /// Parses a widget spec: `BAD_JSON` when it isn't a JSON object with a `lines` array,
    /// `BAD_SPEC` for wrong field types or unknown `slot`/`fallback`, `LIMIT` for over-size.
    pub fn parse(bytes: &[u8]) -> Result<WidgetSpec, u32> {
        if bytes.len() > MAX_SPEC_BYTES {
            return Err(code::LIMIT);
        }
        let value: Value = serde_json::from_slice(bytes).map_err(|_| code::BAD_JSON)?;
        let obj = value.as_object().ok_or(code::BAD_JSON)?;
        let lines = match obj.get("lines") {
            Some(Value::Array(a)) => a.clone(),
            _ => return Err(code::BAD_JSON),
        };
        if lines.len() > MAX_WIDGET_LINES {
            return Err(code::LIMIT);
        }
        let slot = match obj.get("slot") {
            None => "top_left".to_owned(),
            Some(Value::String(s)) if s == "top_left" => s.clone(),
            Some(_) => return Err(code::BAD_SPEC),
        };
        let priority = i32_field(obj, "priority")?;
        let order = i32_field(obj, "order")?;
        let max_rows = match obj.get("max_rows") {
            None => 0,
            Some(v) => v
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .ok_or(code::BAD_SPEC)?,
        };
        let visible = match obj.get("visible") {
            None => true,
            Some(Value::Bool(b)) => *b,
            Some(_) => return Err(code::BAD_SPEC),
        };
        let fallback = match obj.get("fallback") {
            None => Fallback::None,
            Some(Value::String(s)) => Fallback::parse(s).ok_or(code::BAD_SPEC)?,
            Some(_) => return Err(code::BAD_SPEC),
        };
        let trim = match obj.get("trim") {
            None => Trim::End,
            Some(Value::String(s)) => Trim::parse(s).ok_or(code::BAD_SPEC)?,
            Some(_) => return Err(code::BAD_SPEC),
        };
        let mut spec = WidgetSpec {
            slot,
            priority,
            order,
            max_rows,
            visible,
            fallback,
            trim,
            lines,
            canonical: String::new(),
        };
        spec.canonical = spec.canonical_json();
        Ok(spec)
    }

    /// Canonical JSON of the known fields.
    pub fn canonical_json(&self) -> String {
        json!({
            "slot": self.slot,
            "priority": self.priority,
            "order": self.order,
            "max_rows": self.max_rows,
            "visible": self.visible,
            "fallback": self.fallback.name(),
            "trim": self.trim.name(),
            "lines": self.lines,
        })
        .to_string()
    }

    /// A copy with only `visible` changed.
    pub fn with_visible(&self, visible: bool) -> WidgetSpec {
        let mut next = self.clone();
        next.visible = visible;
        next.canonical = next.canonical_json();
        next
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_unknown_fields() {
        let s = WidgetSpec::parse(br#"{"lines":["hi"],"future_field":{"x":1}}"#).unwrap();
        assert_eq!(s.slot, "top_left");
        assert_eq!(s.priority, 0);
        assert_eq!(s.order, 0);
        assert_eq!(s.max_rows, 0);
        assert!(s.visible);
        assert_eq!(s.fallback, Fallback::None);
        assert_eq!(s.trim, Trim::End);
        assert_eq!(s.lines, vec![Value::String("hi".into())]);

        let full = WidgetSpec::parse(
            br##"{"slot":"top_left","priority":-5,"order":3,"max_rows":7,"visible":false,"fallback":"chat","trim":"start","lines":[]}"##,
        )
        .unwrap();
        assert_eq!(full.priority, -5);
        assert_eq!(full.order, 3);
        assert_eq!(full.max_rows, 7);
        assert!(!full.visible);
        assert_eq!(full.fallback, Fallback::Chat);
        assert_eq!(full.trim, Trim::Start);
        assert!(full.lines.is_empty());

        // Same known fields in another order: same canonical form.
        let a = WidgetSpec::parse(br#"{"lines":["a"],"priority":1}"#).unwrap();
        let b = WidgetSpec::parse(br#"{"priority":1,"lines":["a"]}"#).unwrap();
        assert_eq!(a.canonical, b.canonical);
        let c = WidgetSpec::parse(br#"{"priority":2,"lines":["a"]}"#).unwrap();
        assert_ne!(a.canonical, c.canonical);
    }

    #[test]
    fn rejects_bad_input() {
        assert_eq!(WidgetSpec::parse(b"not json").unwrap_err(), code::BAD_JSON);
        assert_eq!(WidgetSpec::parse(b"[]").unwrap_err(), code::BAD_JSON);
        assert_eq!(
            WidgetSpec::parse(br#"{"lines":"x"}"#).unwrap_err(),
            code::BAD_JSON
        );
        assert_eq!(
            WidgetSpec::parse(br#"{"lines":{}}"#).unwrap_err(),
            code::BAD_JSON
        );
        assert_eq!(
            WidgetSpec::parse(br#"{"slot":"right"}"#).unwrap_err(),
            code::BAD_JSON
        );
        assert_eq!(
            WidgetSpec::parse(br#"{"lines":[],"slot":"bottom_right"}"#).unwrap_err(),
            code::BAD_SPEC
        );
        assert_eq!(
            WidgetSpec::parse(br#"{"lines":[],"fallback":"title"}"#).unwrap_err(),
            code::BAD_SPEC
        );
        assert_eq!(
            WidgetSpec::parse(br#"{"lines":[],"trim":"middle"}"#).unwrap_err(),
            code::BAD_SPEC
        );
        assert_eq!(
            WidgetSpec::parse(br#"{"lines":[],"trim":1}"#).unwrap_err(),
            code::BAD_SPEC
        );
        assert_eq!(
            WidgetSpec::parse(br#"{"lines":[],"priority":"high"}"#).unwrap_err(),
            code::BAD_SPEC
        );
        assert_eq!(
            WidgetSpec::parse(br#"{"lines":[],"priority":99999999999}"#).unwrap_err(),
            code::BAD_SPEC
        );
        assert_eq!(
            WidgetSpec::parse(br#"{"lines":[],"max_rows":-1}"#).unwrap_err(),
            code::BAD_SPEC
        );
        assert_eq!(
            WidgetSpec::parse(br#"{"lines":[],"visible":1}"#).unwrap_err(),
            code::BAD_SPEC
        );
        // 64 lines are fine, 65 are a limit error.
        let sixty_four: String = format!(
            r#"{{"lines":[{}]}}"#,
            (0..64).map(|_| "\"x\"").collect::<Vec<_>>().join(",")
        );
        assert!(WidgetSpec::parse(sixty_four.as_bytes()).is_ok());
        let sixty_five: String = format!(
            r#"{{"lines":[{}]}}"#,
            (0..65).map(|_| "\"x\"").collect::<Vec<_>>().join(",")
        );
        assert_eq!(
            WidgetSpec::parse(sixty_five.as_bytes()).unwrap_err(),
            code::LIMIT
        );
        // Over 64 KiB is a limit error before parsing.
        assert_eq!(
            WidgetSpec::parse(&vec![b' '; MAX_SPEC_BYTES + 1]).unwrap_err(),
            code::LIMIT
        );
    }
}
