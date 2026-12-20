//! `soulshale-ui-menu`: chest menus with buttons, anvil text prompts and native dialogs.
//!
//! Every open session has a [`Session`] id and a consumer-defined `context` string; the
//! `soulshale-ui:menu_click`, `menu_close`, `menu_submit` and `dialog_action` events carry both
//! (see [`crate::events`]).

use serde_json::{Map, Value, json};

use crate::abi::{self, UiMenu};
use crate::text::UiText;
use crate::{Error, Result, Session, Uuid, settle, settle_unit};

// ---------------------------------------------------------------------------------------------
// Chest menus

/// One item of a chest menu. With a `button` id, clicking it is reported as that button.
#[derive(Clone, Debug)]
pub struct MenuSlot {
    pub slot: u32,
    pub item: String,
    pub count: u32,
    pub name: Option<UiText>,
    pub lore: Vec<UiText>,
    pub glint: bool,
    /// `minecraft:item_model` component: `<namespace>:<name>` of an item model in the pack.
    pub item_model: Option<String>,
    pub button: Option<String>,
}

impl MenuSlot {
    pub fn new(slot: u32, item: impl Into<String>) -> MenuSlot {
        MenuSlot {
            slot,
            item: item.into(),
            count: 1,
            name: None,
            lore: Vec::new(),
            glint: false,
            item_model: None,
            button: None,
        }
    }

    pub fn count(mut self, count: u32) -> Self {
        self.count = count;
        self
    }

    pub fn name(mut self, name: impl Into<UiText>) -> Self {
        self.name = Some(name.into());
        self
    }

    pub fn lore(mut self, lore: impl IntoIterator<Item = impl Into<UiText>>) -> Self {
        self.lore.extend(lore.into_iter().map(Into::into));
        self
    }

    pub fn glint(mut self, glint: bool) -> Self {
        self.glint = glint;
        self
    }

    /// Sets the `minecraft:item_model` component (an item model defined by the pack).
    pub fn item_model(mut self, model: impl Into<String>) -> Self {
        self.item_model = Some(model.into());
        self
    }

    pub fn button(mut self, id: impl Into<String>) -> Self {
        self.button = Some(id.into());
        self
    }

    pub fn to_json(&self) -> Value {
        json!({
            "slot": self.slot,
            "item": self.item,
            "count": self.count,
            "name": self.name.as_ref().map(|t| t.value().clone()),
            "lore": self.lore.iter().map(|l| l.value().clone()).collect::<Vec<_>>(),
            "glint": self.glint,
            "item_model": self.item_model,
            "button": self.button,
        })
    }
}

/// A chest menu: a layout (`generic_9x1`..`generic_9x6`), a title and slots.
#[derive(Clone, Debug)]
pub struct MenuSpec {
    pub id: String,
    pub context: String,
    pub title: Option<UiText>,
    pub layout: String,
    pub slots: Vec<MenuSlot>,
}

impl MenuSpec {
    pub fn new(id: impl Into<String>) -> MenuSpec {
        MenuSpec {
            id: id.into(),
            context: String::new(),
            title: None,
            layout: "minecraft:generic_9x3".to_owned(),
            slots: Vec::new(),
        }
    }

    pub fn title(mut self, title: impl Into<UiText>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Your correlation value, echoed in the click and close events.
    pub fn context(mut self, context: impl Into<String>) -> Self {
        self.context = context.into();
        self
    }

    /// `generic_9x1`..`generic_9x6` (with or without `minecraft:`).
    pub fn layout(mut self, layout: impl Into<String>) -> Self {
        self.layout = layout.into();
        self
    }

    pub fn slot(mut self, slot: MenuSlot) -> Self {
        self.slots.push(slot);
        self
    }

    pub fn slots(mut self, slots: impl IntoIterator<Item = MenuSlot>) -> Self {
        self.slots.extend(slots);
        self
    }

    pub fn spec(&self) -> Value {
        let mut obj = Map::new();
        obj.insert("kind".into(), json!("menu"));
        obj.insert("id".into(), json!(self.id));
        obj.insert("context".into(), json!(self.context));
        if let Some(t) = &self.title {
            obj.insert("title".into(), t.value().clone());
        }
        obj.insert("layout".into(), json!(self.layout));
        obj.insert(
            "slots".into(),
            Value::Array(self.slots.iter().map(MenuSlot::to_json).collect()),
        );
        Value::Object(obj)
    }

    pub fn to_json(&self) -> String {
        self.spec().to_string()
    }
}

/// A text input prompt: an anvil with a paper; the player renames it and clicks the result.
/// The typed text arrives as `soulshale-ui:menu_submit`.
#[derive(Clone, Debug)]
pub struct InputSpec {
    pub id: String,
    pub context: String,
    pub title: Option<UiText>,
    pub initial: String,
}

impl InputSpec {
    pub fn new(id: impl Into<String>) -> InputSpec {
        InputSpec {
            id: id.into(),
            context: String::new(),
            title: None,
            initial: String::new(),
        }
    }

    pub fn title(mut self, title: impl Into<UiText>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn context(mut self, context: impl Into<String>) -> Self {
        self.context = context.into();
        self
    }

    pub fn initial(mut self, initial: impl Into<String>) -> Self {
        self.initial = initial.into();
        self
    }

    pub fn to_json(&self) -> String {
        let mut obj = Map::new();
        obj.insert("kind".into(), json!("input"));
        obj.insert("id".into(), json!(self.id));
        obj.insert("context".into(), json!(self.context));
        if let Some(t) = &self.title {
            obj.insert("title".into(), t.value().clone());
        }
        obj.insert("initial".into(), json!(self.initial));
        Value::Object(obj).to_string()
    }
}

// ---------------------------------------------------------------------------------------------
// Dialogs

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialogType {
    Notice,
    Confirmation,
    MultiAction,
}

impl DialogType {
    fn name(self) -> &'static str {
        match self {
            DialogType::Notice => "notice",
            DialogType::Confirmation => "confirmation",
            DialogType::MultiAction => "multi_action",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AfterAction {
    Close,
    None,
    WaitForResponse,
}

/// A button of a dialog. Clicking it sends `soulshale-ui:dialog_action` with `id` as `action`
/// and the input values as `inputs`.
#[derive(Clone, Debug)]
pub struct DialogButton {
    pub id: String,
    pub label: Option<UiText>,
    pub tooltip: Option<UiText>,
    pub width: Option<u32>,
}

impl DialogButton {
    pub fn new(id: impl Into<String>, label: impl Into<UiText>) -> DialogButton {
        DialogButton {
            id: id.into(),
            label: Some(label.into()),
            tooltip: None,
            width: None,
        }
    }

    pub fn tooltip(mut self, tooltip: impl Into<UiText>) -> Self {
        self.tooltip = Some(tooltip.into());
        self
    }

    pub fn width(mut self, width: u32) -> Self {
        self.width = Some(width);
        self
    }

    fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "label": self.label.as_ref().map(|l| l.value().clone()),
            "tooltip": self.tooltip.as_ref().map(|t| t.value().clone()),
            "width": self.width,
        })
    }
}

/// A native Minecraft dialog: title, body, inputs and buttons.
#[derive(Clone, Debug)]
pub struct DialogSpec {
    pub id: String,
    pub context: String,
    pub dialog_type: DialogType,
    pub title: Option<UiText>,
    pub body: Vec<UiText>,
    inputs: Vec<Value>,
    pub action: Option<DialogButton>,
    pub yes: Option<DialogButton>,
    pub no: Option<DialogButton>,
    pub actions: Vec<DialogButton>,
    pub can_close_with_escape: bool,
    pub pause: bool,
    pub after_action: AfterAction,
}

impl DialogSpec {
    /// A dialog with a list of actions (`multi_action`).
    pub fn new(id: impl Into<String>) -> DialogSpec {
        DialogSpec {
            id: id.into(),
            context: String::new(),
            dialog_type: DialogType::MultiAction,
            title: None,
            body: Vec::new(),
            inputs: Vec::new(),
            action: None,
            yes: None,
            no: None,
            actions: Vec::new(),
            can_close_with_escape: true,
            pause: false,
            after_action: AfterAction::Close,
        }
    }

    pub fn dialog_type(mut self, dialog_type: DialogType) -> Self {
        self.dialog_type = dialog_type;
        self
    }

    pub fn title(mut self, title: impl Into<UiText>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn context(mut self, context: impl Into<String>) -> Self {
        self.context = context.into();
        self
    }

    /// Adds a paragraph to the body.
    pub fn line(mut self, line: impl Into<UiText>) -> Self {
        self.body.push(line.into());
        self
    }

    /// Appends a text input; `initial` is the starting value.
    pub fn text_input(
        mut self,
        key: &str,
        label: impl Into<UiText>,
        initial: &str,
        max_length: Option<u32>,
    ) -> Self {
        let label = label.into();
        let mut obj = Map::new();
        obj.insert("type".into(), json!("text"));
        obj.insert("key".into(), json!(key));
        obj.insert("label".into(), label.value().clone());
        obj.insert("initial".into(), json!(initial));
        if let Some(n) = max_length {
            obj.insert("max_length".into(), json!(n));
        }
        self.inputs.push(Value::Object(obj));
        self
    }

    pub fn bool_input(mut self, key: &str, label: impl Into<UiText>, initial: bool) -> Self {
        let label = label.into();
        self.inputs.push(json!({
            "type": "boolean", "key": key, "label": label.value(), "initial": initial,
        }));
        self
    }

    /// A dropdown; `options` are `(id, label)`; `initial` is the id of the selected option.
    pub fn option_input(
        mut self,
        key: &str,
        label: impl Into<UiText>,
        options: &[(&str, &str)],
        initial: Option<&str>,
    ) -> Self {
        let label = label.into();
        let options: Vec<Value> = options
            .iter()
            .map(|(id, display)| {
                let mut obj = Map::new();
                obj.insert("id".into(), json!(id));
                obj.insert("display".into(), json!(display));
                if initial == Some(*id) {
                    obj.insert("initial".into(), json!(true));
                }
                Value::Object(obj)
            })
            .collect();
        self.inputs.push(json!({
            "type": "single_option", "key": key, "label": label.value(), "options": options,
        }));
        self
    }

    pub fn number_input(
        mut self,
        key: &str,
        label: impl Into<UiText>,
        start: f32,
        end: f32,
        step: Option<f32>,
        initial: Option<f32>,
    ) -> Self {
        let label = label.into();
        let mut obj = Map::new();
        obj.insert("type".into(), json!("number_range"));
        obj.insert("key".into(), json!(key));
        obj.insert("label".into(), label.value().clone());
        obj.insert("start".into(), json!(start));
        obj.insert("end".into(), json!(end));
        if let Some(s) = step {
            obj.insert("step".into(), json!(s));
        }
        if let Some(i) = initial {
            obj.insert("initial".into(), json!(i));
        }
        self.inputs.push(Value::Object(obj));
        self
    }

    /// The single button of a `notice` dialog.
    pub fn action(mut self, button: DialogButton) -> Self {
        self.action = Some(button);
        self
    }

    /// The buttons of a `confirmation` dialog.
    pub fn yes_no(mut self, yes: DialogButton, no: DialogButton) -> Self {
        self.yes = Some(yes);
        self.no = Some(no);
        self
    }

    pub fn actions(mut self, buttons: impl IntoIterator<Item = DialogButton>) -> Self {
        self.actions.extend(buttons);
        self
    }

    pub fn can_close_with_escape(mut self, allow: bool) -> Self {
        self.can_close_with_escape = allow;
        self
    }

    pub fn pause(mut self, pause: bool) -> Self {
        self.pause = pause;
        self
    }

    pub fn after_action(mut self, after: AfterAction) -> Self {
        self.after_action = after;
        self
    }

    pub fn to_json(&self) -> String {
        let mut obj = Map::new();
        obj.insert("kind".into(), json!("dialog"));
        obj.insert("id".into(), json!(self.id));
        obj.insert("context".into(), json!(self.context));
        obj.insert("dialog_type".into(), json!(self.dialog_type.name()));
        if let Some(t) = &self.title {
            obj.insert("title".into(), t.value().clone());
        }
        obj.insert(
            "body".into(),
            Value::Array(self.body.iter().map(|b| b.value().clone()).collect()),
        );
        obj.insert("inputs".into(), Value::Array(self.inputs.clone()));
        if let Some(b) = &self.action {
            obj.insert("action".into(), b.to_json());
        }
        if let Some(b) = &self.yes {
            obj.insert("yes".into(), b.to_json());
        }
        if let Some(b) = &self.no {
            obj.insert("no".into(), b.to_json());
        }
        obj.insert(
            "actions".into(),
            Value::Array(self.actions.iter().map(DialogButton::to_json).collect()),
        );
        obj.insert(
            "can_close_with_escape".into(),
            json!(self.can_close_with_escape),
        );
        obj.insert("pause".into(), json!(self.pause));
        obj.insert(
            "after_action".into(),
            json!(match self.after_action {
                AfterAction::Close => "close",
                AfterAction::None => "none",
                AfterAction::WaitForResponse => "wait_for_response",
            }),
        );
        Value::Object(obj).to_string()
    }
}

// ---------------------------------------------------------------------------------------------
// Service

#[derive(Clone, Copy)]
pub struct MenuService {
    table: &'static UiMenu,
}

impl MenuService {
    pub(crate) fn new(table: &'static UiMenu) -> MenuService {
        MenuService { table }
    }

    fn open_json(&self, player: Uuid, owner: &str, spec: &str) -> Result<Session> {
        let mut session = 0u64;
        // SAFETY: the strings and the out pointer are valid for the call; table version 1.
        let code = unsafe {
            (self.table.open)(
                player.hi,
                player.lo,
                owner.as_ptr(),
                owner.len(),
                spec.as_ptr(),
                spec.len(),
                &mut session,
            )
        };
        if code == abi::code::OK {
            Ok(Session(session))
        } else {
            Err(Error(code))
        }
    }

    /// Opens a chest menu (replacing any session of the player).
    pub fn open(&self, player: Uuid, owner: &str, menu: &MenuSpec) -> Result<Session> {
        self.open_json(player, owner, &menu.to_json())
    }

    /// Opens an anvil text prompt; the text arrives as `soulshale-ui:menu_submit`.
    pub fn open_input(&self, player: Uuid, owner: &str, input: &InputSpec) -> Result<Session> {
        self.open_json(player, owner, &input.to_json())
    }

    /// Opens a native dialog; buttons arrive as `soulshale-ui:dialog_action`.
    pub fn open_dialog(&self, player: Uuid, owner: &str, dialog: &DialogSpec) -> Result<Session> {
        self.open_json(player, owner, &dialog.to_json())
    }

    /// Opens a session from a raw JSON spec.
    pub fn open_raw(&self, player: Uuid, owner: &str, spec: &str) -> Result<Session> {
        self.open_json(player, owner, spec)
    }

    fn update_json(&self, player: Uuid, owner: &str, session: Session, spec: &str) -> Result<bool> {
        // SAFETY: the strings are valid for the call; table version 1.
        let code = unsafe {
            (self.table.update)(
                player.hi,
                player.lo,
                owner.as_ptr(),
                owner.len(),
                session.0,
                spec.as_ptr(),
                spec.len(),
            )
        };
        settle(code)
    }

    /// Replaces the slots and title of an open menu in place (same session, no reopen).
    pub fn update(
        &self,
        player: Uuid,
        owner: &str,
        session: Session,
        menu: &MenuSpec,
    ) -> Result<bool> {
        self.update_json(player, owner, session, &menu.to_json())
    }

    /// Shows a new dialog definition in the same session.
    pub fn update_dialog(
        &self,
        player: Uuid,
        owner: &str,
        session: Session,
        dialog: &DialogSpec,
    ) -> Result<bool> {
        self.update_json(player, owner, session, &dialog.to_json())
    }

    /// Closes an open session (the close event carries reason `plugin`).
    pub fn close(&self, player: Uuid, owner: &str, session: Session) -> Result<()> {
        // SAFETY: the string is valid for the call; table version 1.
        let code = unsafe {
            (self.table.close)(player.hi, player.lo, owner.as_ptr(), owner.len(), session.0)
        };
        settle_unit(code)
    }

    /// Closes whichever session of `owner` the player has (`Ok(false)`: none, or another owner's).
    pub fn close_owner(&self, player: Uuid, owner: &str) -> Result<bool> {
        // SAFETY: as above.
        let code =
            unsafe { (self.table.close_owner)(player.hi, player.lo, owner.as_ptr(), owner.len()) };
        match settle(code) {
            Ok(changed) => Ok(changed),
            Err(Error(c)) if c == abi::code::NOT_OWNER => Ok(false),
            Err(e) => Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn v(json: &str) -> Value {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn menu_spec_json() {
        let spec = MenuSpec::new("shop")
            .title(UiText::color("Shop", "gold"))
            .context("page=0")
            .layout("generic_9x3")
            .slot(
                MenuSlot::new(13, "minecraft:diamond")
                    .name(UiText::plain("Diamond"))
                    .lore([UiText::plain("Costs 5 gold")])
                    .glint(true)
                    .item_model("myplug:slot_bg")
                    .button("buy"),
            );
        let j = v(&spec.to_json());
        assert_eq!(j["kind"], "menu");
        assert_eq!(j["id"], "shop");
        assert_eq!(j["context"], "page=0");
        assert_eq!(j["layout"], "generic_9x3");
        assert_eq!(j["title"]["color"], "gold");
        assert_eq!(j["slots"][0]["slot"], 13);
        assert_eq!(j["slots"][0]["item"], "minecraft:diamond");
        assert_eq!(j["slots"][0]["glint"], true);
        assert_eq!(j["slots"][0]["item_model"], "myplug:slot_bg");
        assert_eq!(j["slots"][0]["button"], "buy");
        assert_eq!(j["slots"][0]["lore"][0], "Costs 5 gold");
        let input = InputSpec::new("rename").title("Rename").initial("Steve");
        let j = v(&input.to_json());
        assert_eq!(j["kind"], "input");
        assert_eq!(j["initial"], "Steve");
    }

    #[test]
    fn dialog_spec_json() {
        let d = DialogSpec::new("dlg")
            .title("Hello")
            .context("c")
            .line("Body")
            .text_input("name", "Name", "Steve", Some(16))
            .bool_input("bold", "Bold", true)
            .option_input(
                "color",
                "Color",
                &[("red", "Red"), ("blue", "Blue")],
                Some("blue"),
            )
            .number_input("size", "Size", 1.0, 10.0, Some(1.0), Some(4.0))
            .actions([
                DialogButton::new("apply", "Apply").tooltip("Save it"),
                DialogButton::new("cancel", "Cancel"),
            ])
            .can_close_with_escape(false)
            .after_action(AfterAction::WaitForResponse);
        let j = v(&d.to_json());
        assert_eq!(j["kind"], "dialog");
        assert_eq!(j["dialog_type"], "multi_action");
        assert_eq!(j["body"], json!(["Body"]));
        assert_eq!(j["inputs"][0]["type"], "text");
        assert_eq!(j["inputs"][0]["max_length"], 16);
        assert_eq!(j["inputs"][1]["type"], "boolean");
        assert_eq!(j["inputs"][1]["initial"], true);
        assert_eq!(j["inputs"][2]["options"][1]["initial"], true);
        assert_eq!(j["inputs"][3]["start"], 1.0);
        assert_eq!(j["actions"][0]["id"], "apply");
        assert_eq!(j["actions"][0]["tooltip"], "Save it");
        assert_eq!(j["can_close_with_escape"], false);
        assert_eq!(j["after_action"], "wait_for_response");

        let n = DialogSpec::new("n")
            .dialog_type(DialogType::Notice)
            .action(DialogButton::new("ok", "OK"));
        let j = v(&n.to_json());
        assert_eq!(j["action"]["id"], "ok");
        let c = DialogSpec::new("c")
            .dialog_type(DialogType::Confirmation)
            .yes_no(
                DialogButton::new("yes", "Yes"),
                DialogButton::new("no", "No"),
            );
        let j = v(&c.to_json());
        assert_eq!(j["yes"]["id"], "yes");
        assert_eq!(j["no"]["id"], "no");
    }
}
