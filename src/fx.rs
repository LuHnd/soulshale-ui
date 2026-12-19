//! `soulshale-ui-fx`: the transient and per-player surfaces around the HUD — the action bar
//! (one slot shared by owners, ordered by priority and TTL), titles, toasts, sounds,
//! particles, a per-player sidebar scoreboard (shown instead of the main one) and the tab
//! list header/footer.

use std::collections::{BTreeMap, HashMap};

use serde_json::{Value, json};
use soulshale_plugin::abi;
use soulshale_plugin::prelude::*;
use soulshale_plugin::raw;

use crate::PlayerId;
use crate::abi::code;
use crate::lock;
use crate::spec::{self, text_from_value};
use crate::validate::check_owner;

/// The owner the HUD's action-bar fallback is kept under; it has priority 0.
pub const HUD_FALLBACK_OWNER: &str = "soulshale-ui";
/// The objective name of the per-player sidebar.
const SIDEBAR_OBJECTIVE: &str = "ui";
/// Most sidebar lines Minecraft shows.
pub const MAX_SIDEBAR_LINES: usize = 15;
/// Largest TTL of an action bar entry (one minute).
pub const MAX_TTL_TICKS: u64 = 1200;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionBarEntry {
    /// Canonical JSON of the text component.
    pub text: String,
    pub priority: i32,
    pub ttl_ticks: u64,
    /// Absolute tick at which the entry expires (`None`: never).
    pub expires: Option<u64>,
    pub seq: u64,
}

#[derive(Clone, Debug)]
pub struct SidebarShown {
    pub owner: String,
    pub title: String,
    pub lines: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TabShown {
    pub owner: String,
    pub header: String,
    pub footer: String,
}

#[derive(Default)]
pub struct FxPlayer {
    /// Action bar entries by owner.
    pub actionbars: BTreeMap<String, ActionBarEntry>,
    /// What the player's action bar shows now (`None`: cleared).
    pub shown_actionbar: Option<String>,
    /// The player's private board handle, once one was needed.
    pub board: Option<u64>,
    /// Score holders currently set on the board (`line0..lineN`).
    pub board_lines: usize,
    /// The sidebar shown now.
    pub sidebar: Option<SidebarShown>,
    /// The tab list header/footer shown now.
    pub tab: Option<TabShown>,
}

#[derive(Default)]
pub struct FxState {
    pub players: HashMap<PlayerId, FxPlayer>,
    pub ticks: u64,
    pub seq: u64,
}

/// A sidebar scoreboard update, detached from the lock.
struct SidebarPlan {
    board: u64,
    title: Text,
    lines: Vec<Text>,
    reset_from: usize,
    was_showing: bool,
    new_board: bool,
}

impl SidebarPlan {
    fn was_showing(&self) -> bool {
        self.was_showing
    }
}

fn text_of(json: &str) -> Text {
    Text::json(json)
}

/// The JSON text of a component value, with plain strings kept as JSON strings.
fn canonical_text(v: &Value) -> String {
    serde_json::to_string(v).unwrap_or_else(|_| "\"\"".to_owned())
}

fn send_actionbar(player: PlayerId, text: Option<&str>) {
    let p = Player::new(player.uuid());
    let result = match text {
        Some(json) if !json.is_empty() => p.action_bar(Text::json(json)),
        _ => p.action_bar(Text::plain("")),
    };
    if let Err(e) = result {
        soulshale_plugin::debug!("fx: action bar: {e}");
    }
}

/// Picks the visible action bar entry: highest priority, then the latest set.
fn current_actionbar(player: &FxPlayer) -> Option<String> {
    player
        .actionbars
        .values()
        .filter(|e| !e.text.is_empty() && e.text != "\"\"")
        .max_by_key(|e| (e.priority, e.seq))
        .map(|e| e.text.clone())
}

fn parse_source(name: &str) -> Option<u32> {
    use abi::players::sound_source as s;
    Some(match name {
        "master" => s::MASTER,
        "music" => s::MUSIC,
        "record" => s::RECORD,
        "weather" => s::WEATHER,
        "block" => s::BLOCK,
        "hostile" => s::HOSTILE,
        "neutral" => s::NEUTRAL,
        "player" => s::PLAYER,
        "ambient" => s::AMBIENT,
        "voice" => s::VOICE,
        "ui" => s::UI,
        _ => return None,
    })
}

fn player_pos(player: PlayerId, eye: bool) -> Vec3 {
    match Player::new(player.uuid()).position() {
        Ok(p) => {
            if eye {
                p.eye
            } else {
                p.pos
            }
        }
        Err(_) => Vec3 {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        },
    }
}

fn parse_pos(v: &Value) -> Result<Vec3, u32> {
    let arr = v
        .as_array()
        .filter(|a| a.len() == 3)
        .ok_or(code::BAD_SPEC)?;
    let mut out = [0.0f64; 3];
    for (slot, item) in out.iter_mut().zip(arr) {
        let n = item
            .as_f64()
            .filter(|f| f.is_finite())
            .ok_or(code::BAD_SPEC)?;
        if n.abs() > 3.0e7 {
            return Err(code::BAD_SPEC);
        }
        *slot = n;
    }
    Ok(Vec3 {
        x: out[0],
        y: out[1],
        z: out[2],
    })
}

impl super::Shared {
    // -----------------------------------------------------------------------------------------
    // Action bar

    /// Sets (or removes, with `text = None`) the action bar entry of `owner` and sends the new
    /// visible text when it changed.
    pub(crate) fn fx_set_actionbar_entry(
        &self,
        player: PlayerId,
        owner: &str,
        text: Option<String>,
        priority: i32,
        ttl_ticks: u64,
    ) -> u32 {
        let (result, send) = {
            let mut fx = lock(&self.fx);
            let ticks = fx.ticks;
            fx.seq = fx.seq.wrapping_add(1);
            let seq = fx.seq;
            let entry = fx.players.entry(player).or_default();
            let before = entry.shown_actionbar.clone();
            let result = match text {
                None => {
                    if entry.actionbars.remove(owner).is_none() {
                        code::UNCHANGED
                    } else {
                        code::OK
                    }
                }
                Some(text) => {
                    let expires = (ttl_ticks > 0).then(|| ticks.saturating_add(ttl_ticks));
                    let same = entry.actionbars.get(owner).is_some_and(|e| {
                        e.text == text && e.priority == priority && e.ttl_ticks == ttl_ticks
                    });
                    if same && ttl_ticks == 0 {
                        code::UNCHANGED
                    } else {
                        entry.actionbars.insert(
                            owner.to_owned(),
                            ActionBarEntry {
                                text,
                                priority,
                                ttl_ticks,
                                expires,
                                seq,
                            },
                        );
                        code::OK
                    }
                }
            };
            let now = current_actionbar(entry);
            let send = if now != before {
                entry.shown_actionbar = now.clone();
                Some(now)
            } else {
                None
            };
            (result, send)
        };
        if let Some(now) = send {
            send_actionbar(player, now.as_deref());
        }
        result
    }

    /// The HUD's fallback action bar: a built-in entry with priority 0.
    pub(crate) fn fx_hud_fallback_actionbar(&self, player: PlayerId, json: Option<String>) {
        let text = json.filter(|t| !t.is_empty());
        self.fx_set_actionbar_entry(player, HUD_FALLBACK_OWNER, text, 0, 0);
    }

    pub(crate) fn fx_actionbar(&self, player: PlayerId, owner: &str, bytes: &[u8]) -> u32 {
        if let Err(c) = check_owner(owner) {
            return c;
        }
        let obj = match spec::object(bytes) {
            Ok(o) => o,
            Err(c) => return c,
        };
        if let Ok(Some(true)) = spec::opt_bool(&obj, "clear") {
            return self.fx_set_actionbar_entry(player, owner, None, 0, 0);
        }
        let text_value = match obj.get("text") {
            Some(v) if !v.is_null() => v,
            _ => return code::BAD_SPEC,
        };
        let text = canonical_text(text_value);
        // An empty string clears the owner's entry.
        if text == "\"\"" {
            return self.fx_set_actionbar_entry(player, owner, None, 0, 0);
        }
        let priority = match spec::i32_or(&obj, "priority", 0) {
            Ok(v) => v,
            Err(c) => return c,
        };
        let ttl_ticks = match spec::u64_or(&obj, "ttl_ticks", 0) {
            Ok(v) => v,
            Err(c) => return c,
        };
        if ttl_ticks > MAX_TTL_TICKS {
            return code::BAD_SPEC;
        }
        self.fx_set_actionbar_entry(player, owner, Some(text), priority, ttl_ticks)
    }

    // -----------------------------------------------------------------------------------------
    // Titles, toasts, sounds, particles

    pub(crate) fn fx_title(&self, player: PlayerId, owner: &str, bytes: &[u8]) -> u32 {
        if let Err(c) = check_owner(owner) {
            return c;
        }
        let obj = match spec::object(bytes) {
            Ok(o) => o,
            Err(c) => return c,
        };
        if let Ok(Some(true)) = spec::opt_bool(&obj, "clear") {
            return host_code(raw::client::clear_title(player.uuid(), true));
        }
        let title = match spec::opt_component(&obj, "title") {
            Ok(v) => v,
            Err(c) => return c,
        };
        let subtitle = match spec::opt_component(&obj, "subtitle") {
            Ok(v) => v,
            Err(c) => return c,
        };
        if title.is_none() && subtitle.is_none() {
            return code::BAD_SPEC;
        }
        let text = |v: Option<Value>| v.map_or_else(|| Text::plain(""), |v| text_from_value(&v));
        let (fade_in, stay, fade_out) = match (
            spec::i32_or(&obj, "fade_in", 10),
            spec::i32_or(&obj, "stay", 70),
            spec::i32_or(&obj, "fade_out", 20),
        ) {
            (Ok(a), Ok(b), Ok(c))
                if (0..=1200).contains(&a)
                    && (0..=1200).contains(&b)
                    && (0..=1200).contains(&c) =>
            {
                (a, b, c)
            }
            (Ok(_), Ok(_), Ok(_)) => return code::BAD_SPEC,
            (Err(c), _, _) | (_, Err(c), _) | (_, _, Err(c)) => return c,
        };
        let (title, subtitle) = (text(title), text(subtitle));
        host_code(Player::new(player.uuid()).title(&title, &subtitle, fade_in, stay, fade_out))
    }

    fn play_sound_spec(&self, player: PlayerId, obj: &serde_json::Map<String, Value>) -> u32 {
        let id = match spec::opt_str(obj, "id") {
            Ok(Some(id)) => id,
            Ok(None) => return code::BAD_SPEC,
            Err(c) => return c,
        };
        if id.is_empty() || id.len() > 256 || id.chars().any(char::is_control) {
            return code::BAD_SPEC;
        }
        let source = match obj.get("source") {
            None | Some(Value::Null) => abi::players::sound_source::MASTER,
            Some(Value::String(s)) => match parse_source(s) {
                Some(v) => v,
                None => return code::BAD_SPEC,
            },
            Some(v) => match v.as_u64().and_then(|n| u32::try_from(n).ok()) {
                Some(n) if n <= abi::players::sound_source::UI => n,
                _ => return code::BAD_SPEC,
            },
        };
        let volume = match spec::f32_or(obj, "volume", 1.0) {
            Ok(v) if (0.0..=10.0).contains(&v) => v,
            Ok(_) => return code::BAD_SPEC,
            Err(c) => return c,
        };
        let pitch = match spec::f32_or(obj, "pitch", 1.0) {
            Ok(v) if (0.0..=4.0).contains(&v) => v,
            Ok(_) => return code::BAD_SPEC,
            Err(c) => return c,
        };
        let pos = match obj.get("pos") {
            None | Some(Value::Null) => player_pos(player, true),
            Some(v) => match parse_pos(v) {
                Ok(p) => p,
                Err(c) => return c,
            },
        };
        let seed = match spec::i64_or(obj, "seed", 0) {
            Ok(v) => v,
            Err(c) => return c,
        };
        let spec = abi::players::SoundSpec {
            size: abi::size_of::<abi::players::SoundSpec>(),
            sound: abi::Str::new(&id),
            source,
            pos,
            volume,
            pitch,
            seed,
        };
        host_code(raw::players::play_sound(player.uuid(), &spec))
    }

    pub(crate) fn fx_sound(&self, player: PlayerId, owner: &str, bytes: &[u8]) -> u32 {
        if let Err(c) = check_owner(owner) {
            return c;
        }
        let obj = match spec::object(bytes) {
            Ok(o) => o,
            Err(c) => return c,
        };
        self.play_sound_spec(player, &obj)
    }

    pub(crate) fn fx_particle(&self, player: PlayerId, owner: &str, bytes: &[u8]) -> u32 {
        if let Err(c) = check_owner(owner) {
            return c;
        }
        let obj = match spec::object(bytes) {
            Ok(o) => o,
            Err(c) => return c,
        };
        let id = match spec::opt_str(&obj, "id") {
            Ok(Some(s)) => s,
            Ok(None) => return code::BAD_SPEC,
            Err(c) => return c,
        };
        if id.is_empty() || id.len() > 512 || id.chars().any(char::is_control) {
            return code::BAD_SPEC;
        }
        let count = match spec::i32_or(&obj, "count", 1) {
            Ok(v) if (0..=1000).contains(&v) => v,
            Ok(_) => return code::BAD_SPEC,
            Err(c) => return c,
        };
        let delta = |key: &str| -> Result<f64, u32> {
            let v = spec::f32_or(&obj, key, 0.0)? as f64;
            if (0.0..=10.0).contains(&v) {
                Ok(v)
            } else {
                Err(code::BAD_SPEC)
            }
        };
        let (dx, dy, dz) = match (delta("dx"), delta("dy"), delta("dz")) {
            (Ok(a), Ok(b), Ok(c)) => (a, b, c),
            (Err(c), _, _) | (_, Err(c), _) | (_, _, Err(c)) => return c,
        };
        let speed = match spec::f32_or(&obj, "speed", 0.0) {
            Ok(v) if (0.0..=10.0).contains(&v) => v,
            Ok(_) => return code::BAD_SPEC,
            Err(c) => return c,
        };
        let force = match spec::bool_or(&obj, "force", false) {
            Ok(v) => v,
            Err(c) => return c,
        };
        let pos = match obj.get("pos") {
            None | Some(Value::Null) => player_pos(player, true),
            Some(v) => match parse_pos(v) {
                Ok(p) => p,
                Err(c) => return c,
            },
        };
        let spec = abi::players::ParticleSpec {
            size: abi::size_of::<abi::players::ParticleSpec>(),
            particle: abi::Str::new(&id),
            pos,
            delta: Vec3 {
                x: dx,
                y: dy,
                z: dz,
            },
            speed,
            count,
            force: u32::from(force),
        };
        host_code(raw::players::spawn_particle(player.uuid(), &spec))
    }

    pub(crate) fn fx_toast(&self, player: PlayerId, owner: &str, bytes: &[u8]) -> u32 {
        if let Err(c) = check_owner(owner) {
            return c;
        }
        let obj = match spec::object(bytes) {
            Ok(o) => o,
            Err(c) => return c,
        };
        let title = match spec::opt_component(&obj, "title") {
            Ok(v) => v,
            Err(c) => return c,
        };
        let subtitle = match spec::opt_component(&obj, "subtitle") {
            Ok(v) => v,
            Err(c) => return c,
        };
        if title.is_none() && subtitle.is_none() {
            return code::BAD_SPEC;
        }
        let style = match spec::str_or(&obj, "style", "title") {
            Ok(s) if s == "title" || s == "actionbar" => s,
            Ok(_) => return code::BAD_SPEC,
            Err(c) => return c,
        };
        let sound = match spec::str_or(&obj, "sound", "minecraft:entity.player.levelup") {
            Ok(s) => s,
            Err(c) => return c,
        };
        let (fade_in, stay, fade_out) = match (
            spec::i32_or(&obj, "fade_in", 5),
            spec::i32_or(&obj, "stay", 40),
            spec::i32_or(&obj, "fade_out", 10),
        ) {
            (Ok(a), Ok(b), Ok(c))
                if (0..=1200).contains(&a)
                    && (0..=1200).contains(&b)
                    && (0..=1200).contains(&c) =>
            {
                (a, b, c)
            }
            (Ok(_), Ok(_), Ok(_)) => return code::BAD_SPEC,
            (Err(c), _, _) | (_, Err(c), _) | (_, _, Err(c)) => return c,
        };
        let mut result;
        if style == "actionbar" {
            let mut parts: Vec<Value> = Vec::new();
            if let Some(t) = &title {
                parts.push(t.clone());
            }
            if let Some(s) = &subtitle {
                if !parts.is_empty() {
                    parts.push(json!(" "));
                }
                parts.push(s.clone());
            }
            let root = json!({"text": "", "extra": parts});
            let text = canonical_text(&root);
            result = if text == "\"\"" {
                code::OK
            } else {
                self.fx_set_actionbar_entry(
                    player,
                    owner,
                    Some(text),
                    spec::i32_or(&obj, "priority", 0).unwrap_or(0),
                    stay.max(1) as u64,
                )
            };
        } else {
            let t = title.map_or_else(|| Text::plain(""), |v| text_from_value(&v));
            let s = subtitle.map_or_else(|| Text::plain(""), |v| text_from_value(&v));
            result = host_code(Player::new(player.uuid()).title(&t, &s, fade_in, stay, fade_out));
        }
        if !sound.is_empty() && (result == code::OK || result == code::UNCHANGED) {
            let mut sound_obj = serde_json::Map::new();
            sound_obj.insert("id".into(), Value::String(sound));
            for key in ["volume", "pitch", "source"] {
                if let Some(v) = obj.get(key) {
                    sound_obj.insert(key.into(), v.clone());
                }
            }
            let s = self.play_sound_spec(player, &sound_obj);
            // A bad sound spec fails the call; a host failure (logged) leaves the toast shown.
            if s != code::OK && s != code::UNCHANGED && s != code::INTERNAL {
                result = s;
            }
        }
        result
    }

    // -----------------------------------------------------------------------------------------
    // Sidebar scoreboard

    fn apply_sidebar(&self, player: PlayerId, plan: SidebarPlan) -> Result<(), u32> {
        use abi::scoreboard::{display_slot, number_format, render_type};
        let board = plan.board;
        let objective = abi::client::ObjectiveSpec {
            size: abi::size_of::<abi::client::ObjectiveSpec>(),
            name: abi::Str::new(SIDEBAR_OBJECTIVE),
            display: plan.title.raw(),
            render_type: render_type::INTEGER,
            number_format: number_format::BLANK,
            format_value: Text::plain("").raw(),
        };
        if let Err(e) = raw::client::board_objective(board, &objective) {
            soulshale_plugin::warn!("fx: sidebar objective: {e}");
            return Err(code::INTERNAL);
        }
        if plan.new_board {
            if let Err(e) =
                raw::client::board_display(board, display_slot::SIDEBAR, SIDEBAR_OBJECTIVE)
            {
                soulshale_plugin::warn!("fx: sidebar display: {e}");
                return Err(code::INTERNAL);
            }
        }
        let total = plan.lines.len();
        for (i, line) in plan.lines.iter().enumerate() {
            let holder = format!("line{i}");
            let score = abi::client::ScoreSpec {
                size: abi::size_of::<abi::client::ScoreSpec>(),
                value: (total - i) as i32,
                display: line.raw(),
                number_format: number_format::NONE,
                format_value: Text::plain("").raw(),
            };
            if let Err(e) = raw::client::board_score(board, SIDEBAR_OBJECTIVE, &holder, &score) {
                soulshale_plugin::warn!("fx: sidebar score: {e}");
                return Err(code::INTERNAL);
            }
        }
        for i in total..plan.reset_from {
            let _ = raw::client::board_score_reset(board, SIDEBAR_OBJECTIVE, &format!("line{i}"));
        }
        if let Err(e) = raw::client::board_show(player.uuid(), board) {
            soulshale_plugin::warn!("fx: sidebar show: {e}");
            return Err(code::INTERNAL);
        }
        let _ = plan.was_showing();
        Ok(())
    }

    pub(crate) fn fx_sidebar(&self, player: PlayerId, owner: &str, bytes: &[u8]) -> u32 {
        if let Err(c) = check_owner(owner) {
            return c;
        }
        let obj = match spec::object(bytes) {
            Ok(o) => o,
            Err(c) => return c,
        };
        if let Ok(Some(true)) = spec::opt_bool(&obj, "clear") {
            return self.fx_clear_sidebar(player, owner);
        }
        let title_value = match spec::opt_component(&obj, "title") {
            Ok(v) => v.unwrap_or_else(|| Value::String(String::new())),
            Err(c) => return c,
        };
        let lines_values = match obj.get("lines") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(a)) => a.clone(),
            Some(_) => return code::BAD_SPEC,
        };
        if lines_values.len() > MAX_SIDEBAR_LINES {
            return code::LIMIT;
        }
        if lines_values.iter().any(|v| !spec::valid_component(v)) {
            return code::BAD_SPEC;
        }
        let title = canonical_text(&title_value);
        let lines: Vec<String> = lines_values.iter().map(canonical_text).collect();
        let mut fx = lock(&self.fx);
        let entry = fx.players.entry(player).or_default();
        if let Some(shown) = &entry.sidebar
            && shown.owner == owner
            && shown.title == title
            && shown.lines == lines
        {
            return code::UNCHANGED;
        }
        let (board, new_board) = match entry.board {
            Some(b) => (b, false),
            None => match raw::client::board_create() {
                Ok(b) => {
                    entry.board = Some(b);
                    (b, true)
                }
                Err(e) => {
                    soulshale_plugin::warn!("fx: sidebar board: {e}");
                    return code::INTERNAL;
                }
            },
        };
        let reset_from = if new_board { 0 } else { entry.board_lines };
        let was_showing = entry.sidebar.is_some();
        let plan = SidebarPlan {
            board,
            title: text_of(&title),
            lines: lines.iter().map(|l| text_of(l)).collect(),
            reset_from: reset_from.max(lines.len()),
            was_showing,
            new_board,
        };
        match self.apply_sidebar(player, plan) {
            Ok(()) => {
                let entry = fx.players.entry(player).or_default();
                entry.board_lines = lines.len();
                entry.sidebar = Some(SidebarShown {
                    owner: owner.to_owned(),
                    title,
                    lines,
                });
                code::OK
            }
            Err(c) => c,
        }
    }

    fn fx_clear_sidebar(&self, player: PlayerId, owner: &str) -> u32 {
        let mut fx = lock(&self.fx);
        let Some(entry) = fx.players.get_mut(&player) else {
            return code::UNCHANGED;
        };
        let Some(shown) = &entry.sidebar else {
            return code::UNCHANGED;
        };
        if shown.owner != owner {
            return code::NOT_OWNER;
        }
        let result = raw::client::board_show(player.uuid(), 0);
        if let Err(e) = result {
            soulshale_plugin::warn!("fx: sidebar restore: {e}");
            return code::INTERNAL;
        }
        entry.sidebar = None;
        code::OK
    }

    // -----------------------------------------------------------------------------------------
    // Tab list

    pub(crate) fn fx_tab(&self, player: PlayerId, owner: &str, bytes: &[u8]) -> u32 {
        if let Err(c) = check_owner(owner) {
            return c;
        }
        let obj = match spec::object(bytes) {
            Ok(o) => o,
            Err(c) => return c,
        };
        let mut fx = lock(&self.fx);
        let entry = fx.players.entry(player).or_default();
        if let Ok(Some(true)) = spec::opt_bool(&obj, "clear") {
            let Some(shown) = &entry.tab else {
                return code::UNCHANGED;
            };
            if shown.owner != owner {
                return code::NOT_OWNER;
            }
            let empty = Text::plain("");
            let result = host_code(Player::new(player.uuid()).tab_list(&empty, &empty));
            if result == code::OK {
                entry.tab = None;
            }
            return result;
        }
        let header = match spec::opt_component(&obj, "header") {
            Ok(v) => v.unwrap_or_else(|| Value::String(String::new())),
            Err(c) => return c,
        };
        let footer = match spec::opt_component(&obj, "footer") {
            Ok(v) => v.unwrap_or_else(|| Value::String(String::new())),
            Err(c) => return c,
        };
        let (h, f) = (canonical_text(&header), canonical_text(&footer));
        if let Some(shown) = &entry.tab
            && shown.owner == owner
            && shown.header == h
            && shown.footer == f
        {
            return code::UNCHANGED;
        }
        let (ht, ft) = (text_from_value(&header), text_from_value(&footer));
        let result = host_code(Player::new(player.uuid()).tab_list(&ht, &ft));
        if result == code::OK {
            entry.tab = Some(TabShown {
                owner: owner.to_owned(),
                header: h,
                footer: f,
            });
        }
        result
    }

    // -----------------------------------------------------------------------------------------
    // Clearing and lifecycle

    pub(crate) fn fx_clear(&self, player: PlayerId, owner: &str) -> u32 {
        if let Err(c) = check_owner(owner) {
            return c;
        }
        let mut changed = false;
        let send = {
            let mut fx = lock(&self.fx);
            let Some(entry) = fx.players.get_mut(&player) else {
                return code::UNCHANGED;
            };
            let mut send = None;
            if entry.actionbars.remove(owner).is_some() {
                changed = true;
                let now = current_actionbar(entry);
                if now != entry.shown_actionbar {
                    entry.shown_actionbar = now.clone();
                    send = Some(now);
                }
            }
            send
        };
        if let Some(now) = send {
            send_actionbar(player, now.as_deref());
        }
        if self.fx_clear_sidebar(player, owner) == code::OK {
            changed = true;
        }
        {
            let mut fx = lock(&self.fx);
            if let Some(entry) = fx.players.get_mut(&player)
                && entry.tab.as_ref().is_some_and(|t| t.owner == owner)
            {
                let empty = Text::plain("");
                let _ = Player::new(player.uuid()).tab_list(&empty, &empty);
                entry.tab = None;
                changed = true;
            }
        }
        if changed { code::OK } else { code::UNCHANGED }
    }

    /// Called once per tick: expires action bars with a TTL and sends the fallback.
    pub(crate) fn fx_tick(&self) {
        let sends: Vec<(PlayerId, Option<String>)> = {
            let mut fx = lock(&self.fx);
            fx.ticks = fx.ticks.wrapping_add(1);
            let ticks = fx.ticks;
            let mut sends = Vec::new();
            for (player, entry) in fx.players.iter_mut() {
                let before = entry.actionbars.len();
                entry
                    .actionbars
                    .retain(|_, e| e.expires.is_none_or(|at| ticks < at));
                if entry.actionbars.len() != before {
                    let now = current_actionbar(entry);
                    if now != entry.shown_actionbar {
                        entry.shown_actionbar = now.clone();
                        sends.push((*player, now));
                    }
                }
            }
            sends
        };
        for (player, now) in sends {
            send_actionbar(player, now.as_deref());
        }
    }

    /// Drops a player's FX state when it leaves; releases its private board.
    pub(crate) fn fx_on_leave(&self, player: PlayerId) {
        let board = {
            let mut fx = lock(&self.fx);
            fx.players.remove(&player).and_then(|p| p.board)
        };
        if let Some(board) = board {
            let _ = raw::client::board_release(board);
        }
    }

    /// Drops every player's FX state (disable); releases boards and clears visible widgets.
    pub(crate) fn fx_reset(&self) {
        let removed: Vec<(PlayerId, FxPlayer)> = {
            let mut fx = lock(&self.fx);
            fx.players.drain().collect()
        };
        for (player, entry) in removed {
            if let Some(board) = entry.board {
                let _ = raw::client::board_release(board);
            }
            if entry.shown_actionbar.is_some() {
                send_actionbar(player, None);
            }
            if let Some(tab) = entry.tab {
                let _ = tab;
                let empty = Text::plain("");
                let _ = Player::new(player.uuid()).tab_list(&empty, &empty);
            }
        }
    }

    /// One line per player for `/ui debug`.
    pub(crate) fn fx_debug(&self, player: PlayerId) -> String {
        let fx = lock(&self.fx);
        let Some(entry) = fx.players.get(&player) else {
            return "fx: nothing shown".to_owned();
        };
        let ab = match (&entry.shown_actionbar, current_actionbar(entry)) {
            (Some(_), Some(text)) => {
                let owner = entry
                    .actionbars
                    .iter()
                    .filter(|(_, e)| e.text == text)
                    .max_by_key(|(_, e)| (e.priority, e.seq))
                    .map(|(o, e)| format!("{o} (priority {})", e.priority))
                    .unwrap_or_default();
                format!("actionbar={owner}")
            }
            _ => "actionbar=-".to_owned(),
        };
        let sidebar = match &entry.sidebar {
            Some(s) => format!("sidebar={} ({} lines)", s.owner, s.lines.len()),
            None => "sidebar=-".to_owned(),
        };
        let tab = match &entry.tab {
            Some(t) => format!("tab={}", t.owner),
            None => "tab=-".to_owned(),
        };
        format!("fx: {ab}, {sidebar}, {tab}")
    }
}

fn host_code(result: Result<()>) -> u32 {
    match result {
        Ok(()) => code::OK,
        Err(e) => {
            soulshale_plugin::debug!("fx: host call: {e}");
            code::INTERNAL
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;
    use crate::testutil::test_shared;

    fn shared() -> std::sync::Arc<super::super::Shared> {
        test_shared(Settings::parse(|_| None, |_| None, |_| None))
    }

    fn current(sh: &super::super::Shared, player: PlayerId) -> Option<String> {
        lock(&sh.fx)
            .players
            .get(&player)
            .and_then(|p| p.shown_actionbar.clone())
    }

    #[test]
    fn actionbar_arbitration_priority_and_ttl() {
        let sh = shared();
        let p = PlayerId(1, 1);
        // No host: sends fail quietly, the state is what we assert.
        assert_eq!(sh.fx_actionbar(p, "a", br#"{"text":"from a"}"#), code::OK);
        assert_eq!(current(&sh, p).unwrap(), "\"from a\"");
        assert_eq!(
            sh.fx_actionbar(p, "a", br#"{"text":"from a"}"#),
            code::UNCHANGED
        );
        // Same priority: the latest set wins.
        assert_eq!(sh.fx_actionbar(p, "b", br#"{"text":"from b"}"#), code::OK);
        assert_eq!(current(&sh, p).unwrap(), "\"from b\"");
        // Higher priority wins even when set before.
        assert_eq!(
            sh.fx_actionbar(p, "a", br#"{"text":"important","priority":5}"#),
            code::OK
        );
        assert_eq!(current(&sh, p).unwrap(), "\"important\"");
        // A JSON component object keeps its canonical JSON (keys sorted by serde_json).
        assert_eq!(
            sh.fx_actionbar(
                p,
                "b",
                br#"{"text":{"text":"gold","color":"gold"},"priority":9}"#
            ),
            code::OK
        );
        assert_eq!(
            current(&sh, p).unwrap(),
            r#"{"color":"gold","text":"gold"}"#
        );
        // Clearing the top entry falls back to the next one.
        assert_eq!(sh.fx_actionbar(p, "b", br#"{"clear":true}"#), code::OK);
        assert_eq!(current(&sh, p).unwrap(), "\"important\"");
        assert_eq!(
            sh.fx_actionbar(p, "b", br#"{"clear":true}"#),
            code::UNCHANGED
        );
        // TTL: an entry with ttl_ticks = 2 is shown, then expires and the fallback returns.
        assert_eq!(
            sh.fx_actionbar(p, "b", br#"{"text":"short","priority":20,"ttl_ticks":2}"#),
            code::OK
        );
        assert_eq!(current(&sh, p).unwrap(), "\"short\"");
        sh.fx_tick();
        assert_eq!(current(&sh, p).unwrap(), "\"short\"");
        sh.fx_tick();
        assert_eq!(current(&sh, p).unwrap(), "\"important\"");
        // fx_clear removes only the owner's entries.
        assert_eq!(sh.fx_clear(p, "a"), code::OK);
        assert_eq!(current(&sh, p), None);
        assert_eq!(sh.fx_clear(p, "a"), code::UNCHANGED);
        // Empty text clears the entry.
        assert_eq!(sh.fx_actionbar(p, "a", br#"{"text":"x"}"#), code::OK);
        assert_eq!(sh.fx_actionbar(p, "a", br#"{"text":""}"#), code::OK);
        assert_eq!(current(&sh, p), None);
        // The HUD fallback uses the built-in owner at priority 0 and the fx entry overrides it.
        sh.fx_hud_fallback_actionbar(p, Some("\"fallback\"".into()));
        assert_eq!(current(&sh, p).unwrap(), "\"fallback\"");
        assert_eq!(
            sh.fx_actionbar(p, "a", br#"{"text":"explicit","priority":1}"#),
            code::OK
        );
        assert_eq!(current(&sh, p).unwrap(), "\"explicit\"");
        sh.fx_hud_fallback_actionbar(p, None);
        assert_eq!(current(&sh, p).unwrap(), "\"explicit\"");
        assert_eq!(sh.fx_actionbar(p, "a", br#"{"clear":true}"#), code::OK);
        assert_eq!(current(&sh, p), None);
        sh.fx_on_leave(p);
        assert!(!lock(&sh.fx).players.contains_key(&p));
    }

    #[test]
    fn fx_specs_validate() {
        let sh = shared();
        let p = PlayerId(2, 2);
        assert_eq!(sh.fx_actionbar(p, "Bad", b"{}"), code::INVALID);
        assert_eq!(sh.fx_actionbar(p, "soulshale-ui", b"{}"), code::NOT_OWNER);
        assert_eq!(sh.fx_actionbar(p, "a", b"no json"), code::BAD_JSON);
        assert_eq!(sh.fx_actionbar(p, "a", br#"{}"#), code::BAD_SPEC);
        assert_eq!(
            sh.fx_actionbar(p, "a", br#"{"text":"x","ttl_ticks":999999}"#),
            code::BAD_SPEC
        );
        assert_eq!(
            sh.fx_actionbar(p, "a", br#"{"text":"x","priority":"high"}"#),
            code::BAD_SPEC
        );
        assert_eq!(sh.fx_title(p, "a", br#"{}"#), code::BAD_SPEC);
        assert_eq!(
            sh.fx_title(p, "a", br#"{"title":"x","stay":-1}"#),
            code::BAD_SPEC
        );
        assert_eq!(
            sh.fx_title(p, "a", br#"{"title":"x","stay":99999}"#),
            code::BAD_SPEC
        );
        assert_eq!(sh.fx_sound(p, "a", br#"{}"#), code::BAD_SPEC);
        assert_eq!(
            sh.fx_sound(p, "a", br#"{"id":"x","source":"nowhere"}"#),
            code::BAD_SPEC
        );
        assert_eq!(
            sh.fx_sound(p, "a", br#"{"id":"x","volume":100}"#),
            code::BAD_SPEC
        );
        assert_eq!(
            sh.fx_sound(p, "a", br#"{"id":"x","pitch":9}"#),
            code::BAD_SPEC
        );
        assert_eq!(
            sh.fx_sound(p, "a", br#"{"id":"x","pos":[1,2]}"#),
            code::BAD_SPEC
        );
        assert_eq!(sh.fx_particle(p, "a", br#"{}"#), code::BAD_SPEC);
        assert_eq!(
            sh.fx_particle(p, "a", br#"{"id":"x","count":-1}"#),
            code::BAD_SPEC
        );
        assert_eq!(
            sh.fx_particle(p, "a", br#"{"id":"x","dx":50}"#),
            code::BAD_SPEC
        );
        assert_eq!(sh.fx_toast(p, "a", br#"{}"#), code::BAD_SPEC);
        assert_eq!(
            sh.fx_toast(p, "a", br#"{"title":"x","style":"nope"}"#),
            code::BAD_SPEC
        );
        assert_eq!(sh.fx_sidebar(p, "a", br#"{"lines":"x"}"#), code::BAD_SPEC);
        let sixteen: Vec<&str> = vec!["\"line\""; 16];
        let over = format!(r#"{{"title":"t","lines":[{}]}}"#, sixteen.join(","));
        assert_eq!(sh.fx_sidebar(p, "a", over.as_bytes()), code::LIMIT);
        assert_eq!(sh.fx_tab(p, "a", br#"{"clear":true}"#), code::UNCHANGED);
        assert_eq!(sh.fx_clear(p, "a"), code::UNCHANGED);
        assert_eq!(sh.fx_clear(p, "Bad"), code::INVALID);
        // A toast in action bar style goes through the action bar slot and needs no host call.
        assert_eq!(
            sh.fx_toast(
                p,
                "a",
                br#"{"title":"Saved","subtitle":"ok","style":"actionbar"}"#
            ),
            code::OK
        );
        assert!(current(&sh, p).is_some());
    }
}
