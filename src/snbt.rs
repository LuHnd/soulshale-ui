//! A small SNBT writer and compound parser, enough for dialog definitions and the payloads the
//! client sends back from a dialog (`dynamic/custom` actions).

use serde_json::{Map, Number, Value};

/// Writes a JSON value as SNBT (JSON text components and dialog definitions are valid SNBT:
/// quoted keys, `true`/`false`, lists and compounds).
pub fn value(v: &Value) -> String {
    let mut out = String::new();
    write_value(v, &mut out);
    out
}

fn write_value(v: &Value, out: &mut String) {
    match v {
        Value::Null => out.push_str("\"\""),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                out.push_str(&i.to_string());
            } else if let Some(u) = n.as_u64() {
                out.push_str(&u.to_string());
            } else if let Some(f) = n.as_f64() {
                out.push_str(&format!("{f}f"));
            } else {
                out.push('0');
            }
        }
        Value::String(s) => write_string(s, out),
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_value(item, out);
            }
            out.push(']');
        }
        Value::Object(obj) => {
            out.push('{');
            for (i, (k, item)) in obj.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_key(k, out);
                out.push(':');
                write_value(item, out);
            }
            out.push('}');
        }
    }
}

fn write_key(k: &str, out: &mut String) {
    if is_unquoted(k) {
        out.push_str(k);
    } else {
        write_string(k, out);
    }
}

fn write_string(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

fn is_unquoted(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '+'))
}

/// Writes a float with the `f` suffix SNBT needs for a Float tag.
pub fn float(f: f32) -> String {
    if f.is_finite() {
        format!("{f:?}f")
    } else {
        "0.0f".to_owned()
    }
}

/// Parses an SNBT compound into a JSON object. Typed array prefixes are skipped, byte 0/1
/// values become booleans (how a dialog's boolean input and `true`/`false` are encoded) and
/// other numbers become JSON numbers.
pub fn parse_compound(s: &str) -> Result<Map<String, Value>, String> {
    let mut p = Parser {
        chars: s.chars().collect(),
        pos: 0,
    };
    p.ws();
    let v = p.value()?;
    p.ws();
    if p.pos != p.chars.len() {
        return Err(format!("trailing input at {}", p.pos));
    }
    match v {
        Value::Object(o) => Ok(o),
        _ => Err("not a compound".to_owned()),
    }
}

struct Parser {
    chars: Vec<char>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += 1;
        Some(c)
    }

    fn ws(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.pos += 1;
        }
    }

    fn expect(&mut self, c: char) -> Result<(), String> {
        self.ws();
        if self.bump() == Some(c) {
            Ok(())
        } else {
            Err(format!("expected {c:?} at {}", self.pos))
        }
    }

    fn value(&mut self) -> Result<Value, String> {
        self.ws();
        match self.peek() {
            None => Err("unexpected end".to_owned()),
            Some('{') => self.compound(),
            Some('[') => self.list(),
            Some('"' | '\'') => Ok(Value::String(self.quoted()?)),
            Some(_) => self.word(),
        }
    }

    fn compound(&mut self) -> Result<Value, String> {
        self.expect('{')?;
        let mut map = Map::new();
        self.ws();
        if self.peek() == Some('}') {
            self.pos += 1;
            return Ok(Value::Object(map));
        }
        loop {
            self.ws();
            let key = match self.peek() {
                Some('"' | '\'') => self.quoted()?,
                _ => self.unquoted()?,
            };
            if key.is_empty() {
                return Err(format!("empty key at {}", self.pos));
            }
            self.expect(':')?;
            let v = self.value()?;
            map.insert(key, v);
            self.ws();
            match self.bump() {
                Some(',') => continue,
                Some('}') => break,
                _ => return Err(format!("expected ',' or '}}' at {}", self.pos)),
            }
        }
        Ok(Value::Object(map))
    }

    fn list(&mut self) -> Result<Value, String> {
        self.expect('[')?;
        self.ws();
        // Typed array prefix: B;, I; or L;.
        if let Some(c) = self.peek()
            && matches!(c, 'B' | 'I' | 'L')
            && self.chars.get(self.pos + 1) == Some(&';')
        {
            self.pos += 2;
            self.ws();
        }
        let mut items = Vec::new();
        if self.peek() == Some(']') {
            self.pos += 1;
            return Ok(Value::Array(items));
        }
        loop {
            items.push(self.value()?);
            self.ws();
            match self.bump() {
                Some(',') => continue,
                Some(']') => break,
                _ => return Err(format!("expected ',' or ']' at {}", self.pos)),
            }
        }
        Ok(Value::Array(items))
    }

    fn quoted(&mut self) -> Result<String, String> {
        let quote = self.bump().ok_or("expected a quote")?;
        let mut out = String::new();
        loop {
            let c = self.bump().ok_or("unterminated string")?;
            if c == quote {
                return Ok(out);
            }
            if c != '\\' {
                out.push(c);
                continue;
            }
            let e = self.bump().ok_or("unterminated escape")?;
            match e {
                '"' => out.push('"'),
                '\'' => out.push('\''),
                '\\' => out.push('\\'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                'b' => out.push('\u{0008}'),
                'f' => out.push('\u{000c}'),
                'u' => {
                    let mut hex = String::new();
                    for _ in 0..4 {
                        hex.push(self.bump().ok_or("short \\u escape")?);
                    }
                    let n = u32::from_str_radix(&hex, 16).map_err(|_| "bad \\u escape")?;
                    out.push(char::from_u32(n).ok_or("bad \\u escape")?);
                }
                other => out.push(other),
            }
        }
    }

    fn unquoted(&mut self) -> Result<String, String> {
        let start = self.pos;
        while let Some(c) = self.peek() {
            if c.is_whitespace()
                || matches!(c, ':' | ',' | '{' | '}' | '[' | ']' | '=' | '"' | '\'')
            {
                break;
            }
            self.pos += 1;
        }
        Ok(self.chars[start..self.pos].iter().collect())
    }

    fn word(&mut self) -> Result<Value, String> {
        let token = self.unquoted()?;
        if token.is_empty() {
            return Err(format!("expected a value at {}", self.pos));
        }
        if token.eq_ignore_ascii_case("true") {
            return Ok(Value::Bool(true));
        }
        if token.eq_ignore_ascii_case("false") {
            return Ok(Value::Bool(false));
        }
        let (body, suffix) = match token.chars().last() {
            Some(c @ ('b' | 'B' | 's' | 'S' | 'l' | 'L' | 'f' | 'F' | 'd' | 'D')) => {
                (&token[..token.len() - 1], Some(c.to_ascii_lowercase()))
            }
            _ => (token.as_str(), None),
        };
        let lower = body.to_ascii_lowercase();
        let val = match suffix {
            Some('b') => {
                let n: i64 = lower.parse().map_err(|_| format!("bad number {token:?}"))?;
                if n == 0 || n == 1 {
                    return Ok(Value::Bool(n == 1));
                }
                return Ok(Value::Number(Number::from(n)));
            }
            Some('f' | 'd') => {
                let f: f64 = lower.parse().map_err(|_| format!("bad number {token:?}"))?;
                return Ok(Number::from_f64(f)
                    .map(Value::Number)
                    .unwrap_or(Value::String(token)));
            }
            _ => {
                if let Ok(n) = lower.parse::<i64>() {
                    Value::Number(Number::from(n))
                } else if let Ok(f) = lower.parse::<f64>() {
                    Number::from_f64(f)
                        .map(Value::Number)
                        .unwrap_or_else(|| Value::String(token.clone()))
                } else {
                    Value::String(token.clone())
                }
            }
        };
        Ok(val)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn writes_components_and_dialogs() {
        assert_eq!(value(&json!("hi \"there\"\n")), "\"hi \\\"there\\\"\\n\"");
        assert_eq!(
            value(&json!({"text":"Hello","color":"#FFAA00","bold":true})),
            "{bold:true,color:\"#FFAA00\",text:\"Hello\"}"
        );
        assert_eq!(value(&json!([1, 2, "x"])), "[1,2,\"x\"]");
        assert_eq!(float(1.0), "1.0f");
        assert_eq!(float(0.5), "0.5f");
        // The output of a JSON component parses back as SNBT.
        let comp = json!({"text":"","extra":[{"text":"A","font":"owner:icons"}]});
        let parsed = parse_compound(&value(&comp)).unwrap();
        assert_eq!(Value::Object(parsed), comp);
    }

    #[test]
    fn parses_dialog_payloads() {
        let p = parse_compound(
            r#"{session:"12",action:"apply",name:"Bob \"the\" miner",bold:1b,off:0b,size:2.5f,count:3}"#,
        )
        .unwrap();
        assert_eq!(p["session"], json!("12"));
        assert_eq!(p["action"], json!("apply"));
        assert_eq!(p["name"], json!("Bob \"the\" miner"));
        assert_eq!(p["bold"], json!(true));
        assert_eq!(p["off"], json!(false));
        assert_eq!(p["size"], json!(2.5));
        assert_eq!(p["count"], json!(3));
        // Nested values, single quotes and typed array prefixes.
        let p = parse_compound(r#"{a:{x:1},b:['y',"z"],c:[I;1,2],d:'it\'s'}"#).unwrap();
        assert_eq!(p["a"], json!({"x": 1}));
        assert_eq!(p["b"], json!(["y", "z"]));
        assert_eq!(p["c"], json!([1, 2]));
        assert_eq!(p["d"], json!("it's"));
        assert!(parse_compound("[]").is_err());
        assert!(parse_compound("{a:}").is_err());
        assert!(parse_compound("{a:1").is_err());
        assert!(parse_compound("{a:1} extra").is_err());
        assert_eq!(parse_compound("{}").unwrap().len(), 0);
    }
}
