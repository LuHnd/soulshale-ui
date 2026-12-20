//! `soulshale-ui-hud`: widgets per player, priorities, quotas, the pack state machine, the
//! fallback for players without the pack and the per-tick flush that talks to the host.

pub mod render;
pub mod spec;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use soulshale_plugin::abi;
use soulshale_plugin::prelude::*;

use crate::abi::{code, pack_state};
use crate::events::OutEvent;
use crate::lock;
use spec::Fallback;
use spec::WidgetSpec;

use render::{Kind, WidgetSnap};

/// One widget of a player.
#[derive(Clone)]
pub struct Widget {
    pub spec: Arc<WidgetSpec>,
}

/// A chat fallback message already sent for a widget: its content hash and the time it went out.
#[derive(Clone, Copy, Debug)]
pub struct ChatSent {
    pub sig: u64,
    pub at: Instant,
}

/// Everything the HUD keeps for one online player.
pub struct PlayerHud {
    /// Widgets by `(owner, key)`.
    pub widgets: BTreeMap<(String, String), Widget>,
    /// The player's pack state (`pack_state::*`).
    pub pack_state: u32,
    /// The names the player's boss bars show now, one bar per row.
    pub shown: Vec<String>,
    /// Bumped on every change that needs another render.
    pub version: u64,
    pub dirty: bool,
    /// The pack generation the last flush laid out with.
    pub rendered_files_gen: u64,
    /// The last chat fallback message per chat widget.
    pub chat_sent: HashMap<(String, String), ChatSent>,
    /// When a throttled chat fallback may be sent again.
    pub retry_at: Option<Instant>,
}

impl PlayerHud {
    pub fn new() -> PlayerHud {
        PlayerHud {
            widgets: BTreeMap::new(),
            pack_state: pack_state::NONE,
            shown: Vec::new(),
            version: 1,
            dirty: true,
            rendered_files_gen: 0,
            chat_sent: HashMap::new(),
            retry_at: None,
        }
    }

    fn bump(&mut self) {
        self.version = self.version.wrapping_add(1);
        self.dirty = true;
    }
}

impl Default for PlayerHud {
    fn default() -> Self {
        PlayerHud::new()
    }
}

/// All players' HUD state and the personal switches (kept until the server restarts).
#[derive(Default)]
pub struct HudState {
    pub players: HashMap<crate::PlayerId, PlayerHud>,
    /// Players who turned their HUD off (`/hud off`).
    pub disabled: HashSet<crate::PlayerId>,
}

struct Snapshot {
    version: u64,
    enabled: bool,
    pack_state: u32,
    widgets: Vec<WidgetSnap>,
    shown: Vec<String>,
    chat: HashMap<(String, String), ChatSent>,
}

fn widget_snaps(player: &PlayerHud) -> Vec<WidgetSnap> {
    player
        .widgets
        .iter()
        .map(|((owner, key), widget)| {
            let spec = &widget.spec;
            WidgetSnap {
                owner: owner.clone(),
                key: key.clone(),
                visible: spec.visible,
                priority: spec.priority,
                order: spec.order,
                max_rows: spec.max_rows,
                fallback: spec.fallback,
                trim: spec.trim,
                kind: Kind::Lines(Arc::clone(&widget.spec)),
            }
        })
        .collect()
}

/// The host a player connected to, from its handshake's `host:port`; Forge and BungeeCord
/// append data after a NUL.
pub(crate) fn handshake_host(virtual_host: &str) -> &str {
    let host = virtual_host.split('\0').next().unwrap_or_default();
    host.rsplit_once(':').map_or(host, |(host, _)| host)
}

impl super::Shared {
    // -----------------------------------------------------------------------------------------
    // Service `soulshale-ui-hud`

    pub(crate) fn hud_set_widget(
        &self,
        player: crate::PlayerId,
        owner: &str,
        key: &str,
        spec_bytes: &[u8],
    ) -> u32 {
        if let Err(c) = crate::validate::check_owner(owner) {
            soulshale_plugin::warn!("set_widget: bad owner {owner:?} ({c})");
            return c;
        }
        if !crate::validate::valid_key(key) {
            soulshale_plugin::warn!("set_widget: bad key for owner {owner} ({key:?})");
            return code::INVALID;
        }
        let spec = match WidgetSpec::parse(spec_bytes) {
            Ok(spec) => spec,
            Err(c) => {
                soulshale_plugin::warn!("set_widget: bad spec for {owner}/{key} ({c})");
                return c;
            }
        };
        let mut hud = lock(&self.hud);
        let entry = hud.players.entry(player).or_insert_with(PlayerHud::new);
        let id = (owner.to_owned(), key.to_owned());
        if let Some(existing) = entry.widgets.get(&id)
            && existing.spec.canonical == spec.canonical
        {
            return code::UNCHANGED;
        }
        entry.widgets.insert(
            id,
            Widget {
                spec: Arc::new(spec),
            },
        );
        entry.bump();
        code::OK
    }

    pub(crate) fn hud_remove_widget(&self, player: crate::PlayerId, owner: &str, key: &str) -> u32 {
        if let Err(c) = crate::validate::check_owner(owner) {
            return c;
        }
        if !crate::validate::valid_key(key) {
            return code::INVALID;
        }
        let mut hud = lock(&self.hud);
        let Some(entry) = hud.players.get_mut(&player) else {
            return code::NOT_FOUND;
        };
        if entry
            .widgets
            .remove(&(owner.to_owned(), key.to_owned()))
            .is_none()
        {
            return code::NOT_FOUND;
        }
        entry.bump();
        code::OK
    }

    pub(crate) fn hud_set_visible(
        &self,
        player: crate::PlayerId,
        owner: &str,
        key: &str,
        visible: u32,
    ) -> u32 {
        if let Err(c) = crate::validate::check_owner(owner) {
            return c;
        }
        if !crate::validate::valid_key(key) {
            return code::INVALID;
        }
        let visible = visible != 0;
        let mut hud = lock(&self.hud);
        let Some(entry) = hud.players.get_mut(&player) else {
            return code::NOT_FOUND;
        };
        let Some(widget) = entry.widgets.get_mut(&(owner.to_owned(), key.to_owned())) else {
            return code::NOT_FOUND;
        };
        if widget.spec.visible == visible {
            return code::UNCHANGED;
        }
        widget.spec = Arc::new(widget.spec.with_visible(visible));
        entry.bump();
        code::OK
    }

    pub(crate) fn hud_clear_owner(&self, player: crate::PlayerId, owner: &str) -> u32 {
        if let Err(c) = crate::validate::check_owner(owner) {
            return c;
        }
        let mut hud = lock(&self.hud);
        let Some(entry) = hud.players.get_mut(&player) else {
            return code::UNCHANGED;
        };
        let before = entry.widgets.len();
        entry.widgets.retain(|(o, _), _| o != owner);
        if entry.widgets.len() == before {
            return code::UNCHANGED;
        }
        entry.bump();
        code::OK
    }

    /// Measures a JSON array of text components; `width == 0` uses the configured width.
    ///
    /// # Safety
    ///
    /// `out` is null or points to a writable [`crate::abi::Measure`].
    pub(crate) unsafe fn hud_measure(
        &self,
        lines_bytes: &[u8],
        width: u32,
        out: *mut crate::abi::Measure,
    ) -> u32 {
        if out.is_null() {
            return code::INVALID;
        }
        if lines_bytes.len() > spec::MAX_SPEC_BYTES {
            return code::LIMIT;
        }
        let value: serde_json::Value = match serde_json::from_slice(lines_bytes) {
            Ok(v) => v,
            Err(_) => return code::BAD_JSON,
        };
        let serde_json::Value::Array(lines) = value else {
            return code::BAD_JSON;
        };
        if lines.len() > spec::MAX_MEASURE_LINES {
            return code::LIMIT;
        }
        let width = if width == 0 {
            self.settings.width
        } else {
            width.clamp(50, 1000)
        };
        let (rows, widest) = {
            let files = self.files.read().unwrap_or_else(|e| e.into_inner());
            let mut glyphs = lock(&self.glyphs);
            glyphs.sync(files.generation.load(Ordering::Acquire));
            let mut rows = 0u32;
            let mut widest = 0u32;
            for line in &lines {
                for row in glyphs.rows_plain(&files.map, line, width as f32) {
                    rows = rows.saturating_add(1);
                    widest = widest.max(row.width);
                }
            }
            (rows, widest)
        };
        let height = rows.saturating_mul(self.settings.line.max(0) as u32);
        // SAFETY: `out` is non-null and writable per the caller contract.
        unsafe {
            *out = crate::abi::Measure {
                rows,
                widest_px: widest,
                height_px: height,
            };
        }
        code::OK
    }

    pub(crate) fn hud_pack_state(&self, player: crate::PlayerId) -> u32 {
        let hud = lock(&self.hud);
        hud.players
            .get(&player)
            .map_or(pack_state::NONE, |p| p.pack_state)
    }

    pub(crate) fn hud_set_enabled(&self, player: crate::PlayerId, enabled: bool) -> u32 {
        let mut hud = lock(&self.hud);
        let current = !hud.disabled.contains(&player);
        if current == enabled {
            return code::UNCHANGED;
        }
        if enabled {
            hud.disabled.remove(&player);
        } else {
            hud.disabled.insert(player);
        }
        if let Some(entry) = hud.players.get_mut(&player) {
            entry.bump();
        }
        self.push_event(OutEvent::HudToggled { player, enabled });
        code::OK
    }

    pub(crate) fn hud_enabled(&self, player: crate::PlayerId) -> bool {
        !lock(&self.hud).disabled.contains(&player)
    }

    /// `(occupied, total)` rows of the player as of the last flush.
    pub(crate) fn hud_row_counts(&self, player: crate::PlayerId) -> (usize, usize) {
        let occupied = lock(&self.hud)
            .players
            .get(&player)
            .map_or(0, |p| p.shown.len())
            .min(self.settings.rows);
        (occupied, self.settings.rows)
    }

    // -----------------------------------------------------------------------------------------
    // Pack state machine

    /// Sets the player's pack state, bumping the render and queuing the event on a change.
    fn set_pack_state(&self, player: crate::PlayerId, new_state: u32) -> bool {
        let mut hud = lock(&self.hud);
        let entry = hud.players.entry(player).or_insert_with(PlayerHud::new);
        if entry.pack_state == new_state {
            return false;
        }
        entry.pack_state = new_state;
        entry.bump();
        self.push_event(OutEvent::PackState {
            player,
            state: new_state,
        });
        true
    }

    /// Called after the pack was offered to the player: `NONE`/`FAILED`/`DECLINED`/`DISCARDED`
    /// become `PENDING`; `LOADED` and `PENDING` stay.
    pub(crate) fn on_pack_pushed(&self, player: crate::PlayerId) {
        let current = self.hud_pack_state(player);
        match current {
            pack_state::LOADED | pack_state::PENDING => {}
            _ => {
                self.set_pack_state(player, pack_state::PENDING);
            }
        }
    }

    /// Applies a `PlayerResourcePack` status of our pack.
    pub(crate) fn on_resource_pack(&self, player: crate::PlayerId, status: u32) {
        use soulshale_plugin::abi::events::resource_pack_status as rs;
        let current = self.hud_pack_state(player);
        let new_state = match status {
            rs::SUCCESSFULLY_LOADED => pack_state::LOADED,
            rs::DECLINED => pack_state::DECLINED,
            rs::DISCARDED => pack_state::DISCARDED,
            rs::ACCEPTED | rs::DOWNLOADED => {
                if current == pack_state::LOADED {
                    pack_state::LOADED
                } else {
                    pack_state::PENDING
                }
            }
            rs::FAILED_DOWNLOAD | rs::FAILED_RELOAD | rs::INVALID_URL => pack_state::FAILED,
            _ => {
                if !self.warned_status.swap(true, Ordering::AcqRel) {
                    soulshale_plugin::warn!(
                        "resource pack: unknown client status {status}; treated as failed (further warnings suppressed)"
                    );
                }
                pack_state::FAILED
            }
        };
        self.set_pack_state(player, new_state);
    }

    // -----------------------------------------------------------------------------------------
    // Lifecycle

    pub(crate) fn has_player(&self, player: crate::PlayerId) -> bool {
        lock(&self.hud).players.contains_key(&player)
    }

    /// Adds the player to the queue of players to offer the pack to on a tick.
    pub(crate) fn queue_push(&self, player: crate::PlayerId) {
        let mut push = lock(&self.push);
        if !push.contains(&player) {
            push.push(player);
        }
    }

    pub(crate) fn on_join(&self, player: crate::PlayerId) {
        {
            let mut hud = lock(&self.hud);
            hud.players.insert(player, PlayerHud::new());
        }
        if self.settings.port != 0 {
            self.queue_push(player);
        }
    }

    pub(crate) fn on_leave(&self, player: crate::PlayerId) {
        let removed = lock(&self.hud).players.remove(&player);
        lock(&self.push).retain(|p| *p != player);
        if let Some(entry) = removed {
            let count = entry.shown.len();
            if count > 0 {
                let mut shown = vec![String::new(); count];
                render::remove_bars(player.uuid(), &mut shown);
            }
        }
        self.fx_on_leave(player);
        self.menu_on_leave(player);
    }

    /// After enable: every online player gets a fresh HUD entry and a pack offer.
    pub(crate) fn adopt_online(&self, players: &[Uuid]) {
        for uuid in players {
            let player = crate::PlayerId::from(*uuid);
            {
                let mut hud = lock(&self.hud);
                hud.players.entry(player).or_insert_with(PlayerHud::new);
            }
            if self.settings.port != 0 {
                self.queue_push(player);
            }
        }
    }

    // -----------------------------------------------------------------------------------------
    // Tick: events, pack offers, HUD flush

    pub(crate) fn tick(&self, ctx: &Ctx<'_>) {
        // A tick can still run right as `disable` sets the flag: touch nothing then.
        if self.stopped() {
            return;
        }
        // 1. Fire queued events.
        let events: Vec<OutEvent> = {
            let mut outbox = lock(&self.outbox);
            std::mem::take(&mut *outbox)
        };
        for event in events {
            let kind = event.kind(&self.kinds);
            if kind != 0 {
                let payload = event.payload();
                if let Err(e) = ctx.fire(kind, payload.as_bytes()) {
                    soulshale_plugin::debug!("event fire failed: {e}");
                }
            }
        }
        // 2. After a rebuild: offer the new pack to online players except those who declined.
        if self.broadcast.swap(false, Ordering::AcqRel) {
            if self.pack_enabled() {
                match Player::online() {
                    Ok(players) => {
                        for player in players {
                            let pid = crate::PlayerId::from(player.uuid());
                            let state = lock(&self.hud)
                                .players
                                .get(&pid)
                                .map_or(pack_state::NONE, |p| p.pack_state);
                            if state == pack_state::DECLINED {
                                continue;
                            }
                            {
                                let mut hud = lock(&self.hud);
                                hud.players.entry(pid).or_insert_with(PlayerHud::new);
                            }
                            self.queue_push(pid);
                        }
                    }
                    Err(e) => soulshale_plugin::debug!("online players: {e}"),
                }
            }
        }
        // 3. Offer the pack to queued players.
        let queued: Vec<crate::PlayerId> = {
            let mut push = lock(&self.push);
            std::mem::take(&mut *push)
        };
        if !queued.is_empty() {
            let pack = if self.pack_enabled() {
                self.current_pack()
            } else {
                None
            };
            let mut requeue = Vec::new();
            for player in queued {
                if !self.has_player(player) {
                    continue;
                }
                match &pack {
                    Some(pack) => self.offer_pack(player, pack),
                    None => {
                        if self.pack_enabled() {
                            requeue.push(player);
                        }
                    }
                }
            }
            if !requeue.is_empty() {
                let mut push = lock(&self.push);
                for player in requeue {
                    if !push.contains(&player) {
                        push.push(player);
                    }
                }
            }
        }
        // 4. Flush dirty HUDs.
        self.flush_hud();
        // 5. Expire FX action bars with a TTL and send the next visible entry.
        self.fx_tick();
    }

    fn offer_pack(&self, player: crate::PlayerId, pack: &crate::pack::Pack) {
        let uuid = player.uuid();
        let url = if !self.settings.public_url.is_empty() {
            format!("{}/pack-{}.zip", self.settings.public_url, pack.short())
        } else {
            let mut virtual_host = String::new();
            let _ = Player::new(uuid).client(|info| {
                let offset = std::mem::offset_of!(abi::players::ClientInfo, virtual_host);
                // Servers before ABI 1.8 don't have the field.
                if info.size as usize >= offset + size_of::<abi::Str>() && info.virtual_host.len > 0
                {
                    // SAFETY: the host lends the string for the call.
                    let bytes = unsafe {
                        std::slice::from_raw_parts(info.virtual_host.ptr, info.virtual_host.len)
                    };
                    virtual_host = String::from_utf8_lossy(bytes).into_owned();
                }
            });
            let host = handshake_host(&virtual_host);
            if host.is_empty() {
                if !self.warned_no_host.swap(true, Ordering::AcqRel) {
                    soulshale_plugin::warn!(
                        "resource pack: a player connected without a host name; set public-url to offer the pack (further warnings suppressed)"
                    );
                }
                return;
            }
            format!(
                "http://{host}:{}/pack-{}.zip",
                self.settings.port,
                pack.short()
            )
        };
        let prompt = Text::plain(&self.settings.prompt);
        let spec = abi::players::ResourcePackSpec {
            size: abi::size_of::<abi::players::ResourcePackSpec>(),
            id: crate::pack::build::PACK_ID,
            url: abi::Str::new(&url),
            hash: abi::Str::new(&pack.sha1),
            prompt: prompt.raw(),
            required: u32::from(self.settings.required),
        };
        match soulshale_plugin::raw::players::push_resource_pack(uuid, &spec) {
            Ok(()) => self.on_pack_pushed(player),
            Err(e) => soulshale_plugin::warn!("resource pack: {e}"),
        }
    }

    fn flush_hud(&self) {
        let files_gen = self.files_generation();
        let now = Instant::now();
        let candidates: Vec<crate::PlayerId> = {
            let hud = lock(&self.hud);
            hud.players
                .iter()
                .filter(|(_, p)| {
                    p.dirty
                        || p.rendered_files_gen != files_gen
                        || p.retry_at.is_some_and(|at| now >= at)
                })
                .map(|(id, _)| *id)
                .collect()
        };
        for player in candidates {
            self.flush_player(player);
        }
    }

    fn flush_player(&self, player: crate::PlayerId) {
        let files_gen = self.files_generation();
        let snapshot = {
            let hud = lock(&self.hud);
            let enabled = !hud.disabled.contains(&player);
            let Some(entry) = hud.players.get(&player) else {
                return;
            };
            Snapshot {
                version: entry.version,
                enabled,
                pack_state: entry.pack_state,
                widgets: widget_snaps(entry),
                shown: entry.shown.clone(),
                chat: entry.chat_sent.clone(),
            }
        };
        let uuid = player.uuid();
        let player_obj = Player::new(uuid);
        let mut shown = snapshot.shown;
        let mut chat = snapshot.chat;
        let mut retry_at = None;

        if !snapshot.enabled {
            render::remove_bars(uuid, &mut shown);
            self.fx_hud_fallback_actionbar(player, None);
            chat.clear();
        } else if snapshot.pack_state == pack_state::LOADED {
            let rows = {
                let files = self.files.read().unwrap_or_else(|e| e.into_inner());
                let mut glyphs = lock(&self.glyphs);
                glyphs.sync(files.generation.load(Ordering::Acquire));
                render::layout(
                    &mut glyphs,
                    &files.map,
                    &snapshot.widgets,
                    self.settings.width as f32,
                    self.settings.rows,
                    self.settings.per_owner_rows,
                    false,
                )
                .rows
            };
            render::apply_bars(uuid, &rows, &mut shown);
            self.fx_hud_fallback_actionbar(player, None);
            chat.clear();
        } else {
            render::remove_bars(uuid, &mut shown);
            let layout = {
                let files = self.files.read().unwrap_or_else(|e| e.into_inner());
                let mut glyphs = lock(&self.glyphs);
                glyphs.sync(files.generation.load(Ordering::Acquire));
                render::layout(
                    &mut glyphs,
                    &files.map,
                    &snapshot.widgets,
                    self.settings.width as f32,
                    self.settings.rows,
                    self.settings.per_owner_rows,
                    true,
                )
            };
            // Action bar: the first row of the topmost widget that asked for it. It goes through
            // the FX service's shared action bar slot under the HUD's built-in owner, so an
            // explicit `actionbar` call from a plugin wins over the fallback and the fallback
            // returns when that entry expires or is cleared.
            let desired: Option<String> = layout
                .widgets
                .iter()
                .find(|w| w.fallback == Fallback::Actionbar && !w.rows.is_empty())
                .map(|w| w.rows[0].json.clone());
            self.fx_hud_fallback_actionbar(player, desired);
            // Chat: changed widgets only, at most once a second per widget.
            let now = Instant::now();
            let mut next_chat = HashMap::new();
            for widget in &layout.widgets {
                if widget.fallback != Fallback::Chat || widget.rows.is_empty() {
                    continue;
                }
                let key = (widget.owner.clone(), widget.key.clone());
                let sig = render::rows_signature(&widget.rows);
                let previous = chat.get(&key).copied();
                match previous {
                    Some(sent) if sent.sig == sig => {
                        next_chat.insert(key, sent);
                    }
                    Some(sent) if sent.at.elapsed() < Duration::from_secs(1) => {
                        let due = sent.at + Duration::from_secs(1);
                        retry_at = Some(retry_at.map_or(due, |t: Instant| t.min(due)));
                        next_chat.insert(key, sent);
                    }
                    _ => {
                        for row in &widget.rows {
                            let _ = player_obj.send(Text::json(&row.json));
                        }
                        next_chat.insert(key, ChatSent { sig, at: now });
                    }
                }
            }
            chat = next_chat;
        }

        let mut hud = lock(&self.hud);
        if let Some(entry) = hud.players.get_mut(&player) {
            entry.shown = shown;
            entry.chat_sent = chat;
            entry.rendered_files_gen = files_gen;
            entry.retry_at = retry_at;
            if entry.version != snapshot.version {
                entry.dirty = true;
            } else {
                entry.dirty = false;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::Shared;
    use crate::abi::pack_state;
    use crate::settings::Settings;
    use crate::testutil::test_shared;

    fn shared() -> Arc<Shared> {
        let s = Settings::parse(|_| None, |_| None, |_| None);
        test_shared(Settings { port: 25565, ..s })
    }

    #[test]
    fn hosts() {
        assert_eq!(handshake_host("play.example.com:26759"), "play.example.com");
        assert_eq!(handshake_host("example.com\0FML3\0:25565"), "example.com");
        assert_eq!(handshake_host(""), "");
        assert_eq!(handshake_host("example.com"), "example.com");
    }

    #[test]
    fn widget_lifecycle() {
        let sh = shared();
        let p = crate::PlayerId(1, 2);
        let spec = br#"{"lines":["hello"],"priority":5}"#;
        // The service keeps its own state even before a join event.
        assert_eq!(sh.hud_set_widget(p, "plug", "chat", spec), code::OK);
        assert_eq!(sh.hud_set_widget(p, "plug", "chat", spec), code::UNCHANGED);
        assert_eq!(
            sh.hud_set_widget(p, "plug", "chat", br#"{"lines":["hello"],"priority":6}"#),
            code::OK
        );
        // Bad inputs.
        assert_eq!(sh.hud_set_widget(p, "Bad", "chat", spec), code::INVALID);
        assert_eq!(
            sh.hud_set_widget(p, "soulshale-ui", "x", spec),
            code::NOT_OWNER
        );
        assert_eq!(sh.hud_set_widget(p, "plug", "", spec), code::INVALID);
        assert_eq!(
            sh.hud_set_widget(p, "plug", "chat", b"not json"),
            code::BAD_JSON
        );
        // Visibility.
        assert_eq!(sh.hud_set_visible(p, "plug", "chat", 0), code::OK);
        assert_eq!(sh.hud_set_visible(p, "plug", "chat", 0), code::UNCHANGED);
        assert_eq!(sh.hud_set_visible(p, "plug", "missing", 1), code::NOT_FOUND);
        assert_eq!(
            sh.hud_set_visible(crate::PlayerId(9, 9), "plug", "chat", 1),
            code::NOT_FOUND
        );
        // Removal.
        assert_eq!(sh.hud_remove_widget(p, "plug", "chat"), code::OK);
        assert_eq!(sh.hud_remove_widget(p, "plug", "chat"), code::NOT_FOUND);
        assert_eq!(
            sh.hud_remove_widget(crate::PlayerId(9, 9), "plug", "chat"),
            code::NOT_FOUND
        );
        // clear_owner removes only that owner's widgets.
        assert_eq!(sh.hud_set_widget(p, "plug", "a", spec), code::OK);
        assert_eq!(sh.hud_set_widget(p, "other", "b", spec), code::OK);
        assert_eq!(sh.hud_clear_owner(p, "plug"), code::OK);
        assert_eq!(sh.hud_clear_owner(p, "plug"), code::UNCHANGED);
        let hud = lock(&sh.hud);
        let entry = hud.players.get(&p).unwrap();
        assert!(entry.widgets.keys().all(|(o, _)| o != "plug"));
        assert_eq!(entry.widgets.len(), 1);
    }

    #[test]
    fn pack_state_machine_and_events() {
        use soulshale_plugin::abi::events::resource_pack_status as rs;
        let sh = shared();
        let p = crate::PlayerId(3, 4);
        assert_eq!(sh.hud_pack_state(p), pack_state::NONE);
        sh.on_join(p);
        assert_eq!(sh.hud_pack_state(p), pack_state::NONE);
        sh.on_pack_pushed(p);
        assert_eq!(sh.hud_pack_state(p), pack_state::PENDING);
        // Accepted while pending: still pending.
        sh.on_resource_pack(p, rs::ACCEPTED);
        assert_eq!(sh.hud_pack_state(p), pack_state::PENDING);
        sh.on_resource_pack(p, rs::SUCCESSFULLY_LOADED);
        assert_eq!(sh.hud_pack_state(p), pack_state::LOADED);
        // A background reload keeps the state loaded (the HUD must not flicker).
        sh.on_resource_pack(p, rs::ACCEPTED);
        assert_eq!(sh.hud_pack_state(p), pack_state::LOADED);
        sh.on_resource_pack(p, rs::DECLINED);
        assert_eq!(sh.hud_pack_state(p), pack_state::DECLINED);
        // Offering again after a decline asks the client anew.
        sh.on_pack_pushed(p);
        assert_eq!(sh.hud_pack_state(p), pack_state::PENDING);
        sh.on_resource_pack(p, rs::FAILED_DOWNLOAD);
        assert_eq!(sh.hud_pack_state(p), pack_state::FAILED);
        sh.on_resource_pack(p, rs::DISCARDED);
        assert_eq!(sh.hud_pack_state(p), pack_state::DISCARDED);
        sh.on_resource_pack(p, rs::SUCCESSFULLY_LOADED);
        assert_eq!(sh.hud_pack_state(p), pack_state::LOADED);
        // Leaving drops the state (the personal switch is kept separately).
        sh.on_leave(p);
        assert_eq!(sh.hud_pack_state(p), pack_state::NONE);
        // One event per actual change, in order.
        let states: Vec<OutEvent> = lock(&sh.outbox)
            .iter()
            .filter(|e| matches!(e, OutEvent::PackState { .. }))
            .cloned()
            .collect();
        let expected = [
            pack_state::PENDING,
            pack_state::LOADED,
            pack_state::DECLINED,
            pack_state::PENDING,
            pack_state::FAILED,
            pack_state::DISCARDED,
            pack_state::LOADED,
        ];
        assert_eq!(
            states,
            expected
                .into_iter()
                .map(|state| OutEvent::PackState { player: p, state })
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn measure_wraps_and_reports() {
        let sh = shared();
        let mut m = crate::abi::Measure::default();
        // "aaaa bbbb cccc" at width 55 wraps into 52 and 24 pixels.
        let lines = br#"["aaaa bbbb cccc"]"#;
        assert_eq!(unsafe { sh.hud_measure(lines, 55, &mut m) }, code::OK);
        assert_eq!(m.rows, 2);
        assert_eq!(m.widest_px, 52);
        assert_eq!(m.height_px, 2 * sh.settings.line as u32);
        // Width 0 uses the configured width: the line fits in one row.
        assert_eq!(unsafe { sh.hud_measure(lines, 0, &mut m) }, code::OK);
        assert_eq!(m.rows, 1);
        // 14 glyphs: 12 letters (6 px) and 2 spaces (4 px).
        assert_eq!(m.widest_px, 80);
        // Each element of the array is measured on its own.
        assert_eq!(
            unsafe { sh.hud_measure(br#"["a","b"]"#, 250, &mut m) },
            code::OK
        );
        assert_eq!(m.rows, 2);
        assert_eq!(m.widest_px, 6);
        assert_eq!(m.height_px, 2 * sh.settings.line as u32);
        // Errors.
        assert_eq!(
            unsafe { sh.hud_measure(b"{}", 250, &mut m) },
            code::BAD_JSON
        );
        assert_eq!(
            unsafe { sh.hud_measure(b"not json", 250, &mut m) },
            code::BAD_JSON
        );
        assert_eq!(
            unsafe { sh.hud_measure(lines, 250, std::ptr::null_mut()) },
            code::INVALID
        );
        let over = format!(
            "[{}]",
            (0..4097).map(|_| "\"x\"").collect::<Vec<_>>().join(",")
        );
        assert_eq!(
            unsafe { sh.hud_measure(over.as_bytes(), 250, &mut m) },
            code::LIMIT
        );
    }

    #[test]
    fn hud_switch() {
        let sh = shared();
        let p = crate::PlayerId(7, 8);
        sh.on_join(p);
        assert!(sh.hud_enabled(p));
        assert_eq!(sh.hud_set_enabled(p, false), code::OK);
        assert!(!sh.hud_enabled(p));
        assert_eq!(sh.hud_set_enabled(p, false), code::UNCHANGED);
        assert_eq!(sh.hud_set_enabled(p, true), code::OK);
        assert!(sh.hud_enabled(p));
        // The switch survives leaving and rejoining (kept until the server restarts).
        sh.hud_set_enabled(p, false);
        sh.on_leave(p);
        sh.on_join(p);
        assert!(!sh.hud_enabled(p));
        // Three actual changes, UNCHANGED adds no event.
        let toggles = lock(&sh.outbox)
            .iter()
            .filter(|e| matches!(e, OutEvent::HudToggled { .. }))
            .count();
        assert_eq!(toggles, 3);
    }
}
