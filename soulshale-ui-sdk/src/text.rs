//! [`UiText`]: a JSON text component with small style helpers.

use serde_json::{Map, Value, json};

/// A Minecraft text component as JSON. Plain strings are serialized as JSON strings, so markup
/// in them is not interpreted.
#[derive(Clone, Debug, PartialEq)]
pub struct UiText(Value);

impl UiText {
    /// Plain text.
    pub fn plain(text: impl Into<String>) -> UiText {
        UiText(Value::String(text.into()))
    }

    /// Text with a colour (`"#RRGGBB"` or a named colour).
    pub fn color(text: impl Into<String>, color: &str) -> UiText {
        UiText(json!({"text": text.into(), "color": color}))
    }

    /// A text component built from an arbitrary JSON value (`{"text": "Hi", "color": "gold"}`).
    pub fn json(component: Value) -> UiText {
        UiText(component)
    }

    /// A glyph of a bitmap icon font (the font name is `<owner>:<font>`).
    pub fn icon(ch: char, font: &str) -> UiText {
        UiText(json!({"text": ch.to_string(), "font": font}))
    }

    /// Composes parts under an unstyled root, so styles and fonts do not leak between parts.
    pub fn join(parts: impl IntoIterator<Item = UiText>) -> UiText {
        let extra: Vec<Value> = parts.into_iter().map(|p| p.0).collect();
        UiText(json!({"text": "", "extra": extra}))
    }

    fn field(mut self, key: &str, value: Value) -> UiText {
        match &mut self.0 {
            Value::String(s) => {
                let text = std::mem::take(s);
                let mut obj = Map::new();
                obj.insert("text".into(), Value::String(text));
                obj.insert(key.into(), value);
                self.0 = Value::Object(obj);
            }
            Value::Object(obj) => {
                obj.insert(key.into(), value);
            }
            _ => {
                let mut obj = Map::new();
                obj.insert("text".into(), Value::String(String::new()));
                obj.insert("extra".into(), Value::Array(vec![self.0.clone()]));
                obj.insert(key.into(), value);
                self.0 = Value::Object(obj);
            }
        }
        self
    }

    pub fn bold(self) -> UiText {
        self.field("bold", Value::Bool(true))
    }

    pub fn italic(self) -> UiText {
        self.field("italic", Value::Bool(true))
    }

    pub fn underlined(self) -> UiText {
        self.field("underlined", Value::Bool(true))
    }

    pub fn strikethrough(self) -> UiText {
        self.field("strikethrough", Value::Bool(true))
    }

    pub fn font(self, font: &str) -> UiText {
        self.field("font", Value::String(font.to_owned()))
    }

    pub fn value(&self) -> &Value {
        &self.0
    }

    pub fn into_value(self) -> Value {
        self.0
    }

    /// The JSON text component.
    pub fn to_json(&self) -> String {
        serde_json::to_string(&self.0).unwrap_or_else(|_| "\"\"".to_owned())
    }
}

impl From<&str> for UiText {
    fn from(s: &str) -> UiText {
        UiText::plain(s)
    }
}

impl From<String> for UiText {
    fn from(s: String) -> UiText {
        UiText(Value::String(s))
    }
}

impl From<&String> for UiText {
    fn from(s: &String) -> UiText {
        UiText(Value::String(s.clone()))
    }
}

impl From<Value> for UiText {
    fn from(v: Value) -> UiText {
        UiText(v)
    }
}

impl From<&UiText> for UiText {
    fn from(t: &UiText) -> UiText {
        t.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn styles() {
        assert_eq!(UiText::plain("hi").to_json(), "\"hi\"");
        assert_eq!(
            UiText::plain("hi").bold().to_json(),
            r#"{"bold":true,"text":"hi"}"#
        );
        let t = UiText::color("x", "#FFAA00").italic().font("owner:icons");
        assert_eq!(
            t.to_json(),
            r##"{"color":"#FFAA00","font":"owner:icons","italic":true,"text":"x"}"##
        );
        assert_eq!(
            UiText::join([UiText::plain("a"), UiText::color("b", "red")]).to_json(),
            r##"{"extra":["a",{"color":"red","text":"b"}],"text":""}"##
        );
        assert_eq!(
            UiText::icon('\u{E000}', "owner:icons").to_json(),
            "\u{7b}\"font\":\"owner:icons\",\"text\":\"\u{e000}\"\u{7d}"
        );
        assert_eq!(
            UiText::from(UiText::plain("x").bold()).to_json(),
            r#"{"bold":true,"text":"x"}"#
        );
    }
}
