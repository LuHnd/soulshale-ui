//! `/hud`: the player's personal HUD switch, pack status and re-offering the pack.

use soulshale_plugin::Concurrent;
use soulshale_plugin::Invocation;
use soulshale_plugin::prelude::*;

use crate::PlayerId;
use crate::Plugin;
use crate::abi::{code, pack_state};

fn reply(inv: &Invocation<'_>, message: impl Into<String>) -> Result<()> {
    inv.reply(&Text::plain(message.into()))
}

fn set_enabled(
    plugin: &Plugin,
    player: PlayerId,
    enabled: bool,
    inv: &Invocation<'_>,
) -> Result<i32> {
    match plugin.shared.hud_set_enabled(player, enabled) {
        code::OK => reply(
            inv,
            if enabled {
                "HUD enabled"
            } else {
                "HUD disabled"
            },
        )?,
        code::UNCHANGED => reply(
            inv,
            if enabled {
                "HUD is already enabled"
            } else {
                "HUD is already disabled"
            },
        )?,
        code::DISABLED => reply(inv, "HUD is not running")?,
        c => reply(inv, format!("HUD switch failed ({c})"))?,
    }
    Ok(1)
}

pub(crate) fn hud_command() -> Command<Plugin, Concurrent> {
    Command::<Plugin, Concurrent>::literal("hud")
        .requires("soulshale-ui.use")
        .executes(|plugin, _ctx, inv| {
            let player = PlayerId::from(inv.player()?.uuid());
            let enabled = !plugin.shared.hud_enabled(player);
            set_enabled(plugin, player, enabled, inv)
        })
        .then(
            Command::<Plugin, Concurrent>::literal("toggle").executes(|plugin, _ctx, inv| {
                let player = PlayerId::from(inv.player()?.uuid());
                let enabled = !plugin.shared.hud_enabled(player);
                set_enabled(plugin, player, enabled, inv)
            }),
        )
        .then(
            Command::<Plugin, Concurrent>::literal("on").executes(|plugin, _ctx, inv| {
                let player = PlayerId::from(inv.player()?.uuid());
                set_enabled(plugin, player, true, inv)
            }),
        )
        .then(
            Command::<Plugin, Concurrent>::literal("off").executes(|plugin, _ctx, inv| {
                let player = PlayerId::from(inv.player()?.uuid());
                set_enabled(plugin, player, false, inv)
            }),
        )
        .then(
            Command::<Plugin, Concurrent>::literal("status").executes(|plugin, _ctx, inv| {
                let player = PlayerId::from(inv.player()?.uuid());
                let shared = &plugin.shared;
                let state = pack_state::name(shared.hud_pack_state(player));
                let enabled = shared.hud_enabled(player);
                let (occupied, total) = shared.hud_row_counts(player);
                reply(
                    inv,
                    format!(
                        "HUD: {}; pack: {state}; rows: {occupied}/{total}",
                        if enabled { "on" } else { "off" }
                    ),
                )?;
                Ok(1)
            }),
        )
        .then(
            Command::<Plugin, Concurrent>::literal("pack").executes(|plugin, _ctx, inv| {
                let player = PlayerId::from(inv.player()?.uuid());
                let shared = &plugin.shared;
                if !shared.pack_enabled() {
                    reply(inv, "Resource pack is disabled (port = 0)")?;
                } else if shared.current_pack().is_none() {
                    reply(inv, "Resource pack is still being built")?;
                } else {
                    shared.queue_push(player);
                    reply(inv, "Offering the resource pack again")?;
                }
                Ok(1)
            }),
        )
}

/// `/ui` and `/ui debug`: what the UI core holds for the player right now.
pub(crate) fn ui_command() -> Command<Plugin, Concurrent> {
    Command::<Plugin, Concurrent>::literal("ui")
        .requires("soulshale-ui.use")
        .executes(|_plugin, _ctx, inv| {
            reply(
                inv,
                "UI core services: pack, hud, icons, fx, menu, map (find_service names soulshale-ui-*). Use /ui debug",
            )?;
            Ok(1)
        })
        .then(
            Command::<Plugin, Concurrent>::literal("debug").executes(|plugin, _ctx, inv| {
                let player = PlayerId::from(inv.player()?.uuid());
                let shared = &plugin.shared;
                let state = pack_state::name(shared.hud_pack_state(player));
                let enabled = shared.hud_enabled(player);
                let (occupied, total) = shared.hud_row_counts(player);
                let widgets = crate::lock(&shared.hud)
                    .players
                    .get(&player)
                    .map_or(0, |p| p.widgets.len());
                let fx = shared.fx_debug(player);
                let menu = shared.menu_debug(player);
                let maps = shared.map_debug();
                reply(
                    inv,
                    format!(
                        "UI debug: pack={state}; hud={}; rows={occupied}/{total}; widgets={widgets}\n{fx}\n{menu}\n{maps}",
                        if enabled { "on" } else { "off" },
                    ),
                )?;
                Ok(1)
            }),
        )
}
