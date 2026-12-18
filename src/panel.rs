//! Each player's HUD: the lines plugins set under their keys, carried by boss bars that only that
//! player sees. Boss bars are drawn in the order they were shown, so a player's bars are made in
//! row order and kept until it has no lines left.

use soulshale_plugin::abi;
use soulshale_plugin::prelude::*;
use soulshale_plugin::raw::bossbars;

use crate::{Shared, lock};

/// A player's HUD.
#[derive(Debug, Default)]
pub struct Panel {
    /// Rows (JSON text) by key, in the order the keys were first used.
    keys: Vec<(String, Vec<String>)>,
    /// The names its boss bars show now, one bar per row.
    shown: Vec<String>,
}

/// The boss bar of a player's row; the plugin's id is its namespace.
fn bar(player: Uuid, row: usize) -> String {
    format!("{:016x}{:016x}-{row}", player.hi, player.lo)
}

impl Shared {
    /// Replaces a key's lines (a JSON array of text components) on a player's HUD.
    pub(crate) fn set_lines(&self, player: Uuid, key: &str, lines: &str) {
        let lines: Vec<serde_json::Value> = match serde_json::from_str(lines) {
            Ok(lines) => lines,
            Err(e) => {
                soulshale_plugin::warn!("HUD lines of {key} are not a JSON array: {e}");
                return;
            }
        };
        let rows: Vec<String> = {
            let files = lock(&self.files);
            let mut glyphs = lock(&self.glyphs);
            let width = self.settings.width as f32;
            let rows: Vec<String> = lines
                .iter()
                .flat_map(|line| glyphs.rows(&files, line, width))
                .collect();
            // The newest lines, when they don't all fit.
            let skip = rows.len().saturating_sub(self.settings.rows);
            rows.into_iter().skip(skip).collect()
        };
        let mut panels = lock(&self.panels);
        let panel = panels.entry((player.hi, player.lo)).or_default();
        match panel.keys.iter_mut().find(|(k, _)| k == key) {
            Some((_, old)) => *old = rows,
            None => panel.keys.push((key.to_owned(), rows)),
        }
        self.render(player, panel);
    }

    /// Shows a player's rows, if it loaded the pack that hides the bars and moves the text.
    pub(crate) fn render(&self, player: Uuid, panel: &mut Panel) {
        let loaded = lock(&self.loaded).contains(&(player.hi, player.lo));
        let rows: Vec<&String> = if loaded {
            panel
                .keys
                .iter()
                .flat_map(|(_, rows)| rows)
                .take(self.settings.rows)
                .collect()
        } else {
            Vec::new()
        };
        if rows.is_empty() {
            for row in 0..panel.shown.len() {
                let _ = bossbars::remove(&bar(player, row));
            }
            panel.shown.clear();
            return;
        }
        for row in panel.shown.len()..rows.len() {
            let key = bar(player, row);
            let state = abi::bossbars::BossBarState {
                size: abi::size_of::<abi::bossbars::BossBarState>(),
                value: 0,
                max: 1,
                color: abi::bossbars::bossbar_color::WHITE,
                style: abi::bossbars::bossbar_style::PROGRESS,
                visible: 1,
            };
            let made = bossbars::create(&key, &Text::plain(""))
                .and_then(|()| bossbars::set(&key, &state))
                .and_then(|()| bossbars::show(&key, player, true));
            if let Err(e) = made {
                soulshale_plugin::warn!("HUD boss bar: {e}");
                return;
            }
            panel.shown.push(String::new());
        }
        for (row, shown) in panel.shown.iter_mut().enumerate() {
            let name = rows.get(row).map_or("", |r| r.as_str());
            if shown != name {
                let text = if name.is_empty() {
                    Text::plain("")
                } else {
                    Text::json(name)
                };
                let _ = bossbars::set_name(&bar(player, row), &text);
                name.clone_into(shown);
            }
        }
    }

    /// Removes a player's HUD, when it leaves.
    pub(crate) fn drop_panel(&self, player: Uuid) {
        if let Some(mut panel) = lock(&self.panels).remove(&(player.hi, player.lo)) {
            panel.keys.clear();
            self.render(player, &mut panel);
        }
    }

    /// Removes every HUD boss bar, also those a crash left in the world.
    pub(crate) fn remove_bars(&self) {
        let mut keys = Vec::new();
        let _ = bossbars::list(&mut |key: &abi::Str| {
            // SAFETY: the host lends the string for the call.
            let key = unsafe { std::slice::from_raw_parts(key.ptr, key.len) };
            if let Ok(key) = std::str::from_utf8(key)
                && key.starts_with("soulshale-hud:")
            {
                keys.push(key.to_owned());
            }
        });
        for key in keys {
            let _ = bossbars::remove(&key);
        }
        lock(&self.panels).clear();
    }
}
