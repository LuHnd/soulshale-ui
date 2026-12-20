//! `soulshale-ui-menu`: interactive menus, text prompts and native dialogs. Opens inventory
//! menus or dialogs for a player, keeps one session per player, blocks clicks and drags in the
//! core's menus (read-only buttons), and reports clicks, submissions, dialog actions and closes
//! as `soulshale-ui:menu_*` / `soulshale-ui:dialog_action` events identified by the session
//! number.

pub mod spec;

use std::collections::HashMap;

use serde_json::{Map, Value};

use soulshale_plugin::abi;
use soulshale_plugin::prelude::*;
use soulshale_plugin::raw;
use soulshale_plugin::scheduler;

use crate::PlayerId;
use crate::abi::code;
use crate::events::OutEvent;
use crate::lock;
use crate::snbt;
use crate::spec::text_from_value;
use crate::validate::check_owner;

use spec::{MenuKind, ParsedSpec, SlotSpec};

/// A session currently open or being opened for a player.
#[derive(Clone, Debug)]
pub struct MenuSession {
    pub id: u64,
    pub owner: String,
    pub kind: MenuKind,
    pub menu: String,
    pub context: String,
    /// The parsed spec; cheap enough to keep and compare (`canonical`).
    pub spec: ParsedSpec,
    /// The container id returned by `open_menu` (`None` while the open task is pending).
    pub container_id: Option<u32>,
    /// The slots last sent to the client (for in-place `update`).
    pub applied_slots: Vec<SlotSpec>,
    /// The title last sent to the client.
    pub applied_title: Value,
}

impl MenuSession {
    fn button_at(&self, slot: i32) -> Option<String> {
        if slot < 0 || slot as u32 >= self.spec.container_slots {
            return None;
        }
        self.spec.button_at(slot as u32).map(str::to_owned)
    }
}

#[derive(Default)]
pub struct MenuState {
    pub by_player: HashMap<PlayerId, MenuSession>,
    pub next_id: u64,
}

fn click_name(click: u32) -> String {
    match click {
        abi::events::click::PICKUP => "pickup".to_owned(),
        abi::events::click::QUICK_MOVE => "quick_move".to_owned(),
        abi::events::click::SWAP => "swap".to_owned(),
        abi::events::click::CLONE => "clone".to_owned(),
        abi::events::click::THROW => "throw".to_owned(),
        abi::events::click::QUICK_CRAFT => "quick_craft".to_owned(),
        abi::events::click::PICKUP_ALL => "pickup_all".to_owned(),
        other => other.to_string(),
    }
}

fn dialog_u64(v: &Value) -> Option<u64> {
    match v {
        Value::String(s) => s.parse().ok(),
        Value::Number(n) => n.as_u64(),
        Value::Bool(_) | Value::Array(_) | Value::Object(_) | Value::Null => None,
    }
}

fn run_on_player(player: Uuid, f: impl FnOnce(&Ctx<'_>) -> Result<()> + Send + 'static) {
    if let Err(e) = scheduler::run_on(Owner::of_entity(player), 0, f) {
        soulshale_plugin::warn!("ui-menu: cannot schedule a player task: {e}");
    }
}

fn item_of_slot(slot: &SlotSpec) -> Result<ItemStack> {
    let mut stack = ItemStack::of(&slot.item, slot.count)?;
    if let Some(name) = &slot.name {
        stack = stack.with_name(&text_from_value(name))?;
    }
    if !slot.lore.is_empty() {
        let lore = serde_json::to_string(&slot.lore).unwrap_or_else(|_| "[]".to_owned());
        stack.set_component("minecraft:lore", &lore)?;
    }
    if slot.glint {
        let _ = stack.set_component("minecraft:enchantment_glint_override", "true");
    }
    if let Some(model) = &slot.item_model {
        let snbt = serde_json::to_string(model).unwrap_or_default();
        stack.set_component("minecraft:item_model", &snbt)?;
    }
    Ok(stack)
}

fn build_menu(spec: &ParsedSpec) -> Menu {
    let mut menu = Menu::new(&spec.layout, text_from_value(&spec.title));
    for slot in &spec.slots {
        match item_of_slot(slot) {
            Ok(stack) => menu = menu.set(slot.slot, stack),
            Err(e) => soulshale_plugin::warn!(
                "ui-menu: cannot build item {} of slot {}: {e}",
                slot.item,
                slot.slot
            ),
        }
    }
    menu
}

impl super::Shared {
    fn push_close(&self, player: PlayerId, session: &MenuSession, reason: &str) {
        self.push_event(OutEvent::MenuClose {
            player,
            session: session.id,
            owner: session.owner.clone(),
            menu: session.menu.clone(),
            context: session.context.clone(),
            kind: session.kind.name().to_owned(),
            reason: reason.to_owned(),
        });
    }

    fn schedule_open(&self, player: PlayerId, session_id: u64) {
        let uuid = player.uuid();
        run_on_player(uuid, move |ctx| {
            if let Some(shared) = crate::shared_arc() {
                shared.menu_task_open(uuid, session_id, ctx);
            }
            Ok(())
        });
    }

    fn schedule_apply(&self, player: PlayerId, session_id: u64) {
        let uuid = player.uuid();
        run_on_player(uuid, move |ctx| {
            if let Some(shared) = crate::shared_arc() {
                shared.menu_task_apply(uuid, session_id, ctx);
            }
            Ok(())
        });
    }

    fn schedule_close(&self, player: PlayerId, close_menu: bool, clear_dialog: bool) {
        if !close_menu && !clear_dialog {
            return;
        }
        let uuid = player.uuid();
        run_on_player(uuid, move |ctx| {
            if close_menu {
                let _ = raw::inventories::close_menu(ctx, uuid);
            }
            if clear_dialog {
                let _ = raw::players::clear_dialog(ctx, uuid);
            }
            Ok(())
        });
    }

    // -----------------------------------------------------------------------------------------
    // Service `soulshale-ui-menu`

    pub(crate) fn menu_open(
        &self,
        player: PlayerId,
        owner: &str,
        bytes: &[u8],
        out_session: *mut u64,
    ) -> u32 {
        if out_session.is_null() {
            return code::INVALID;
        }
        if let Err(c) = check_owner(owner) {
            return c;
        }
        let spec = match spec::parse_spec(bytes) {
            Ok(s) => s,
            Err(c) => return c,
        };
        let id = {
            let mut st = lock(&self.menu);
            st.next_id = st.next_id.wrapping_add(1).max(1);
            let id = st.next_id;
            if let Some(old) = st.by_player.remove(&player) {
                self.push_close(player, &old, "replaced");
            }
            let session = MenuSession {
                id,
                owner: owner.to_owned(),
                kind: spec.kind,
                menu: spec.id.clone(),
                context: spec.context.clone(),
                spec,
                container_id: None,
                applied_slots: Vec::new(),
                applied_title: Value::Null,
            };
            st.by_player.insert(player, session);
            id
        };
        // SAFETY: `out_session` is non-null (checked above) and writable per the ABI contract.
        unsafe {
            *out_session = id;
        }
        self.schedule_open(player, id);
        code::OK
    }

    pub(crate) fn menu_update(
        &self,
        player: PlayerId,
        owner: &str,
        session_id: u64,
        bytes: &[u8],
    ) -> u32 {
        if let Err(c) = check_owner(owner) {
            return c;
        }
        let spec = match spec::parse_spec(bytes) {
            Ok(s) => s,
            Err(c) => return c,
        };
        {
            let mut st = lock(&self.menu);
            let Some(session) = st.by_player.get_mut(&player) else {
                return code::NOT_FOUND;
            };
            if session.owner != owner {
                return code::NOT_OWNER;
            }
            if session.id != session_id {
                return code::NOT_FOUND;
            }
            if session.kind != spec.kind {
                return code::BAD_SPEC;
            }
            match session.kind {
                MenuKind::Input => return code::BAD_SPEC,
                MenuKind::Menu if session.spec.layout != spec.layout => return code::BAD_SPEC,
                MenuKind::Menu | MenuKind::Dialog => {}
            }
            if session.spec.canonical == spec.canonical {
                return code::UNCHANGED;
            }
            session.menu = spec.id.clone();
            session.context = spec.context.clone();
            session.spec = spec;
        }
        self.schedule_apply(player, session_id);
        code::OK
    }

    pub(crate) fn menu_close(&self, player: PlayerId, owner: &str, session_id: u64) -> u32 {
        if let Err(c) = check_owner(owner) {
            return c;
        }
        let removed = {
            let mut st = lock(&self.menu);
            let Some(session) = st.by_player.get(&player) else {
                return code::NOT_FOUND;
            };
            if session.owner != owner {
                return code::NOT_OWNER;
            }
            if session.id != session_id {
                return code::NOT_FOUND;
            }
            st.by_player.remove(&player)
        };
        if let Some(session) = removed {
            let dialog = session.kind == MenuKind::Dialog;
            self.push_close(player, &session, "plugin");
            self.schedule_close(player, !dialog, dialog);
        }
        code::OK
    }

    pub(crate) fn menu_close_owner(&self, player: PlayerId, owner: &str) -> u32 {
        if let Err(c) = check_owner(owner) {
            return c;
        }
        let removed = {
            let mut st = lock(&self.menu);
            match st.by_player.get(&player) {
                None => return code::UNCHANGED,
                Some(s) if s.owner != owner => return code::NOT_OWNER,
                Some(_) => st.by_player.remove(&player),
            }
        };
        if let Some(session) = removed {
            let dialog = session.kind == MenuKind::Dialog;
            self.push_close(player, &session, "plugin");
            self.schedule_close(player, !dialog, dialog);
        }
        code::OK
    }

    // -----------------------------------------------------------------------------------------
    // Player-owner tasks

    fn menu_fail(&self, player: PlayerId, session_id: u64, reason: &str) {
        let removed = {
            let mut st = lock(&self.menu);
            match st.by_player.get(&player) {
                Some(s) if s.id == session_id => st.by_player.remove(&player),
                _ => None,
            }
        };
        if let Some(session) = removed {
            self.push_close(player, &session, reason);
        }
    }

    fn menu_task_open(&self, uuid: Uuid, session_id: u64, ctx: &Ctx<'_>) {
        let player = PlayerId::from(uuid);
        let snapshot = {
            let st = lock(&self.menu);
            match st.by_player.get(&player) {
                Some(s) if s.id == session_id => Some((s.kind, s.spec.clone())),
                _ => None,
            }
        };
        let Some((kind, spec)) = snapshot else {
            return;
        };
        match kind {
            MenuKind::Dialog => {
                let Some(dialog) = &spec.dialog else {
                    return;
                };
                let definition = spec::dialog_snbt(dialog, session_id);
                let _ = raw::inventories::close_menu(ctx, uuid);
                if let Err(e) = raw::players::show_dialog(ctx, uuid, &definition) {
                    soulshale_plugin::warn!("ui-menu: show_dialog failed: {e}");
                    self.menu_fail(player, session_id, "error");
                }
            }
            MenuKind::Menu | MenuKind::Input => {
                let _ = raw::players::clear_dialog(ctx, uuid);
                let menu = build_menu(&spec);
                match ctx.player(uuid).open(&menu) {
                    Ok(container) => {
                        let mut st = lock(&self.menu);
                        if let Some(s) = st.by_player.get_mut(&player)
                            && s.id == session_id
                        {
                            s.container_id = Some(container);
                            s.applied_slots = s.spec.slots.clone();
                            s.applied_title = s.spec.title.clone();
                        }
                    }
                    Err(e) => {
                        soulshale_plugin::warn!("ui-menu: open menu failed: {e}");
                        self.menu_fail(player, session_id, "error");
                    }
                }
            }
        }
    }

    fn menu_task_apply(&self, uuid: Uuid, session_id: u64, ctx: &Ctx<'_>) {
        let player = PlayerId::from(uuid);
        enum Work {
            Dialog(String),
            Menu {
                title: Value,
                applied_title: Value,
                slots: Vec<SlotSpec>,
                applied_slots: Vec<SlotSpec>,
            },
        }
        let work = {
            let st = lock(&self.menu);
            let Some(s) = st.by_player.get(&player) else {
                return;
            };
            if s.id != session_id {
                return;
            }
            match s.kind {
                MenuKind::Dialog => match &s.spec.dialog {
                    Some(d) => Work::Dialog(spec::dialog_snbt(d, session_id)),
                    None => return,
                },
                MenuKind::Menu => {
                    if s.container_id.is_none() {
                        // The open task reads the current spec itself.
                        return;
                    }
                    Work::Menu {
                        title: s.spec.title.clone(),
                        applied_title: s.applied_title.clone(),
                        slots: s.spec.slots.clone(),
                        applied_slots: s.applied_slots.clone(),
                    }
                }
                MenuKind::Input => return,
            }
        };
        match work {
            Work::Dialog(definition) => {
                if let Err(e) = raw::players::show_dialog(ctx, uuid, &definition) {
                    soulshale_plugin::warn!("ui-menu: show_dialog update failed: {e}");
                }
            }
            Work::Menu {
                title,
                applied_title,
                slots,
                applied_slots,
            } => {
                if title != applied_title {
                    let text = text_from_value(&title);
                    if let Err(e) = raw::inventories::set_menu_title(ctx, uuid, &text) {
                        soulshale_plugin::warn!("ui-menu: set title failed: {e}");
                    }
                }
                let old: std::collections::BTreeMap<u32, &SlotSpec> =
                    applied_slots.iter().map(|s| (s.slot, s)).collect();
                let new: std::collections::BTreeMap<u32, &SlotSpec> =
                    slots.iter().map(|s| (s.slot, s)).collect();
                let mut changed = false;
                for slot in 0..MenuKind::max_slots(&slots, &applied_slots) {
                    let before = old.get(&slot).copied();
                    let after = new.get(&slot).copied();
                    if before == after {
                        continue;
                    }
                    let result = match after {
                        Some(slot_spec) => match item_of_slot(slot_spec) {
                            Ok(stack) => {
                                raw::inventories::set_menu_slot(ctx, uuid, slot, stack.handle())
                            }
                            Err(e) => {
                                soulshale_plugin::warn!("ui-menu: cannot build item: {e}");
                                continue;
                            }
                        },
                        None => {
                            raw::inventories::set_menu_slot(ctx, uuid, slot, abi::item_stack::EMPTY)
                        }
                    };
                    match result {
                        Ok(()) => changed = true,
                        Err(e) => soulshale_plugin::warn!("ui-menu: set slot {slot} failed: {e}"),
                    }
                }
                let _ = changed;
                let mut st = lock(&self.menu);
                if let Some(s) = st.by_player.get_mut(&player)
                    && s.id == session_id
                {
                    s.applied_slots = slots;
                    s.applied_title = title;
                }
            }
        }
    }

    /// Reads the anvil text of a submitted input prompt, reports it and closes the menu.
    #[allow(clippy::too_many_arguments)]
    fn menu_task_input_submit(
        &self,
        player: PlayerId,
        uuid: Uuid,
        session: u64,
        owner: String,
        menu: String,
        context: String,
        ctx: &Ctx<'_>,
    ) {
        let value = match raw::inventories::anvil_text(ctx, uuid) {
            Ok(v) => v,
            Err(e) => {
                soulshale_plugin::warn!("ui-menu: anvil text: {e}");
                String::new()
            }
        };
        self.push_event(OutEvent::MenuSubmit {
            player,
            session,
            owner: owner.clone(),
            menu: menu.clone(),
            context: context.clone(),
            value,
        });
        self.push_event(OutEvent::MenuClose {
            player,
            session,
            owner,
            menu,
            context,
            kind: MenuKind::Input.name().to_owned(),
            reason: "action".to_owned(),
        });
        let _ = raw::inventories::close_menu(ctx, uuid);
    }

    // -----------------------------------------------------------------------------------------
    // Events

    /// Handles an inventory click. Returns `true` when the click must be cancelled.
    pub(crate) fn menu_click(
        &self,
        player_uuid: Uuid,
        menu_type: &str,
        slot: i32,
        mouse: i32,
        click: u32,
    ) -> bool {
        let player = PlayerId::from(player_uuid);
        enum Found {
            None,
            Input {
                id: u64,
                owner: String,
                menu: String,
                context: String,
            },
            Menu {
                id: u64,
                owner: String,
                menu: String,
                context: String,
                button: Option<String>,
                in_menu: bool,
            },
        }
        let found = {
            let st = lock(&self.menu);
            match st.by_player.get(&player) {
                Some(s)
                    if s.kind != MenuKind::Dialog
                        && s.container_id.is_some()
                        && s.layout_matches(menu_type) =>
                {
                    match s.kind {
                        MenuKind::Input => Found::Input {
                            id: s.id,
                            owner: s.owner.clone(),
                            menu: s.menu.clone(),
                            context: s.context.clone(),
                        },
                        MenuKind::Menu => Found::Menu {
                            id: s.id,
                            owner: s.owner.clone(),
                            menu: s.menu.clone(),
                            context: s.context.clone(),
                            button: s.button_at(slot),
                            in_menu: slot >= 0 && (slot as u32) < s.spec.container_slots,
                        },
                        MenuKind::Dialog => Found::None,
                    }
                }
                _ => Found::None,
            }
        };
        match found {
            Found::None => false,
            Found::Input {
                id,
                owner,
                menu,
                context,
            } => {
                // Slot 2 of the anvil is the result: the name is read and reported by a task on
                // the player's owner (the click handler runs inside a lent menu view, where the
                // anvil cannot be read).
                if slot == 2 {
                    let removed = {
                        let mut st = lock(&self.menu);
                        match st.by_player.get(&player) {
                            Some(s)
                                if s.kind == MenuKind::Input && s.id == id && s.owner == owner =>
                            {
                                st.by_player.remove(&player)
                            }
                            _ => None,
                        }
                    };
                    if removed.is_some() {
                        let uuid = player.uuid();
                        run_on_player(uuid, move |ctx| {
                            if let Some(shared) = crate::shared_arc() {
                                shared.menu_task_input_submit(
                                    player, uuid, id, owner, menu, context, ctx,
                                );
                            }
                            Ok(())
                        });
                    }
                }
                true
            }
            Found::Menu {
                id,
                owner,
                menu,
                context,
                button,
                in_menu,
            } => {
                if in_menu {
                    self.push_event(OutEvent::MenuClick {
                        player,
                        session: id,
                        owner,
                        menu,
                        context,
                        slot,
                        button,
                        mouse,
                        click: click_name(click),
                    });
                }
                true
            }
        }
    }

    /// Handles an inventory drag. Returns `true` when it must be cancelled.
    pub(crate) fn menu_drag(&self, player: PlayerId, menu_type: &str) -> bool {
        let st = lock(&self.menu);
        st.by_player.get(&player).is_some_and(|s| {
            s.kind != MenuKind::Dialog && s.container_id.is_some() && s.layout_matches(menu_type)
        })
    }

    /// Handles an inventory close event.
    pub(crate) fn menu_closed(
        &self,
        player: PlayerId,
        menu_type: &str,
        container: u32,
        flags: u32,
    ) {
        let removed = {
            let mut st = lock(&self.menu);
            let ours = st.by_player.get(&player).is_some_and(|s| {
                s.kind != MenuKind::Dialog
                    && s.container_id == Some(container)
                    && s.layout_matches(menu_type)
            });
            if ours {
                st.by_player.remove(&player)
            } else {
                None
            }
        };
        if let Some(session) = removed {
            let reason = if flags & abi::events::menu_flag::CLIENT != 0 {
                "player"
            } else {
                "server"
            };
            self.push_close(player, &session, reason);
        }
    }

    /// Handles a `PlayerCustomClick` event (a dialog button).
    pub(crate) fn dialog_custom_click(&self, player_uuid: Uuid, id: &str, payload: &str) {
        if id != spec::DIALOG_ACTION_ID {
            return;
        }
        let Ok(parsed) = snbt::parse_compound(payload) else {
            soulshale_plugin::debug!("ui-menu: dialog payload is not an SNBT compound");
            return;
        };
        let Some(session_id) = parsed.get("session").and_then(dialog_u64) else {
            return;
        };
        let Some(action) = parsed
            .get("action")
            .and_then(Value::as_str)
            .map(str::to_owned)
        else {
            return;
        };
        let mut inputs = Map::new();
        for (k, v) in &parsed {
            if k != "session" && k != "action" {
                inputs.insert(k.clone(), v.clone());
            }
        }
        let player = PlayerId::from(player_uuid);
        let mut st = lock(&self.menu);
        let Some(session) = st.by_player.get(&player) else {
            return;
        };
        if session.kind != MenuKind::Dialog || session.id != session_id {
            return;
        }
        let after = session
            .spec
            .dialog
            .as_ref()
            .map_or(spec::AfterAction::Close, |d| d.after_action);
        self.push_event(OutEvent::DialogAction {
            player,
            session: session.id,
            owner: session.owner.clone(),
            menu: session.menu.clone(),
            context: session.context.clone(),
            action,
            inputs: Value::Object(inputs),
        });
        if after == spec::AfterAction::Close {
            if let Some(session) = st.by_player.remove(&player) {
                self.push_close(player, &session, "action");
            }
        }
    }

    // -----------------------------------------------------------------------------------------
    // Lifecycle and debugging

    pub(crate) fn menu_on_leave(&self, player: PlayerId) {
        let removed = lock(&self.menu).by_player.remove(&player);
        if let Some(session) = removed {
            self.push_close(player, &session, "leave");
        }
    }

    pub(crate) fn menu_reset(&self) {
        lock(&self.menu).by_player.clear();
    }

    pub(crate) fn menu_debug(&self, player: PlayerId) -> String {
        let st = lock(&self.menu);
        match st.by_player.get(&player) {
            None => "menu: no session".to_owned(),
            Some(s) => format!(
                "menu: #{} {} owner={} menu={} context={:?} layout={} container={:?}",
                s.id,
                s.kind.name(),
                s.owner,
                s.menu,
                s.context,
                s.spec.layout,
                s.container_id
            ),
        }
    }
}

impl MenuSession {
    fn layout_matches(&self, menu_type: &str) -> bool {
        self.spec.layout == menu_type
    }
}

impl MenuKind {
    fn max_slots(a: &[SlotSpec], b: &[SlotSpec]) -> u32 {
        let top = |slots: &[SlotSpec]| slots.iter().map(|s| s.slot + 1).max().unwrap_or(0);
        top(a).max(top(b))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;
    use crate::testutil::test_shared;
    use serde_json::json;

    fn shared() -> std::sync::Arc<super::super::Shared> {
        test_shared(Settings::parse(|_| None, |_| None, |_| None))
    }

    fn p(n: u64) -> PlayerId {
        PlayerId(n, n)
    }

    #[test]
    fn open_update_close_sessions() {
        let sh = shared();
        let alice = p(1);
        let mut out = 0u64;
        let spec = json!({"id":"shop","context":"page=0","slots":[{"slot":13,"item":"minecraft:diamond","button":"buy"}]});
        assert_eq!(
            sh.menu_open(alice, "plug", spec.to_string().as_bytes(), &mut out),
            code::OK
        );
        assert!(out > 0);
        let first = out;
        // Another open replaces the old session and emits a close ("replaced").
        let spec2 = json!({"id":"shop","context":"page=1","slots":[{"slot":13,"item":"minecraft:diamond","button":"buy"}]});
        assert_eq!(
            sh.menu_open(alice, "plug", spec2.to_string().as_bytes(), &mut out),
            code::OK
        );
        assert_ne!(out, first);
        let events: Vec<OutEvent> = lock(&sh.outbox).clone();
        assert!(events.iter().any(|e| matches!(e, OutEvent::MenuClose { session, reason, .. } if *session == first && reason == "replaced")));
        // Simulate the open task having set the container id.
        {
            let mut st = lock(&sh.menu);
            let s = st.by_player.get_mut(&alice).unwrap();
            s.container_id = Some(7);
        }
        // Same spec again: UNCHANGED; another owner: NOT_OWNER; wrong session: NOT_FOUND.
        assert_eq!(
            sh.menu_update(alice, "plug", out, spec2.to_string().as_bytes()),
            code::UNCHANGED
        );
        assert_eq!(
            sh.menu_update(alice, "other", out, spec2.to_string().as_bytes()),
            code::NOT_OWNER
        );
        assert_eq!(
            sh.menu_update(alice, "plug", out + 1, spec2.to_string().as_bytes()),
            code::NOT_FOUND
        );
        // Kind and layout cannot change in place.
        assert_eq!(
            sh.menu_update(
                alice,
                "plug",
                out,
                json!({"kind":"dialog"}).to_string().as_bytes()
            ),
            code::BAD_SPEC
        );
        assert_eq!(
            sh.menu_update(
                alice,
                "plug",
                out,
                json!({"layout":"generic_9x6"}).to_string().as_bytes()
            ),
            code::BAD_SPEC
        );
        // Updating the slots keeps the session and queues nothing but the apply task.
        let spec3 = json!({"id":"shop","context":"page=2","slots":[{"slot":10,"item":"minecraft:emerald","button":"next"}]});
        assert_eq!(
            sh.menu_update(alice, "plug", out, spec3.to_string().as_bytes()),
            code::OK
        );
        {
            let st = lock(&sh.menu);
            let s = st.by_player.get(&alice).unwrap();
            assert_eq!(s.id, out);
            assert_eq!(s.context, "page=2");
            assert_eq!(s.spec.button_at(10), Some("next"));
        }
        // Closing someone else's session is NOT_OWNER, the owner closes it.
        assert_eq!(sh.menu_close(alice, "other", out), code::NOT_OWNER);
        assert_eq!(sh.menu_close(alice, "plug", out), code::OK);
        assert_eq!(sh.menu_close(alice, "plug", out), code::NOT_FOUND);
        let events: Vec<OutEvent> = lock(&sh.outbox).clone();
        assert!(events.iter().any(|e| matches!(e, OutEvent::MenuClose { session, reason, .. } if *session == out && reason == "plugin")));
        // close_owner on no session: UNCHANGED.
        assert_eq!(sh.menu_close_owner(alice, "plug"), code::UNCHANGED);
        // Invalid open specs do not touch the current session.
        assert_eq!(
            sh.menu_open(alice, "plug", b"nope", &mut out),
            code::BAD_JSON
        );
        assert_eq!(sh.menu_open(alice, "Bad", b"{}", &mut out), code::INVALID);
        assert_eq!(
            sh.menu_open(alice, "soulshale-ui", b"{}", &mut out),
            code::NOT_OWNER
        );
        assert_eq!(
            sh.menu_open(alice, "plug", b"{}", std::ptr::null_mut()),
            code::INVALID
        );
        assert_eq!(
            sh.menu_open(
                alice,
                "plug",
                json!({"id":"m"}).to_string().as_bytes(),
                &mut out
            ),
            code::OK
        );
        assert_eq!(sh.menu_close_owner(alice, "plug"), code::OK);
    }

    #[test]
    fn clicks_are_cancelled_and_mapped_to_buttons() {
        let sh = shared();
        let alice = p(2);
        let uuid = alice.uuid();
        let mut out = 0;
        let spec = json!({"id":"shop","context":"c1","slots":[
            {"slot": 10, "item":"minecraft:diamond", "button":"buy"},
            {"slot": 11, "item":"minecraft:stone"}
        ]});
        assert_eq!(
            sh.menu_open(alice, "plug", spec.to_string().as_bytes(), &mut out),
            code::OK
        );
        // Before the open task ran (no container id) clicks pass through.
        assert!(!sh.menu_drag(alice, "minecraft:generic_9x3"));
        // Simulate the open task by setting the container id.
        {
            let mut st = lock(&sh.menu);
            let s = st.by_player.get_mut(&alice).unwrap();
            s.container_id = Some(3);
        }
        assert!(sh.menu_drag(alice, "minecraft:generic_9x3"));
        assert!(!sh.menu_drag(alice, "minecraft:generic_9x6"));
        // Close by the client (CLIENT flag) reports "player"; a mismatched container is ignored.
        sh.menu_closed(alice, "minecraft:generic_9x3", 99, 2);
        assert!(lock(&sh.menu).by_player.contains_key(&alice));
        // A dialog custom click payload (as the client sends it) fires a dialog action.
        let dspec = json!({"kind":"dialog","id":"dlg","dialog_type":"multi_action",
            "actions":[{"id":"apply","label":"Apply"}], "inputs":[{"type":"text","key":"name"}]});
        assert_eq!(
            sh.menu_open(alice, "plug", dspec.to_string().as_bytes(), &mut out),
            code::OK
        );
        let session = out;
        let events_before = lock(&sh.outbox).len();
        sh.dialog_custom_click(
            uuid,
            "soulshale-ui:dialog",
            &format!(r#"{{session:"{session}",action:"apply",name:"Bob",flag:1b}}"#),
        );
        let events: Vec<OutEvent> = lock(&sh.outbox).clone();
        assert!(events.len() > events_before);
        let action = events.iter().rev().find_map(|e| match e {
            OutEvent::DialogAction {
                session: s,
                action,
                inputs,
                ..
            } => Some((*s, action.clone(), inputs.clone())),
            _ => None,
        });
        let action = action.unwrap();
        assert_eq!(action.0, session);
        assert_eq!(action.1, "apply");
        assert_eq!(action.2, json!({"flag": true, "name": "Bob"}));
        // after_action "close" (default) ends the session; payloads for other sessions are ignored.
        assert!(!lock(&sh.menu).by_player.contains_key(&alice));
        sh.dialog_custom_click(
            uuid,
            "soulshale-ui:dialog",
            &format!(r#"{{session:"{session}",action:"apply"}}"#),
        );
        sh.dialog_custom_click(
            uuid,
            "other:id",
            &format!(r#"{{session:"{session}",action:"apply"}}"#),
        );
        assert!(!lock(&sh.menu).by_player.contains_key(&alice));
        sh.menu_closed(alice, "minecraft:generic_9x3", 3, 2);
        sh.menu_on_leave(alice);
    }

    #[test]
    fn client_close_emits_player_reason() {
        let sh = shared();
        let bob = p(3);
        let mut out = 0;
        assert_eq!(
            sh.menu_open(
                bob,
                "plug",
                json!({"id":"m"}).to_string().as_bytes(),
                &mut out
            ),
            code::OK
        );
        {
            let mut st = lock(&sh.menu);
            st.by_player.get_mut(&bob).unwrap().container_id = Some(12);
        }
        lock(&sh.outbox).clear();
        sh.menu_closed(
            bob,
            "minecraft:generic_9x3",
            12,
            abi::events::menu_flag::CLIENT,
        );
        let events = lock(&sh.outbox).clone();
        assert!(events.iter().any(|e| matches!(e, OutEvent::MenuClose { session, reason, kind, .. } if *session == out && reason == "player" && kind == "menu")));
        // Non-client close without our container id: ignored.
        assert_eq!(
            sh.menu_open(
                bob,
                "plug",
                json!({"id":"m"}).to_string().as_bytes(),
                &mut out
            ),
            code::OK
        );
        {
            let mut st = lock(&sh.menu);
            st.by_player.get_mut(&bob).unwrap().container_id = Some(13);
        }
        lock(&sh.outbox).clear();
        sh.menu_closed(bob, "minecraft:generic_9x4", 13, 0);
        assert!(lock(&sh.menu).by_player.contains_key(&bob));
        sh.menu_closed(bob, "minecraft:generic_9x3", 13, 0);
        let events = lock(&sh.outbox).clone();
        assert!(
            events
                .iter()
                .any(|e| matches!(e, OutEvent::MenuClose { reason, .. } if reason == "server"))
        );
        // Leaving ends a session with "leave".
        assert_eq!(
            sh.menu_open(
                bob,
                "plug",
                json!({"id":"m"}).to_string().as_bytes(),
                &mut out
            ),
            code::OK
        );
        lock(&sh.outbox).clear();
        sh.menu_on_leave(bob);
        let events = lock(&sh.outbox).clone();
        assert!(events.iter().any(|e| matches!(e, OutEvent::MenuClose { reason, kind, .. } if reason == "leave" && kind == "menu")));
    }
}
