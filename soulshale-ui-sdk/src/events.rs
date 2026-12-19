//! Typed parsers for the UI core's custom events. Subscribe with `load.on_custom("soulshale-ui:menu_click")`
//! and parse `e.data()` with [`MenuClick::parse`] and friends.

use serde_json::{Map, Value};

use crate::{Session, Uuid, uuid_from_str};

fn object(json: &str) -> Option<Map<String, Value>> {
    match serde_json::from_str::<Value>(json) {
        Ok(Value::Object(o)) => Some(o),
        _ => None,
    }
}

fn uuid(o: &Map<String, Value>, key: &str) -> Option<Uuid> {
    uuid_from_str(o.get(key)?.as_str()?)
}

fn string(o: &Map<String, Value>, key: &str) -> Option<String> {
    Some(o.get(key)?.as_str()?.to_owned())
}

fn u64_of(o: &Map<String, Value>, key: &str) -> Option<u64> {
    o.get(key)?.as_u64()
}

/// `soulshale-ui:menu_click`: a click in a chest menu of the core.
#[derive(Clone, Debug)]
pub struct MenuClick {
    pub player: Uuid,
    pub session: Session,
    pub owner: String,
    pub menu: String,
    pub context: String,
    pub slot: i32,
    /// The button id of the clicked slot (`None` for items without one).
    pub button: Option<String>,
    pub mouse: i32,
    /// `pickup`, `quick_move`, `swap`, `clone`, `throw`, `quick_craft`, `pickup_all` or a number.
    pub click: String,
}

impl MenuClick {
    pub fn parse(json: &str) -> Option<MenuClick> {
        let o = object(json)?;
        Some(MenuClick {
            player: uuid(&o, "player")?,
            session: Session(u64_of(&o, "session")?),
            owner: string(&o, "owner")?,
            menu: string(&o, "menu")?,
            context: string(&o, "context")?,
            slot: o.get("slot")?.as_i64()? as i32,
            button: match o.get("button") {
                None | Some(Value::Null) => None,
                Some(Value::String(s)) => Some(s.clone()),
                Some(_) => return None,
            },
            mouse: o.get("mouse")?.as_i64()? as i32,
            click: string(&o, "click")?,
        })
    }
}

/// `soulshale-ui:menu_close`: a menu session ended (`player`, `plugin`, `replaced`, `server`,
/// `leave`, `disabled`, `action` or `error`).
#[derive(Clone, Debug)]
pub struct MenuClose {
    pub player: Uuid,
    pub session: Session,
    pub owner: String,
    pub menu: String,
    pub context: String,
    /// `menu`, `input` or `dialog`.
    pub kind: String,
    pub reason: String,
}

impl MenuClose {
    pub fn parse(json: &str) -> Option<MenuClose> {
        let o = object(json)?;
        Some(MenuClose {
            player: uuid(&o, "player")?,
            session: Session(u64_of(&o, "session")?),
            owner: string(&o, "owner")?,
            menu: string(&o, "menu")?,
            context: string(&o, "context")?,
            kind: string(&o, "kind")?,
            reason: string(&o, "reason")?,
        })
    }
}

/// `soulshale-ui:menu_submit`: the text of an anvil input prompt.
#[derive(Clone, Debug)]
pub struct MenuSubmit {
    pub player: Uuid,
    pub session: Session,
    pub owner: String,
    pub menu: String,
    pub context: String,
    pub value: String,
}

impl MenuSubmit {
    pub fn parse(json: &str) -> Option<MenuSubmit> {
        let o = object(json)?;
        Some(MenuSubmit {
            player: uuid(&o, "player")?,
            session: Session(u64_of(&o, "session")?),
            owner: string(&o, "owner")?,
            menu: string(&o, "menu")?,
            context: string(&o, "context")?,
            value: string(&o, "value")?,
        })
    }
}

/// `soulshale-ui:dialog_action`: a dialog button was clicked.
#[derive(Clone, Debug)]
pub struct DialogAction {
    pub player: Uuid,
    pub session: Session,
    pub owner: String,
    pub dialog: String,
    pub context: String,
    /// The button id.
    pub action: String,
    /// The input values, keyed by the input keys (strings, booleans and numbers).
    pub inputs: Value,
}

impl DialogAction {
    pub fn parse(json: &str) -> Option<DialogAction> {
        let o = object(json)?;
        Some(DialogAction {
            player: uuid(&o, "player")?,
            session: Session(u64_of(&o, "session")?),
            owner: string(&o, "owner")?,
            dialog: string(&o, "dialog")?,
            context: string(&o, "context")?,
            action: string(&o, "action")?,
            inputs: o.get("inputs").cloned().unwrap_or(Value::Null),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UUID: &str = "069a79f4-44e9-4726-a5be-fca90e38aaf5";

    #[test]
    fn parses_payloads() {
        let j = format!(
            r#"{{"player":"{UUID}","session":7,"owner":"plug","menu":"shop","context":"page=1","slot":13,"button":"buy","mouse":0,"click":"pickup"}}"#
        );
        let c = MenuClick::parse(&j).unwrap();
        assert_eq!(c.session, Session(7));
        assert_eq!(c.owner, "plug");
        assert_eq!(c.button.as_deref(), Some("buy"));
        assert_eq!(c.slot, 13);
        assert_eq!(c.uuid_string(), UUID);
        let j = format!(
            r#"{{"player":"{UUID}","session":7,"owner":"plug","menu":"shop","context":"page=1","slot":10,"button":null,"mouse":1,"click":"quick_move"}}"#
        );
        let c = MenuClick::parse(&j).unwrap();
        assert_eq!(c.button, None);
        assert_eq!(c.click, "quick_move");

        let j = format!(
            r#"{{"player":"{UUID}","session":8,"owner":"plug","menu":"m","context":"","kind":"menu","reason":"player"}}"#
        );
        let c = MenuClose::parse(&j).unwrap();
        assert_eq!(c.reason, "player");
        assert_eq!(c.kind, "menu");

        let j = format!(
            r#"{{"player":"{UUID}","session":8,"owner":"plug","menu":"rename","context":"tag","value":"Bob"}}"#
        );
        let s = MenuSubmit::parse(&j).unwrap();
        assert_eq!(s.value, "Bob");
        assert_eq!(s.session, Session(8));

        let j = format!(
            r#"{{"player":"{UUID}","session":9,"owner":"plug","dialog":"dlg","context":"c","action":"apply","inputs":{{"name":"Bob","bold":true,"size":4}}}}"#
        );
        let a = DialogAction::parse(&j).unwrap();
        assert_eq!(a.action, "apply");
        assert_eq!(a.inputs["bold"], true);
        assert_eq!(a.inputs["size"], 4);
        assert!(MenuClick::parse("{}").is_none());
        assert!(MenuClick::parse("nope").is_none());
    }
}

impl MenuClick {
    /// The player's UUID as `069a79f4-…` (for comparing with `Player::uuid()` strings).
    pub fn uuid_string(&self) -> String {
        crate::uuid_to_string(self.player)
    }
}
