//! The JSON spec of `UiMenu::open` / `update`: menus (chest layouts), text input prompts (anvil)
//! and native dialogs, with parsing, validation, canonical JSON and dialog SNBT generation.

use serde_json::{Map, Value, json};

use crate::abi::code;
use crate::snbt;
use crate::spec::{self, valid_id, valid_item_name, valid_text_key};

/// The custom action id of the core's dialogs. Every dialog button sends
/// `dynamic/custom` with this id and `{session, action}` plus the input values.
pub const DIALOG_ACTION_ID: &str = "soulshale-ui:dialog";

pub const MAX_SLOTS: usize = 54;
pub const MAX_LORE: usize = 32;
pub const MAX_DIALOG_INPUTS: usize = 16;
pub const MAX_DIALOG_BUTTONS: usize = 16;
pub const MAX_DIALOG_BODY: usize = 16;
pub const MAX_CONTEXT: usize = 1024;
pub const MAX_INPUT_LENGTH: usize = 256;

/// Which menu layouts (`minecraft:menu` names) a plugin menu may use, with their slot count.
const LAYOUTS: [(&str, u32); 6] = [
    ("minecraft:generic_9x1", 9),
    ("minecraft:generic_9x2", 18),
    ("minecraft:generic_9x3", 27),
    ("minecraft:generic_9x4", 36),
    ("minecraft:generic_9x5", 45),
    ("minecraft:generic_9x6", 54),
];
/// The anvil layout of `kind: "input"`: input 0, input 1, result 2.
pub const INPUT_LAYOUT: &str = "minecraft:anvil";
pub const INPUT_SLOTS: u32 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuKind {
    Menu,
    Input,
    Dialog,
}

impl MenuKind {
    pub fn name(self) -> &'static str {
        match self {
            MenuKind::Menu => "menu",
            MenuKind::Input => "input",
            MenuKind::Dialog => "dialog",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SlotSpec {
    pub slot: u32,
    pub item: String,
    pub count: u32,
    pub name: Option<Value>,
    pub lore: Vec<Value>,
    pub glint: bool,
    pub item_model: Option<String>,
    pub button: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DialogButton {
    pub id: String,
    pub label: Option<Value>,
    pub tooltip: Option<Value>,
    pub width: Option<u32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DialogOption {
    pub id: String,
    pub display: Option<Value>,
    pub initial: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum DialogInput {
    Text {
        key: String,
        label: Option<Value>,
        initial: String,
        max_length: Option<u32>,
        width: Option<u32>,
    },
    Bool {
        key: String,
        label: Option<Value>,
        initial: bool,
        on_true: Option<Value>,
        on_false: Option<Value>,
    },
    Option {
        key: String,
        label: Option<Value>,
        options: Vec<DialogOption>,
    },
    Number {
        key: String,
        label: Option<Value>,
        start: f32,
        end: f32,
        step: Option<f32>,
        initial: Option<f32>,
        label_format: Option<String>,
    },
}

impl DialogInput {
    pub fn key(&self) -> &str {
        match self {
            DialogInput::Text { key, .. }
            | DialogInput::Bool { key, .. }
            | DialogInput::Option { key, .. }
            | DialogInput::Number { key, .. } => key,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialogType {
    Notice,
    Confirmation,
    MultiAction,
}

impl DialogType {
    pub fn name(self) -> &'static str {
        match self {
            DialogType::Notice => "notice",
            DialogType::Confirmation => "confirmation",
            DialogType::MultiAction => "multi_action",
        }
    }

    fn nbt_name(self) -> &'static str {
        match self {
            DialogType::Notice => "minecraft:notice",
            DialogType::Confirmation => "minecraft:confirmation",
            DialogType::MultiAction => "minecraft:multi_action",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AfterAction {
    Close,
    None,
    WaitForResponse,
}

impl AfterAction {
    pub fn name(self) -> &'static str {
        match self {
            AfterAction::Close => "close",
            AfterAction::None => "none",
            AfterAction::WaitForResponse => "wait_for_response",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct DialogSpec {
    pub dialog_type: DialogType,
    pub title: Value,
    pub body: Vec<Value>,
    pub inputs: Vec<DialogInput>,
    pub action: Option<DialogButton>,
    pub yes: Option<DialogButton>,
    pub no: Option<DialogButton>,
    pub actions: Vec<DialogButton>,
    pub can_close_with_escape: bool,
    pub pause: bool,
    pub after_action: AfterAction,
}

#[derive(Clone, Debug)]
pub struct ParsedSpec {
    pub kind: MenuKind,
    pub id: String,
    pub context: String,
    pub title: Value,
    pub layout: String,
    pub container_slots: u32,
    pub slots: Vec<SlotSpec>,
    pub dialog: Option<DialogSpec>,
    pub canonical: String,
}

impl ParsedSpec {
    pub fn slot(&self, slot: u32) -> Option<&SlotSpec> {
        self.slots.iter().find(|s| s.slot == slot)
    }

    /// The button id of a menu slot (`None` for empty slots or items without a button).
    pub fn button_at(&self, slot: u32) -> Option<&str> {
        self.slot(slot).and_then(|s| s.button.as_deref())
    }
}

fn parse_layout(name: &str) -> Result<(String, u32), u32> {
    let full = if name.contains(':') {
        name.to_owned()
    } else {
        format!("minecraft:{name}")
    };
    LAYOUTS
        .iter()
        .find(|(layout, _)| *layout == full)
        .map(|(layout, slots)| ((*layout).to_owned(), *slots))
        .ok_or(code::BAD_SPEC)
}

fn parse_slot(v: &Value, container_slots: u32) -> Result<SlotSpec, u32> {
    let obj = v.as_object().ok_or(code::BAD_SPEC)?;
    let slot = spec::opt_u32(obj, "slot")?.ok_or(code::BAD_SPEC)?;
    if slot >= container_slots {
        return Err(code::BAD_SPEC);
    }
    let item = spec::opt_str(obj, "item")?.ok_or(code::BAD_SPEC)?;
    if !valid_item_name(&item) {
        return Err(code::BAD_SPEC);
    }
    let count = spec::u32_or(obj, "count", 1)?;
    if !(1..=64).contains(&count) {
        return Err(code::BAD_SPEC);
    }
    let name = spec::opt_component(obj, "name")?;
    let lore = match obj.get("lore") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(a)) => {
            if a.len() > MAX_LORE {
                return Err(code::LIMIT);
            }
            if a.iter().any(|v| !spec::valid_component(v)) {
                return Err(code::BAD_SPEC);
            }
            a.clone()
        }
        Some(_) => return Err(code::BAD_SPEC),
    };
    let glint = spec::bool_or(obj, "glint", false)?;
    let item_model = match spec::opt_str(obj, "item_model")? {
        Some(m) if valid_item_name(&m) => Some(m),
        Some(_) => return Err(code::BAD_SPEC),
        None => None,
    };
    let button = match spec::opt_str(obj, "button")? {
        Some(b) if valid_text_key(&b) => Some(b),
        Some(_) => return Err(code::BAD_SPEC),
        None => None,
    };
    Ok(SlotSpec {
        slot,
        item,
        count,
        name,
        lore,
        glint,
        item_model,
        button,
    })
}

fn parse_menu_slots(obj: &Map<String, Value>, container_slots: u32) -> Result<Vec<SlotSpec>, u32> {
    let list = match obj.get("slots") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(a)) => a.clone(),
        Some(_) => return Err(code::BAD_SPEC),
    };
    if list.len() > MAX_SLOTS {
        return Err(code::LIMIT);
    }
    let mut slots: Vec<SlotSpec> = Vec::with_capacity(list.len());
    for item in &list {
        let slot = parse_slot(item, container_slots)?;
        if slots.iter().any(|s| s.slot == slot.slot) {
            return Err(code::BAD_SPEC);
        }
        slots.push(slot);
    }
    slots.sort_by_key(|s| s.slot);
    Ok(slots)
}

fn parse_input_key(v: Option<&Value>) -> Result<String, u32> {
    let key = v.and_then(Value::as_str).ok_or(code::BAD_SPEC)?;
    let ok = !key.is_empty()
        && key.len() <= 32
        && key
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        && key != "session"
        && key != "action";
    if ok {
        Ok(key.to_owned())
    } else {
        Err(code::BAD_SPEC)
    }
}

fn parse_button(v: &Value) -> Result<DialogButton, u32> {
    let obj = v.as_object().ok_or(code::BAD_SPEC)?;
    let id = spec::opt_str(obj, "id")?.ok_or(code::BAD_SPEC)?;
    if !valid_id(&id, 64) {
        return Err(code::BAD_SPEC);
    }
    let label = spec::opt_component(obj, "label")?;
    let tooltip = spec::opt_component(obj, "tooltip")?;
    let width = spec::opt_u32(obj, "width")?;
    if let Some(w) = width
        && !(1..=1024).contains(&w)
    {
        return Err(code::BAD_SPEC);
    }
    Ok(DialogButton {
        id,
        label,
        tooltip,
        width,
    })
}

fn parse_dialog_input(v: &Value) -> Result<DialogInput, u32> {
    let obj = v.as_object().ok_or(code::BAD_SPEC)?;
    let kind = spec::opt_str(obj, "type")?.ok_or(code::BAD_SPEC)?;
    let kind = kind.strip_prefix("minecraft:").unwrap_or(&kind);
    let key = parse_input_key(obj.get("key"))?;
    let label = spec::opt_component(obj, "label")?;
    Ok(match kind {
        "text" => {
            let initial = spec::str_or(obj, "initial", "")?;
            if initial.len() > MAX_INPUT_LENGTH || initial.chars().any(char::is_control) {
                return Err(code::BAD_SPEC);
            }
            let max_length = spec::opt_u32(obj, "max_length")?;
            if let Some(n) = max_length
                && !(1..=1024).contains(&n)
            {
                return Err(code::BAD_SPEC);
            }
            let width = spec::opt_u32(obj, "width")?;
            if let Some(w) = width
                && !(1..=1024).contains(&w)
            {
                return Err(code::BAD_SPEC);
            }
            DialogInput::Text {
                key,
                label,
                initial,
                max_length,
                width,
            }
        }
        "boolean" => DialogInput::Bool {
            key,
            label,
            initial: spec::bool_or(obj, "initial", false)?,
            on_true: spec::opt_component(obj, "on_true")?,
            on_false: spec::opt_component(obj, "on_false")?,
        },
        "single_option" => {
            let list = match obj.get("options") {
                Some(Value::Array(a)) => a.clone(),
                _ => return Err(code::BAD_SPEC),
            };
            if list.is_empty() || list.len() > MAX_DIALOG_BUTTONS {
                return Err(if list.len() > MAX_DIALOG_BUTTONS {
                    code::LIMIT
                } else {
                    code::BAD_SPEC
                });
            }
            let mut options = Vec::with_capacity(list.len());
            for item in &list {
                let o = item.as_object().ok_or(code::BAD_SPEC)?;
                let id = spec::opt_str(o, "id")?.ok_or(code::BAD_SPEC)?;
                if !valid_id(&id, 64) || options.iter().any(|x: &DialogOption| x.id == id) {
                    return Err(code::BAD_SPEC);
                }
                options.push(DialogOption {
                    id,
                    display: spec::opt_component(o, "display")?,
                    initial: spec::bool_or(o, "initial", false)?,
                });
            }
            if options.iter().filter(|o| o.initial).count() > 1 {
                return Err(code::BAD_SPEC);
            }
            DialogInput::Option {
                key,
                label,
                options,
            }
        }
        "number_range" => {
            let start = spec::opt_f32(obj, "start")?.ok_or(code::BAD_SPEC)?;
            let end = spec::opt_f32(obj, "end")?.ok_or(code::BAD_SPEC)?;
            let step = spec::opt_f32(obj, "step")?;
            if start == end || (end - start).abs() > 1.0e9 {
                return Err(code::BAD_SPEC);
            }
            if let Some(s) = step
                && !(s > 0.0 && s.is_finite())
            {
                return Err(code::BAD_SPEC);
            }
            let initial = spec::opt_f32(obj, "initial")?;
            if let Some(i) = initial {
                let (lo, hi) = if start < end {
                    (start, end)
                } else {
                    (end, start)
                };
                if i < lo || i > hi {
                    return Err(code::BAD_SPEC);
                }
            }
            DialogInput::Number {
                key,
                label,
                start,
                end,
                step,
                initial,
                label_format: spec::opt_str(obj, "label_format")?,
            }
        }
        _ => return Err(code::BAD_SPEC),
    })
}

fn parse_dialog(obj: &Map<String, Value>) -> Result<DialogSpec, u32> {
    let explicit_type = spec::opt_str(obj, "dialog_type")?;
    let dialog_type = match explicit_type.as_deref() {
        Some("notice") => DialogType::Notice,
        Some("confirmation") => DialogType::Confirmation,
        Some("multi_action") => DialogType::MultiAction,
        Some(_) => return Err(code::BAD_SPEC),
        None => {
            if obj.contains_key("actions") {
                DialogType::MultiAction
            } else if obj.contains_key("yes") || obj.contains_key("no") {
                DialogType::Confirmation
            } else {
                DialogType::Notice
            }
        }
    };
    let title = spec::opt_component(obj, "title")?.unwrap_or_else(|| json!("Dialog"));
    let body = match obj.get("body") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(a)) => {
            if a.len() > MAX_DIALOG_BODY {
                return Err(code::LIMIT);
            }
            if a.iter().any(|v| !spec::valid_component(v)) {
                return Err(code::BAD_SPEC);
            }
            a.clone()
        }
        Some(v) if spec::valid_component(v) => vec![v.clone()],
        Some(_) => return Err(code::BAD_SPEC),
    };
    let inputs = match obj.get("inputs") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(a)) => {
            if a.len() > MAX_DIALOG_INPUTS {
                return Err(code::LIMIT);
            }
            let mut inputs: Vec<DialogInput> = Vec::with_capacity(a.len());
            for item in a {
                let input = parse_dialog_input(item)?;
                if inputs.iter().any(|i| i.key() == input.key()) {
                    return Err(code::BAD_SPEC);
                }
                inputs.push(input);
            }
            inputs
        }
        Some(_) => return Err(code::BAD_SPEC),
    };
    let default_button = |id: &str, label: &str| DialogButton {
        id: id.to_owned(),
        label: Some(json!(label)),
        tooltip: None,
        width: None,
    };
    let mut action = None;
    let mut yes = None;
    let mut no = None;
    let mut actions = Vec::new();
    match dialog_type {
        DialogType::Notice => {
            action = Some(match obj.get("action") {
                None | Some(Value::Null) => default_button("ok", "OK"),
                Some(v) => parse_button(v)?,
            });
        }
        DialogType::Confirmation => {
            yes = Some(match obj.get("yes") {
                None | Some(Value::Null) => default_button("yes", "Yes"),
                Some(v) => parse_button(v)?,
            });
            no = Some(match obj.get("no") {
                None | Some(Value::Null) => default_button("no", "No"),
                Some(v) => parse_button(v)?,
            });
            if yes.as_ref().map(|b| &b.id) == no.as_ref().map(|b| &b.id) {
                return Err(code::BAD_SPEC);
            }
        }
        DialogType::MultiAction => {
            let list = match obj.get("actions") {
                Some(Value::Array(a)) => a.clone(),
                _ => return Err(code::BAD_SPEC),
            };
            if list.is_empty() {
                return Err(code::BAD_SPEC);
            }
            if list.len() > MAX_DIALOG_BUTTONS {
                return Err(code::LIMIT);
            }
            for item in &list {
                let b = parse_button(item)?;
                if actions.iter().any(|x: &DialogButton| x.id == b.id) {
                    return Err(code::BAD_SPEC);
                }
                actions.push(b);
            }
        }
    }
    let after_action = match spec::str_or(obj, "after_action", "close")?.as_str() {
        "close" => AfterAction::Close,
        "none" => AfterAction::None,
        "wait_for_response" => AfterAction::WaitForResponse,
        _ => return Err(code::BAD_SPEC),
    };
    Ok(DialogSpec {
        dialog_type,
        title,
        body,
        inputs,
        action,
        yes,
        no,
        actions,
        can_close_with_escape: spec::bool_or(obj, "can_close_with_escape", true)?,
        pause: spec::bool_or(obj, "pause", false)?,
        after_action,
    })
}

fn button_json(b: &DialogButton) -> Value {
    json!({
        "id": b.id,
        "label": b.label,
        "tooltip": b.tooltip,
        "width": b.width,
    })
}

fn input_json(i: &DialogInput) -> Value {
    match i {
        DialogInput::Text {
            key,
            label,
            initial,
            max_length,
            width,
        } => json!({
            "type": "text", "key": key, "label": label, "initial": initial,
            "max_length": max_length, "width": width,
        }),
        DialogInput::Bool {
            key,
            label,
            initial,
            on_true,
            on_false,
        } => json!({
            "type": "boolean", "key": key, "label": label, "initial": initial,
            "on_true": on_true, "on_false": on_false,
        }),
        DialogInput::Option {
            key,
            label,
            options,
        } => json!({
            "type": "single_option", "key": key, "label": label,
            "options": options.iter().map(|o| json!({
                "id": o.id, "display": o.display, "initial": o.initial,
            })).collect::<Vec<_>>(),
        }),
        DialogInput::Number {
            key,
            label,
            start,
            end,
            step,
            initial,
            label_format,
        } => json!({
            "type": "number_range", "key": key, "label": label, "start": start, "end": end,
            "step": step, "initial": initial, "label_format": label_format,
        }),
    }
}

fn dialog_json(d: &DialogSpec) -> Value {
    json!({
        "dialog_type": d.dialog_type.name(),
        "title": d.title,
        "body": d.body,
        "inputs": d.inputs.iter().map(input_json).collect::<Vec<_>>(),
        "action": d.action.as_ref().map(button_json),
        "yes": d.yes.as_ref().map(button_json),
        "no": d.no.as_ref().map(button_json),
        "actions": d.actions.iter().map(button_json).collect::<Vec<_>>(),
        "can_close_with_escape": d.can_close_with_escape,
        "pause": d.pause,
        "after_action": d.after_action.name(),
    })
}

fn slots_json(slots: &[SlotSpec]) -> Value {
    Value::Array(
        slots
            .iter()
            .map(|s| {
                json!({
                    "slot": s.slot, "item": s.item, "count": s.count, "name": s.name,
                    "lore": s.lore, "glint": s.glint, "item_model": s.item_model,
                    "button": s.button,
                })
            })
            .collect(),
    )
}

/// Parses a menu/input/dialog spec.
pub fn parse_spec(bytes: &[u8]) -> Result<ParsedSpec, u32> {
    let obj = spec::object(bytes)?;
    let kind = match spec::str_or(&obj, "kind", "menu")?.as_str() {
        "menu" => MenuKind::Menu,
        "input" => MenuKind::Input,
        "dialog" => MenuKind::Dialog,
        _ => return Err(code::BAD_SPEC),
    };
    let id = spec::str_or(&obj, "id", "menu")?;
    if !spec::valid_text_key(&id) {
        return Err(code::BAD_SPEC);
    }
    let context = spec::str_or(&obj, "context", "")?;
    if context.len() > MAX_CONTEXT || context.chars().any(char::is_control) {
        return Err(code::BAD_SPEC);
    }
    let title = spec::opt_component(&obj, "title")?.unwrap_or_else(|| json!("Menu"));
    let (layout, container_slots) = match kind {
        MenuKind::Menu => parse_layout(&spec::str_or(&obj, "layout", "generic_9x3")?)?,
        MenuKind::Input => (INPUT_LAYOUT.to_owned(), INPUT_SLOTS),
        MenuKind::Dialog => (String::new(), 0),
    };
    let slots = match kind {
        MenuKind::Menu => parse_menu_slots(&obj, container_slots)?,
        MenuKind::Input => {
            let initial = spec::str_or(&obj, "initial", "")?;
            if initial.len() > MAX_INPUT_LENGTH || initial.chars().any(char::is_control) {
                return Err(code::BAD_SPEC);
            }
            vec![SlotSpec {
                slot: 0,
                item: "minecraft:paper".to_owned(),
                count: 1,
                name: Some(json!({"text": initial})),
                lore: Vec::new(),
                glint: false,
                item_model: None,
                button: None,
            }]
        }
        MenuKind::Dialog => Vec::new(),
    };
    let initial = if kind == MenuKind::Input {
        spec::str_or(&obj, "initial", "")?
    } else {
        String::new()
    };
    let dialog = if kind == MenuKind::Dialog {
        Some(parse_dialog(&obj)?)
    } else {
        None
    };
    let canonical = match kind {
        MenuKind::Menu => json!({
            "kind": "menu", "id": id, "context": context, "title": title,
            "layout": layout, "slots": slots_json(&slots),
        }),
        MenuKind::Input => json!({
            "kind": "input", "id": id, "context": context, "title": title, "initial": initial,
        }),
        MenuKind::Dialog => json!({
            "kind": "dialog", "id": id, "context": context,
            "dialog": dialog_json(dialog.as_ref().unwrap()),
        }),
    }
    .to_string();
    Ok(ParsedSpec {
        kind,
        id,
        context,
        title,
        layout,
        container_slots,
        slots,
        dialog,
        canonical,
    })
}

// ---------------------------------------------------------------------------------------------
// Dialog SNBT

fn label_field(label: &Option<Value>) -> String {
    match label {
        Some(l) => format!(",label:{}", snbt::value(l)),
        None => String::new(),
    }
}

fn input_snbt(i: &DialogInput) -> String {
    match i {
        DialogInput::Text {
            key,
            label,
            initial,
            max_length,
            width,
        } => {
            let mut out = format!(
                "{{type:\"minecraft:text\",key:{}{},initial:{}",
                snbt::value(&json!(key)),
                label_field(label),
                snbt::value(&json!(initial)),
            );
            if let Some(n) = max_length {
                out.push_str(&format!(",max_length:{n}"));
            }
            if let Some(w) = width {
                out.push_str(&format!(",width:{w}"));
            }
            out.push('}');
            out
        }
        DialogInput::Bool {
            key,
            label,
            initial,
            on_true,
            on_false,
        } => {
            let mut out = format!(
                "{{type:\"minecraft:boolean\",key:{}{},initial:{}",
                snbt::value(&json!(key)),
                label_field(label),
                if *initial { "true" } else { "false" },
            );
            if let Some(v) = on_true {
                out.push_str(&format!(",on_true:{}", snbt::value(v)));
            }
            if let Some(v) = on_false {
                out.push_str(&format!(",on_false:{}", snbt::value(v)));
            }
            out.push('}');
            out
        }
        DialogInput::Option {
            key,
            label,
            options,
        } => {
            let opts: Vec<String> = options
                .iter()
                .map(|o| {
                    let mut s = format!(
                        "{{id:{},display:{}",
                        snbt::value(&json!(o.id)),
                        snbt::value(o.display.as_ref().unwrap_or(&json!(o.id))),
                    );
                    if o.initial {
                        s.push_str(",initial:true");
                    }
                    s.push('}');
                    s
                })
                .collect();
            format!(
                "{{type:\"minecraft:single_option\",key:{}{},options:[{}]}}",
                snbt::value(&json!(key)),
                label_field(label),
                opts.join(","),
            )
        }
        DialogInput::Number {
            key,
            label,
            start,
            end,
            step,
            initial,
            label_format,
        } => {
            let mut out = format!(
                "{{type:\"minecraft:number_range\",key:{}{},start:{},end:{}",
                snbt::value(&json!(key)),
                label_field(label),
                snbt::float(*start),
                snbt::float(*end),
            );
            if let Some(s) = step {
                out.push_str(&format!(",step:{}", snbt::float(*s)));
            }
            if let Some(i) = initial {
                out.push_str(&format!(",initial:{}", snbt::float(*i)));
            }
            if let Some(f) = label_format {
                out.push_str(&format!(",label_format:{}", snbt::value(&json!(f))));
            }
            out.push('}');
            out
        }
    }
}

fn button_snbt(b: &DialogButton, session: u64) -> String {
    let mut out = format!(
        "{{label:{}",
        snbt::value(b.label.as_ref().unwrap_or(&json!(b.id))),
    );
    if let Some(t) = &b.tooltip {
        out.push_str(&format!(",tooltip:{}", snbt::value(t)));
    }
    if let Some(w) = b.width {
        out.push_str(&format!(",width:{w}"));
    }
    out.push_str(&format!(
        ",action:{{type:\"dynamic/custom\",id:{},additions:{{session:{},action:{}}}}}}}",
        snbt::value(&json!(DIALOG_ACTION_ID)),
        snbt::value(&json!(session.to_string())),
        snbt::value(&json!(b.id)),
    ));
    out
}

/// Builds the SNBT definition of a dialog for `show_dialog`.
pub fn dialog_snbt(d: &DialogSpec, session: u64) -> String {
    let mut out = format!(
        "{{type:{},title:{}",
        snbt::value(&json!(d.dialog_type.nbt_name())),
        snbt::value(&d.title),
    );
    if !d.body.is_empty() {
        let body: Vec<String> = d
            .body
            .iter()
            .map(|b| {
                format!(
                    "{{type:\"minecraft:plain_message\",contents:{}}}",
                    snbt::value(b)
                )
            })
            .collect();
        out.push_str(&format!(",body:[{}]", body.join(",")));
    }
    if !d.inputs.is_empty() {
        let inputs: Vec<String> = d.inputs.iter().map(input_snbt).collect();
        out.push_str(&format!(",inputs:[{}]", inputs.join(",")));
    }
    match d.dialog_type {
        DialogType::Notice => {
            if let Some(b) = &d.action {
                out.push_str(&format!(",action:{}", button_snbt(b, session)));
            }
        }
        DialogType::Confirmation => {
            if let Some(b) = &d.yes {
                out.push_str(&format!(",yes:{}", button_snbt(b, session)));
            }
            if let Some(b) = &d.no {
                out.push_str(&format!(",no:{}", button_snbt(b, session)));
            }
        }
        DialogType::MultiAction => {
            let buttons: Vec<String> = d.actions.iter().map(|b| button_snbt(b, session)).collect();
            out.push_str(&format!(",actions:[{}]", buttons.join(",")));
        }
    }
    out.push_str(&format!(
        ",can_close_with_escape:{},pause:{},after_action:{}}}",
        d.can_close_with_escape,
        d.pause,
        snbt::value(&json!(d.after_action.name())),
    ));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(v: Value) -> Result<ParsedSpec, u32> {
        parse_spec(v.to_string().as_bytes())
    }

    #[test]
    fn menu_spec_parses_and_canonicalizes() {
        let p = parse(json!({
            "id": "shop", "context": "page=0", "title": {"text":"Shop"},
            "layout": "generic_9x3",
            "slots": [
                {"slot": 13, "item": "minecraft:diamond", "name": {"text":"Buy"},
                 "lore": ["Costs 5 gold"], "button": "buy", "glint": true},
                {"slot": 0, "item": "minecraft:glass_pane"}
            ]
        }))
        .unwrap();
        assert_eq!(p.kind, MenuKind::Menu);
        assert_eq!(p.layout, "minecraft:generic_9x3");
        assert_eq!(p.container_slots, 27);
        assert_eq!(p.slots[0].slot, 0);
        assert_eq!(p.slots[1].button.as_deref(), Some("buy"));
        assert_eq!(p.button_at(13), Some("buy"));
        assert_eq!(p.button_at(0), None);
        assert_eq!(p.button_at(14), None);
        // Reordered fields and slots: same canonical form.
        let q = parse(json!({
            "slots": [
                {"item": "minecraft:glass_pane", "slot": 0},
                {"button": "buy", "glint": true, "lore": ["Costs 5 gold"],
                 "name": {"text":"Buy"}, "item": "minecraft:diamond", "slot": 13}
            ],
            "layout": "minecraft:generic_9x3", "title": {"text":"Shop"},
            "context": "page=0", "id": "shop"
        }))
        .unwrap();
        assert_eq!(p.canonical, q.canonical);
        let r = parse(json!({"id": "shop", "layout": "generic_9x3", "slots": []})).unwrap();
        assert_ne!(p.canonical, r.canonical);
        // A slot may carry an item_model component id; malformed ids are rejected.
        let m = parse(json!({
            "id": "shop", "layout": "generic_9x3",
            "slots": [{"slot": 0, "item": "minecraft:paper", "item_model": "myplug:slot_bg"}]
        }))
        .unwrap();
        assert_eq!(m.slots[0].item_model.as_deref(), Some("myplug:slot_bg"));
        for bad in ["", "Bad:model", "myplug:Slot"] {
            assert_eq!(
                parse(json!({
                    "id": "shop", "layout": "generic_9x3",
                    "slots": [{"slot": 0, "item": "minecraft:paper", "item_model": bad}]
                }))
                .unwrap_err(),
                code::BAD_SPEC
            );
        }
    }

    #[test]
    fn menu_spec_rejects_bad_input() {
        assert_eq!(parse(json!([])).unwrap_err(), code::BAD_JSON);
        assert_eq!(parse(json!({"kind": "nope"})).unwrap_err(), code::BAD_SPEC);
        assert_eq!(
            parse(json!({"layout": "anvil"})).unwrap_err(),
            code::BAD_SPEC
        );
        assert_eq!(
            parse(json!({"layout": "generic_9x7"})).unwrap_err(),
            code::BAD_SPEC
        );
        // Slot outside the layout, duplicate slots, bad items, bad counts, bad button.
        assert_eq!(
            parse(json!({"slots":[{"slot":27,"item":"minecraft:stone"}]})).unwrap_err(),
            code::BAD_SPEC
        );
        assert_eq!(
            parse(json!({"slots":[{"slot":1,"item":"minecraft:stone"},{"slot":1,"item":"minecraft:dirt"}]})).unwrap_err(),
            code::BAD_SPEC
        );
        assert_eq!(
            parse(json!({"slots":[{"slot":1,"item":"Stone Sword"}]})).unwrap_err(),
            code::BAD_SPEC
        );
        assert_eq!(
            parse(json!({"slots":[{"slot":1,"item":"minecraft:stone","count":65}]})).unwrap_err(),
            code::BAD_SPEC
        );
        assert_eq!(
            parse(json!({"slots":[{"slot":1,"item":"minecraft:stone","count":0}]})).unwrap_err(),
            code::BAD_SPEC
        );
        assert_eq!(
            parse(json!({"slots":[{"slot":1,"item":"minecraft:stone","button":""}]})).unwrap_err(),
            code::BAD_SPEC
        );
        assert_eq!(
            parse(json!({"layout":"generic_9x1","slots": (0..10).map(|i| json!({"slot": i, "item":"minecraft:stone"})).collect::<Vec<_>>() })).unwrap_err(),
            code::BAD_SPEC
        );
        let too_many: Vec<Value> = (0..55)
            .map(|i| json!({"slot": i % 54, "item":"minecraft:stone"}))
            .collect();
        assert_eq!(
            parse(json!({"layout":"generic_9x6","slots": too_many})).unwrap_err(),
            code::LIMIT
        );
        assert_eq!(
            parse(json!({"context": "x".repeat(MAX_CONTEXT + 1)})).unwrap_err(),
            code::BAD_SPEC
        );
        assert_eq!(
            parse_spec(&vec![b' '; spec::MAX_SPEC_BYTES + 1]).unwrap_err(),
            code::LIMIT
        );
    }

    #[test]
    fn input_spec_uses_anvil_and_paper() {
        let p =
            parse(json!({"kind": "input", "id": "rename", "title": "Rename", "initial": "Steve"}))
                .unwrap();
        assert_eq!(p.kind, MenuKind::Input);
        assert_eq!(p.layout, INPUT_LAYOUT);
        assert_eq!(p.container_slots, 3);
        assert_eq!(p.slots.len(), 1);
        assert_eq!(p.slots[0].item, "minecraft:paper");
        assert_eq!(p.slots[0].name, Some(json!({"text": "Steve"})));
        assert_eq!(
            parse(json!({"kind":"input","initial":"a\nb"})).unwrap_err(),
            code::BAD_SPEC
        );
        let empty = parse(json!({"kind": "input"})).unwrap();
        assert_eq!(empty.slots[0].name, Some(json!({"text": ""})));
    }

    #[test]
    fn dialog_spec_and_snbt() {
        let p = parse(json!({
            "kind": "dialog", "id": "notice", "context": "c",
            "dialog_type": "multi_action", "title": {"text":"Rename"},
            "body": [{"text":"Pick a name"}, {"text":"and a color"}],
            "inputs": [
                {"type": "text", "key": "name", "label": {"text":"Name"}, "initial": "Steve", "max_length": 16},
                {"type": "boolean", "key": "bold", "label": "Bold", "initial": true},
                {"type": "single_option", "key": "color", "label": "Color",
                 "options": [{"id":"red","display":"Red","initial":true},{"id":"blue","display":"Blue"}]},
                {"type": "number_range", "key": "size", "label": "Size", "start": 1, "end": 10, "step": 1, "initial": 4}
            ],
            "actions": [
                {"id":"apply","label":{"text":"Apply","color":"green"}},
                {"id":"cancel","label":"Cancel","tooltip":"Leave it as it was"}
            ],
            "can_close_with_escape": false
        }))
        .unwrap();
        let d = p.dialog.as_ref().unwrap();
        assert_eq!(d.dialog_type, DialogType::MultiAction);
        assert_eq!(d.inputs.len(), 4);
        assert_eq!(d.actions.len(), 2);
        assert!(!d.can_close_with_escape);
        assert_eq!(d.after_action, AfterAction::Close);
        let snbt = dialog_snbt(d, 42);
        assert!(snbt.contains("type:\"minecraft:multi_action\""), "{snbt}");
        assert!(snbt.contains("title:{text:\"Rename\"}"), "{snbt}");
        assert!(
            snbt.contains("type:\"minecraft:plain_message\",contents:{text:\"Pick a name\"}"),
            "{snbt}"
        );
        assert!(snbt.contains("type:\"minecraft:text\",key:\"name\",label:{text:\"Name\"},initial:\"Steve\",max_length:16"), "{snbt}");
        assert!(
            snbt.contains("type:\"minecraft:boolean\",key:\"bold\",label:\"Bold\",initial:true"),
            "{snbt}"
        );
        assert!(snbt.contains("type:\"minecraft:single_option\",key:\"color\",label:\"Color\",options:[{id:\"red\",display:\"Red\",initial:true}"), "{snbt}");
        assert!(
            snbt.contains("start:1.0f,end:10.0f,step:1.0f,initial:4.0f"),
            "{snbt}"
        );
        assert!(snbt.contains("action:{type:\"dynamic/custom\",id:\"soulshale-ui:dialog\",additions:{session:\"42\",action:\"apply\"}}"), "{snbt}");
        assert!(
            snbt.contains("can_close_with_escape:false,pause:false,after_action:\"close\""),
            "{snbt}"
        );
        // The generated SNBT is one compound (our parser reads it back).
        let parsed = crate::snbt::parse_compound(&snbt).unwrap();
        assert_eq!(parsed["type"], json!("minecraft:multi_action"));
        assert_eq!(parsed["actions"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn dialog_spec_variants_and_errors() {
        // Notice defaults to one OK button.
        let p = parse(json!({"kind":"dialog"})).unwrap();
        let d = p.dialog.as_ref().unwrap();
        assert_eq!(d.dialog_type, DialogType::Notice);
        assert_eq!(d.action.as_ref().unwrap().id, "ok");
        // Confirmation has yes/no.
        let p = parse(json!({"kind":"dialog","dialog_type":"confirmation","yes":{"id":"ok","label":"Sure"},"no":{"id":"nope","label":"No"}})).unwrap();
        let d = p.dialog.as_ref().unwrap();
        assert_eq!(d.yes.as_ref().unwrap().id, "ok");
        assert_eq!(d.no.as_ref().unwrap().id, "nope");
        let snbt = dialog_snbt(d, 1);
        assert!(snbt.contains("type:\"minecraft:confirmation\""));
        assert!(snbt.contains("yes:{label:\"Sure\",action:{type:\"dynamic/custom\""));
        assert!(snbt.contains("no:{label:\"No\",action:{type:\"dynamic/custom\""));
        // Errors.
        assert_eq!(
            parse(json!({"kind":"dialog","dialog_type":"x"})).unwrap_err(),
            code::BAD_SPEC
        );
        assert_eq!(
            parse(json!({"kind":"dialog","dialog_type":"multi_action"})).unwrap_err(),
            code::BAD_SPEC
        );
        assert_eq!(
            parse(json!({"kind":"dialog","actions":[]})).unwrap_err(),
            code::BAD_SPEC
        );
        assert_eq!(
            parse(json!({"kind":"dialog","actions":[{"id":"a"},{"id":"a"}]})).unwrap_err(),
            code::BAD_SPEC
        );
        assert_eq!(
            parse(json!({"kind":"dialog","dialog_type":"confirmation","yes":{"id":"a"},"no":{"id":"a"}})).unwrap_err(),
            code::BAD_SPEC
        );
        assert_eq!(
            parse(json!({"kind":"dialog","inputs":[{"type":"text","key":"session"}]})).unwrap_err(),
            code::BAD_SPEC
        );
        assert_eq!(
            parse(json!({"kind":"dialog","inputs":[{"type":"text","key":"Bad"}]})).unwrap_err(),
            code::BAD_SPEC
        );
        assert_eq!(
            parse(json!({"kind":"dialog","inputs":[{"type":"text","key":"a"},{"type":"boolean","key":"a"}]})).unwrap_err(),
            code::BAD_SPEC
        );
        assert_eq!(
            parse(
                json!({"kind":"dialog","inputs":[{"type":"single_option","key":"o","options":[]}]})
            )
            .unwrap_err(),
            code::BAD_SPEC
        );
        assert_eq!(
            parse(json!({"kind":"dialog","inputs":[{"type":"single_option","key":"o","options":[{"id":"a","initial":true},{"id":"b","initial":true}]}]})).unwrap_err(),
            code::BAD_SPEC
        );
        assert_eq!(
            parse(json!({"kind":"dialog","inputs":[{"type":"number_range","key":"n","start":1,"end":2,"initial":5}]})).unwrap_err(),
            code::BAD_SPEC
        );
        assert_eq!(
            parse(json!({"kind":"dialog","inputs":[{"type":"number_range","key":"n","start":1,"end":2,"step":0}]})).unwrap_err(),
            code::BAD_SPEC
        );
        assert_eq!(
            parse(json!({"kind":"dialog","after_action":"later"})).unwrap_err(),
            code::BAD_SPEC
        );
        let too_many_inputs: Vec<Value> = (0..17)
            .map(|i| json!({"type":"text","key":format!("k{i}")}))
            .collect();
        assert_eq!(
            parse(json!({"kind":"dialog","inputs": too_many_inputs})).unwrap_err(),
            code::LIMIT
        );
    }
}
