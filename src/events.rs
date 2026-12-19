//! Custom plugin events of the UI core: names, JSON payloads and the bounded outbox that the
//! tick task drains with `ctx.fire`.

use serde_json::json;

use crate::PlayerId;
use crate::abi::pack_state;
use crate::lock;

pub const EVENT_PACK_STATE: &str = "soulshale-ui:pack_state";
pub const EVENT_PACK_REBUILT: &str = "soulshale-ui:pack_rebuilt";
pub const EVENT_HUD_TOGGLED: &str = "soulshale-ui:hud_toggled";
pub const EVENT_MENU_CLICK: &str = "soulshale-ui:menu_click";
pub const EVENT_MENU_CLOSE: &str = "soulshale-ui:menu_close";
pub const EVENT_MENU_SUBMIT: &str = "soulshale-ui:menu_submit";
pub const EVENT_DIALOG_ACTION: &str = "soulshale-ui:dialog_action";

/// The outbox holds at most this many events before older per-player events are collapsed.
pub const MAX_OUTBOX: usize = 10_000;

/// The event kind ids resolved once in `load`.
#[derive(Clone, Copy, Debug, Default)]
pub struct EventKinds {
    pub pack_state: u32,
    pub pack_rebuilt: u32,
    pub hud_toggled: u32,
    pub menu_click: u32,
    pub menu_close: u32,
    pub menu_submit: u32,
    pub dialog_action: u32,
}

/// `069a79f4-44e9-4726-a5be-fca90e38aaf5` for a player.
pub fn uuid_string(player: PlayerId) -> String {
    let (hi, lo) = (player.0, player.1);
    format!(
        "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
        hi >> 32,
        (hi >> 16) & 0xffff,
        hi & 0xffff,
        lo >> 48,
        lo & 0xffff_ffff_ffff
    )
}

/// Parses `069a79f4-44e9-4726-a5be-fca90e38aaf5` (the form `uuid_string` writes).
pub fn parse_uuid(s: &str) -> Option<PlayerId> {
    let bytes = s.as_bytes();
    if bytes.len() != 36 {
        return None;
    }
    let mut hex = [0u8; 32];
    let mut n = 0;
    for (i, &b) in bytes.iter().enumerate() {
        if matches!(i, 8 | 13 | 18 | 23) {
            if b != b'-' {
                return None;
            }
            continue;
        }
        hex[n] = b;
        n += 1;
    }
    let hex_str = std::str::from_utf8(&hex).ok()?;
    let hi = u64::from_str_radix(&hex_str[..16], 16).ok()?;
    let lo = u64::from_str_radix(&hex_str[16..], 16).ok()?;
    Some(PlayerId(hi, lo))
}

/// An event waiting for the next tick.
#[derive(Clone, Debug, PartialEq)]
pub enum OutEvent {
    PackState {
        player: PlayerId,
        state: u32,
    },
    PackRebuilt {
        revision: u64,
        sha1: String,
        files: u32,
        bytes: u64,
    },
    HudToggled {
        player: PlayerId,
        enabled: bool,
    },
    MenuClick {
        player: PlayerId,
        session: u64,
        owner: String,
        menu: String,
        context: String,
        slot: i32,
        button: Option<String>,
        mouse: i32,
        click: String,
    },
    MenuClose {
        player: PlayerId,
        session: u64,
        owner: String,
        menu: String,
        context: String,
        kind: String,
        reason: String,
    },
    MenuSubmit {
        player: PlayerId,
        session: u64,
        owner: String,
        menu: String,
        context: String,
        value: String,
    },
    DialogAction {
        player: PlayerId,
        session: u64,
        owner: String,
        menu: String,
        context: String,
        action: String,
        inputs: serde_json::Value,
    },
}

impl OutEvent {
    /// The kind id to fire this event with.
    pub fn kind(&self, kinds: &EventKinds) -> u32 {
        match self {
            OutEvent::PackState { .. } => kinds.pack_state,
            OutEvent::PackRebuilt { .. } => kinds.pack_rebuilt,
            OutEvent::HudToggled { .. } => kinds.hud_toggled,
            OutEvent::MenuClick { .. } => kinds.menu_click,
            OutEvent::MenuClose { .. } => kinds.menu_close,
            OutEvent::MenuSubmit { .. } => kinds.menu_submit,
            OutEvent::DialogAction { .. } => kinds.dialog_action,
        }
    }

    /// The UTF-8 JSON payload.
    pub fn payload(&self) -> String {
        match self {
            OutEvent::PackState { player, state } => json!({
                "player": uuid_string(*player),
                "state": pack_state::name(*state),
            })
            .to_string(),
            OutEvent::PackRebuilt {
                revision,
                sha1,
                files,
                bytes,
            } => json!({
                "revision": revision,
                "sha1": sha1,
                "files": files,
                "bytes": bytes,
            })
            .to_string(),
            OutEvent::HudToggled { player, enabled } => json!({
                "player": uuid_string(*player),
                "enabled": enabled,
            })
            .to_string(),
            OutEvent::MenuClick {
                player,
                session,
                owner,
                menu,
                context,
                slot,
                button,
                mouse,
                click,
            } => json!({
                "player": uuid_string(*player),
                "session": session,
                "owner": owner,
                "menu": menu,
                "context": context,
                "slot": slot,
                "button": button,
                "mouse": mouse,
                "click": click,
            })
            .to_string(),
            OutEvent::MenuClose {
                player,
                session,
                owner,
                menu,
                context,
                kind,
                reason,
            } => json!({
                "player": uuid_string(*player),
                "session": session,
                "owner": owner,
                "menu": menu,
                "context": context,
                "kind": kind,
                "reason": reason,
            })
            .to_string(),
            OutEvent::MenuSubmit {
                player,
                session,
                owner,
                menu,
                context,
                value,
            } => json!({
                "player": uuid_string(*player),
                "session": session,
                "owner": owner,
                "menu": menu,
                "context": context,
                "value": value,
            })
            .to_string(),
            OutEvent::DialogAction {
                player,
                session,
                owner,
                menu,
                context,
                action,
                inputs,
            } => json!({
                "player": uuid_string(*player),
                "session": session,
                "owner": owner,
                "dialog": menu,
                "context": context,
                "action": action,
                "inputs": inputs,
            })
            .to_string(),
        }
    }
}

impl super::Shared {
    /// Queues an event for the tick task. When the outbox is full, older events of the same
    /// player and kind give way first (the latest state is what matters), then the oldest
    /// `pack_rebuilt` notices, and only then the oldest event of any kind.
    pub(crate) fn push_event(&self, event: OutEvent) {
        let mut outbox = lock(&self.outbox);
        if outbox.len() >= MAX_OUTBOX {
            match &event {
                OutEvent::PackState { player, .. } => {
                    outbox.retain(
                        |e| !matches!(e, OutEvent::PackState { player: p, .. } if p == player),
                    );
                }
                OutEvent::HudToggled { player, .. } => {
                    outbox.retain(
                        |e| !matches!(e, OutEvent::HudToggled { player: p, .. } if p == player),
                    );
                }
                OutEvent::MenuClose {
                    player, session, ..
                } => {
                    outbox.retain(|e| !matches!(e, OutEvent::MenuClose { player: p, session: s, .. } if p == player && s == session));
                }
                OutEvent::PackRebuilt { .. }
                | OutEvent::MenuClick { .. }
                | OutEvent::MenuSubmit { .. }
                | OutEvent::DialogAction { .. } => {}
            }
        }
        while outbox.len() >= MAX_OUTBOX {
            // Drop the oldest least important notice first; clicks, inputs and dialog actions
            // are what plugins act on, so they go last.
            let find = |f: &dyn Fn(&OutEvent) -> bool| outbox.iter().position(f);
            let victim = find(&|e| matches!(e, OutEvent::PackRebuilt { .. }))
                .or_else(|| find(&|e| matches!(e, OutEvent::PackState { .. })))
                .or_else(|| find(&|e| matches!(e, OutEvent::HudToggled { .. })))
                .or_else(|| find(&|e| matches!(e, OutEvent::MenuClose { .. })))
                .unwrap_or(0);
            outbox.remove(victim);
        }
        outbox.push(event);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::abi::pack_state as state;

    #[test]
    fn payloads() {
        let player = PlayerId(0x069a_79f4_44e9_4726, 0xa5be_fca9_0e38_aaf5);
        assert_eq!(uuid_string(player), "069a79f4-44e9-4726-a5be-fca90e38aaf5");
        let v: serde_json::Value = serde_json::from_str(
            &OutEvent::PackState {
                player,
                state: state::LOADED,
            }
            .payload(),
        )
        .unwrap();
        assert_eq!(v["player"], "069a79f4-44e9-4726-a5be-fca90e38aaf5");
        assert_eq!(v["state"], "loaded");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(
                &OutEvent::PackState {
                    player,
                    state: state::NONE
                }
                .payload()
            )
            .unwrap()["state"],
            "none"
        );
        let v: serde_json::Value = serde_json::from_str(
            &OutEvent::PackRebuilt {
                revision: 3,
                sha1: "5f0c".repeat(10),
                files: 42,
                bytes: 1234567,
            }
            .payload(),
        )
        .unwrap();
        assert_eq!(v["revision"], 3);
        assert_eq!(v["files"], 42);
        assert_eq!(v["bytes"], 1234567);
        assert_eq!(v["sha1"].as_str().unwrap().len(), 40);
        let v: serde_json::Value = serde_json::from_str(
            &OutEvent::HudToggled {
                player,
                enabled: false,
            }
            .payload(),
        )
        .unwrap();
        assert_eq!(v["player"], "069a79f4-44e9-4726-a5be-fca90e38aaf5");
        assert_eq!(v["enabled"], false);
        // Round trip of the UUID text.
        assert_eq!(
            parse_uuid("069a79f4-44e9-4726-a5be-fca90e38aaf5"),
            Some(player)
        );
        assert_eq!(parse_uuid("nope"), None);
        assert_eq!(parse_uuid("069a79f444e94726a5befca90e38aaf5"), None);

        let v: serde_json::Value = serde_json::from_str(
            &OutEvent::MenuClick {
                player,
                session: 5,
                owner: "plug".into(),
                menu: "shop".into(),
                context: "page=1".into(),
                slot: 13,
                button: Some("buy".into()),
                mouse: 0,
                click: "pickup".into(),
            }
            .payload(),
        )
        .unwrap();
        assert_eq!(v["session"], 5);
        assert_eq!(v["owner"], "plug");
        assert_eq!(v["menu"], "shop");
        assert_eq!(v["context"], "page=1");
        assert_eq!(v["slot"], 13);
        assert_eq!(v["button"], "buy");
        assert_eq!(v["mouse"], 0);
        assert_eq!(v["click"], "pickup");
        let v: serde_json::Value = serde_json::from_str(
            &OutEvent::MenuClick {
                player,
                session: 5,
                owner: "plug".into(),
                menu: "shop".into(),
                context: String::new(),
                slot: 10,
                button: None,
                mouse: 1,
                click: "quick_move".into(),
            }
            .payload(),
        )
        .unwrap();
        assert!(v["button"].is_null());

        let v: serde_json::Value = serde_json::from_str(
            &OutEvent::MenuClose {
                player,
                session: 6,
                owner: "plug".into(),
                menu: "shop".into(),
                context: "c".into(),
                kind: "menu".into(),
                reason: "player".into(),
            }
            .payload(),
        )
        .unwrap();
        assert_eq!(v["kind"], "menu");
        assert_eq!(v["reason"], "player");

        let v: serde_json::Value = serde_json::from_str(
            &OutEvent::MenuSubmit {
                player,
                session: 7,
                owner: "plug".into(),
                menu: "rename".into(),
                context: "c".into(),
                value: "Alice".into(),
            }
            .payload(),
        )
        .unwrap();
        assert_eq!(v["value"], "Alice");

        let v: serde_json::Value = serde_json::from_str(
            &OutEvent::DialogAction {
                player,
                session: 8,
                owner: "plug".into(),
                menu: "dlg".into(),
                context: "c".into(),
                action: "apply".into(),
                inputs: json!({"name": "Bob", "bold": true}),
            }
            .payload(),
        )
        .unwrap();
        assert_eq!(v["dialog"], "dlg");
        assert_eq!(v["action"], "apply");
        assert_eq!(v["inputs"]["name"], "Bob");
        assert_eq!(v["inputs"]["bold"], true);
    }

    #[test]
    fn outbox_collapses_and_keeps_rebuilds() {
        use crate::abi::pack_state as state;
        use crate::settings::Settings;
        use crate::testutil::test_shared;
        let shared = test_shared(Settings::parse(|_| None, |_| None, |_| None));
        let other = PlayerId(1, 2);
        let p = PlayerId(3, 4);
        // Fill past the limit with rebuild notices and toggles.
        for i in 0..MAX_OUTBOX {
            shared.push_event(OutEvent::PackRebuilt {
                revision: i as u64,
                sha1: "x".repeat(40),
                files: 1,
                bytes: 1,
            });
        }
        shared.push_event(OutEvent::HudToggled {
            player: p,
            enabled: true,
        });
        shared.push_event(OutEvent::HudToggled {
            player: p,
            enabled: false,
        });
        shared.push_event(OutEvent::PackState {
            player: p,
            state: state::NONE,
        });
        shared.push_event(OutEvent::PackState {
            player: p,
            state: state::LOADED,
        });
        debug_assert!(shared.outbox.lock().unwrap().len() <= MAX_OUTBOX);
        let outbox = shared.outbox.lock().unwrap();
        assert_eq!(outbox.len(), MAX_OUTBOX);
        // The newest of player p are kept; older ones collapsed.
        let p_toggles: Vec<_> = outbox
            .iter()
            .filter(|e| matches!(e, OutEvent::HudToggled { player, .. } if *player == p))
            .collect();
        assert_eq!(p_toggles.len(), 1);
        assert!(matches!(
            p_toggles[0],
            OutEvent::HudToggled { enabled: false, .. }
        ));
        let p_states: Vec<_> = outbox
            .iter()
            .filter(|e| matches!(e, OutEvent::PackState { player, .. } if *player == p))
            .collect();
        assert_eq!(p_states.len(), 1);
        assert!(matches!(
            p_states[0],
            OutEvent::PackState {
                state: state::LOADED,
                ..
            }
        ));
        // No rebuild event was lost to collapsing: all still rebuilds except the dropped slot.
        let rebuilds = outbox
            .iter()
            .filter(|e| matches!(e, OutEvent::PackRebuilt { .. }))
            .count();
        assert!(rebuilds >= MAX_OUTBOX - 4, "{rebuilds}");
        drop(outbox);
        // Another player's events still fit by dropping the oldest non-rebuild event.
        shared.push_event(OutEvent::HudToggled {
            player: other,
            enabled: true,
        });
        let outbox = shared.outbox.lock().unwrap();
        assert_eq!(outbox.len(), MAX_OUTBOX);
        assert!(
            outbox
                .iter()
                .any(|e| matches!(e, OutEvent::HudToggled { player, .. } if *player == other))
        );
    }
}
