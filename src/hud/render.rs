//! Laying out widgets into HUD rows, and showing/removing the boss bars that carry them.

use std::collections::HashMap;
use std::sync::Arc;

use soulshale_plugin::abi;
use soulshale_plugin::prelude::*;
use soulshale_plugin::raw::bossbars;

use crate::hud::spec::{Fallback, Trim, WidgetSpec};
use crate::text::{FileMap, Glyphs, Rendered};

/// What a widget renders from: text components laid out with the pack's glyph metrics.
#[derive(Clone)]
pub enum Kind {
    Lines(Arc<WidgetSpec>),
}

/// A widget's data detached from the HUD lock, for layout without holding it.
#[derive(Clone)]
pub struct WidgetSnap {
    pub owner: String,
    pub key: String,
    pub visible: bool,
    pub priority: i32,
    pub order: i32,
    pub max_rows: u32,
    pub fallback: Fallback,
    pub trim: Trim,
    pub kind: Kind,
}

/// What a widget got into the layout.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WidgetRows {
    pub owner: String,
    pub key: String,
    pub fallback: Fallback,
    pub rows: Vec<Rendered>,
}

/// The result of a layout pass.
#[derive(Clone, Debug, Default)]
pub struct Layout {
    /// The rows for the boss bars, top to bottom (`rows` at most).
    pub rows: Vec<Rendered>,
    /// Rows per widget, in layout order (only widgets that placed at least one row).
    pub widgets: Vec<WidgetRows>,
}

/// Lays widgets out into at most `max_total` rows.
///
/// Order: `priority` descending, `order` ascending, `owner` ascending, `key` ascending. Each
/// widget's lines are wrapped at `width` and cut to `max_rows` (when non-zero). Trim `end`
/// (the default) keeps the first rows and drops the rest; trim `start` keeps the last rows
/// instead. With `per_owner > 0`, an owner gets at most that many rows; its extra rows are
/// skipped and later widgets still fill the remaining space.
///
/// `plain` renders unmarked text (real colours, no negative space) and leaves out widgets
/// without a fallback, for showing without the pack.
pub fn layout(
    glyphs: &mut Glyphs,
    files: &FileMap,
    widgets: &[WidgetSnap],
    width: f32,
    max_total: usize,
    per_owner: usize,
    plain: bool,
) -> Layout {
    let mut order: Vec<&WidgetSnap> = widgets
        .iter()
        .filter(|w| w.visible)
        .filter(|w| !plain || w.fallback != Fallback::None)
        .filter(|w| match &w.kind {
            Kind::Lines(spec) => !spec.lines.is_empty(),
        })
        .collect();
    order.sort_by(|a, b| {
        b.priority
            .cmp(&a.priority)
            .then(a.order.cmp(&b.order))
            .then(a.owner.cmp(&b.owner))
            .then(a.key.cmp(&b.key))
    });

    let mut out = Layout::default();
    let mut owner_rows: HashMap<&str, usize> = HashMap::new();
    'widgets: for w in order {
        if out.rows.len() >= max_total {
            break;
        }
        let mut rows: Vec<Rendered> = match &w.kind {
            Kind::Lines(spec) => {
                let mut rows = Vec::new();
                for line in &spec.lines {
                    if plain {
                        rows.extend(glyphs.rows_plain(files, line, width));
                    } else {
                        rows.extend(glyphs.rows(files, line, width));
                    }
                }
                rows
            }
        };
        if w.max_rows > 0 && rows.len() > w.max_rows as usize {
            trim_rows(&mut rows, w.max_rows as usize, w.trim);
        }
        let used = owner_rows.entry(w.owner.as_str()).or_insert(0);
        let mut room = max_total.saturating_sub(out.rows.len());
        if per_owner > 0 {
            room = room.min(per_owner.saturating_sub(*used));
        }
        if rows.len() > room {
            trim_rows(&mut rows, room, w.trim);
        }
        if !rows.is_empty() {
            *used += rows.len();
            out.rows.extend(rows.iter().cloned());
            out.widgets.push(WidgetRows {
                owner: w.owner.clone(),
                key: w.key.clone(),
                fallback: w.fallback,
                rows,
            });
        }
        if out.rows.len() >= max_total {
            break 'widgets;
        }
    }
    out
}

/// Keeps at most `keep` rows, dropping them from the end or from the start.
fn trim_rows(rows: &mut Vec<Rendered>, keep: usize, trim: Trim) {
    match trim {
        Trim::End => rows.truncate(keep),
        Trim::Start => {
            rows.drain(..rows.len() - keep);
        }
    }
}

/// The boss bar key of a player's row (the plugin's id is the namespace).
pub fn bar_key(player: Uuid, row: usize) -> String {
    format!("{:016x}{:016x}-{row}", player.hi, player.lo)
}

/// Shows `rows` in the player's boss bars, creating or removing bars as needed, and updates
/// `shown` (the bar texts) to what the bars show now. Host calls; call it without locks.
pub fn apply_bars(player: Uuid, rows: &[Rendered], shown: &mut Vec<String>) {
    if rows.is_empty() {
        remove_bars(player, shown);
        return;
    }
    // A shorter layout removes the bars of the rows that no longer exist.
    while shown.len() > rows.len() {
        let row = shown.len() - 1;
        let _ = bossbars::remove(&bar_key(player, row));
        shown.pop();
    }
    for row in shown.len()..rows.len() {
        let key = bar_key(player, row);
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
        shown.push(String::new());
    }
    for (row, current) in shown.iter_mut().enumerate() {
        let name = rows.get(row).map_or("", |r| r.json.as_str());
        if current != name {
            let text = if name.is_empty() {
                Text::plain("")
            } else {
                Text::json(name)
            };
            if let Err(e) = bossbars::set_name(&bar_key(player, row), &text) {
                soulshale_plugin::warn!("HUD boss bar: {e}");
            }
            name.clone_into(current);
        }
    }
}

/// Removes the player's boss bars (all rows in `shown`).
pub fn remove_bars(player: Uuid, shown: &mut Vec<String>) {
    for row in 0..shown.len() {
        let _ = bossbars::remove(&bar_key(player, row));
    }
    shown.clear();
}

/// Removes every boss bar of the plugin, also those a crash left in the world.
pub fn remove_all_bars() {
    let mut keys = Vec::new();
    let _ = bossbars::list(&mut |key: &abi::Str| {
        // SAFETY: the host lends the string for the call.
        let key = unsafe { std::slice::from_raw_parts(key.ptr, key.len) };
        if let Ok(key) = std::str::from_utf8(key)
            && key.starts_with("soulshale-ui:")
        {
            keys.push(key.to_owned());
        }
    });
    for key in keys {
        let _ = bossbars::remove(&key);
    }
}

/// A stable signature of rendered rows, to detect changes for the chat fallback.
pub fn rows_signature(rows: &[Rendered]) -> u64 {
    let mut hasher = crc32fast::Hasher::new();
    for row in rows {
        hasher.update(row.json.as_bytes());
        hasher.update(&[0]);
    }
    ((hasher.finalize() as u64) << 32) | rows.len() as u64
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hud::spec::WidgetSpec;
    use crate::testutil::row_text;
    use serde_json::{Value, json};

    fn lines(texts: &[&str]) -> Vec<Value> {
        texts.iter().map(|t| json!({"text": t})).collect()
    }

    #[allow(clippy::too_many_arguments)]
    fn spec(
        lines_v: Vec<Value>,
        priority: i32,
        order: i32,
        max_rows: u32,
        visible: bool,
        fallback: Fallback,
    ) -> Arc<WidgetSpec> {
        let v = json!({
            "lines": lines_v,
            "priority": priority,
            "order": order,
            "max_rows": max_rows,
            "visible": visible,
            "fallback": fallback.name(),
        });
        Arc::new(WidgetSpec::parse(v.to_string().as_bytes()).expect("valid spec"))
    }

    fn snap(owner: &str, key: &str, s: Arc<WidgetSpec>) -> WidgetSnap {
        WidgetSnap {
            owner: owner.to_owned(),
            key: key.to_owned(),
            visible: s.visible,
            priority: s.priority,
            order: s.order,
            max_rows: s.max_rows,
            fallback: s.fallback,
            trim: s.trim,
            kind: Kind::Lines(s),
        }
    }

    fn texts(rows: &[Rendered]) -> Vec<String> {
        rows.iter().map(|r| row_text(&r.json)).collect()
    }

    #[test]
    fn orders_by_priority_then_fields_and_cuts_rows() {
        let mut g = Glyphs::new();
        let files = FileMap::new();
        let widgets = vec![
            snap(
                "a",
                "k",
                spec(lines(&["a1", "a2", "a3"]), 0, 0, 0, true, Fallback::None),
            ),
            snap(
                "b",
                "k",
                spec(lines(&["b1"]), 0, 0, 0, true, Fallback::None),
            ),
            snap(
                "a",
                "x",
                spec(lines(&["x1"]), 0, 1, 0, true, Fallback::None),
            ),
            snap(
                "c",
                "k",
                spec(lines(&["d1"]), 5, 0, 0, true, Fallback::None),
            ),
        ];
        // priority desc → c; then priority 0, order 0 → owner a, owner b; then order 1 → a/x.
        // Total 5 rows: c's d1, a/k's a1 a2 a3, b/k's b1; a/x is cut by the total limit.
        let l = layout(&mut g, &files, &widgets, 250.0, 5, 0, false);
        assert_eq!(texts(&l.rows), ["d1", "a1", "a2", "a3", "b1"]);
        let placed: Vec<(&str, &str)> = l
            .widgets
            .iter()
            .map(|w| (w.owner.as_str(), w.key.as_str()))
            .collect();
        assert_eq!(placed, [("c", "k"), ("a", "k"), ("b", "k")]);

        // A bigger total lets the order-1 widget in last.
        let l = layout(&mut g, &files, &widgets, 250.0, 6, 0, false);
        assert_eq!(texts(&l.rows), ["d1", "a1", "a2", "a3", "b1", "x1"]);

        // Smaller total: only the top rows stay.
        let l = layout(&mut g, &files, &widgets, 250.0, 2, 0, false);
        assert_eq!(texts(&l.rows), ["d1", "a1"]);

        // Same priority and order: owner, then key.
        let same = vec![
            snap(
                "b",
                "k",
                spec(lines(&["bk"]), 0, 0, 0, true, Fallback::None),
            ),
            snap(
                "a",
                "z",
                spec(lines(&["az"]), 0, 0, 0, true, Fallback::None),
            ),
            snap(
                "a",
                "a",
                spec(lines(&["aa"]), 0, 0, 0, true, Fallback::None),
            ),
        ];
        let l = layout(&mut g, &files, &same, 250.0, 5, 0, false);
        assert_eq!(texts(&l.rows), ["aa", "az", "bk"]);
    }

    #[test]
    fn per_owner_quota_skips_extra_rows() {
        let mut g = Glyphs::new();
        let files = FileMap::new();
        let widgets = vec![
            snap(
                "a",
                "one",
                spec(lines(&["a1", "a2"]), 10, 0, 0, true, Fallback::None),
            ),
            snap(
                "a",
                "two",
                spec(lines(&["a3", "a4"]), 5, 0, 0, true, Fallback::None),
            ),
            snap(
                "b",
                "one",
                spec(lines(&["b1", "b2"]), 0, 0, 0, true, Fallback::None),
            ),
            snap(
                "c",
                "one",
                spec(lines(&["c1"]), -5, 0, 0, true, Fallback::None),
            ),
        ];
        // Quota 3: a gets a1 a2 a3 (a4 skipped), b gets b1 b2, total full; c gets nothing.
        let l = layout(&mut g, &files, &widgets, 250.0, 5, 3, false);
        assert_eq!(texts(&l.rows), ["a1", "a2", "a3", "b1", "b2"]);
        let placed: Vec<(&str, &str, usize)> = l
            .widgets
            .iter()
            .map(|w| (w.owner.as_str(), w.key.as_str(), w.rows.len()))
            .collect();
        assert_eq!(placed, [("a", "one", 2), ("a", "two", 1), ("b", "one", 2)]);

        // Without a quota the first owner fills everything.
        let l = layout(&mut g, &files, &widgets, 250.0, 5, 0, false);
        assert_eq!(texts(&l.rows), ["a1", "a2", "a3", "a4", "b1"]);

        // A quota above the total limit has no extra effect.
        let l = layout(&mut g, &files, &widgets, 250.0, 5, 10, false);
        assert_eq!(texts(&l.rows), ["a1", "a2", "a3", "a4", "b1"]);
    }

    #[test]
    fn max_rows_after_wrapping_and_visibility() {
        let mut g = Glyphs::new();
        let files = FileMap::new();
        // "aaaa bbbb cccc" at 55 px wraps into "aaaa bbbb" (52) and "cccc" (24).
        let long = spec(
            lines(&["aaaa bbbb cccc"]),
            1,
            0,
            0,
            true,
            Fallback::Actionbar,
        );
        let widgets = vec![
            snap("a", "long", long.clone()),
            snap(
                "a",
                "cut",
                spec(
                    lines(&["one", "two", "three"]),
                    0,
                    0,
                    2,
                    true,
                    Fallback::None,
                ),
            ),
            snap(
                "a",
                "hidden",
                spec(lines(&["hidden"]), 99, 0, 0, false, Fallback::None),
            ),
            snap("a", "empty", spec(vec![], 98, 0, 0, true, Fallback::None)),
        ];
        let l = layout(&mut g, &files, &widgets, 55.0, 10, 0, false);
        assert_eq!(texts(&l.rows), ["aaaa bbbb", "cccc", "one", "two"]);

        // max_rows applies after wrapping: one row of the wrapped line remains.
        let mut l1 = (*long).clone();
        l1.max_rows = 1;
        l1.canonical = l1.canonical_json();
        let l = layout(
            &mut g,
            &files,
            &[snap("a", "long", Arc::new(l1))],
            55.0,
            10,
            0,
            false,
        );
        assert_eq!(texts(&l.rows), ["aaaa bbbb"]);
        assert_eq!(l.rows[0].width, 52);

        // Hidden widgets take no rows and free them for lower priorities.
        let mut visible_off = (*long).clone();
        visible_off.visible = false;
        let l = layout(
            &mut g,
            &files,
            &[
                snap("a", "long", Arc::new(visible_off)),
                snap(
                    "b",
                    "x",
                    spec(lines(&["shown"]), -1, 0, 0, true, Fallback::None),
                ),
            ],
            250.0,
            5,
            0,
            false,
        );
        assert_eq!(texts(&l.rows), ["shown"]);
    }

    #[test]
    fn trim_start_keeps_the_last_rows() {
        let mut g = Glyphs::new();
        let files = FileMap::new();
        let mut feed = (*spec(
            lines(&["old1", "old2", "new1"]),
            0,
            0,
            0,
            true,
            Fallback::None,
        ))
        .clone();
        feed.trim = Trim::Start;
        feed.canonical = feed.canonical_json();
        let feed = Arc::new(feed);
        // Only two rows of room: the newest two messages stay.
        let l = layout(
            &mut g,
            &files,
            &[snap("a", "feed", Arc::clone(&feed))],
            250.0,
            2,
            0,
            false,
        );
        assert_eq!(texts(&l.rows), ["old2", "new1"]);
        // The default trim end keeps the first rows.
        let l = layout(
            &mut g,
            &files,
            &[snap("a", "feed", Arc::clone(&feed))],
            250.0,
            5,
            0,
            false,
        );
        assert_eq!(texts(&l.rows), ["old1", "old2", "new1"]);
        let mut head = (*feed).clone();
        head.trim = Trim::End;
        head.canonical = head.canonical_json();
        let l = layout(
            &mut g,
            &files,
            &[snap("a", "head", Arc::new(head))],
            250.0,
            2,
            0,
            false,
        );
        assert_eq!(texts(&l.rows), ["old1", "old2"]);

        // max_rows keeps the last rows too, after wrapping.
        let mut wrapped =
            (*spec(lines(&["aaaa bbbb cccc"]), 0, 0, 1, true, Fallback::None)).clone();
        wrapped.trim = Trim::Start;
        wrapped.canonical = wrapped.canonical_json();
        let l = layout(
            &mut g,
            &files,
            &[snap("a", "wrapped", Arc::new(wrapped))],
            55.0,
            10,
            0,
            false,
        );
        assert_eq!(texts(&l.rows), ["cccc"]);

        // The per-owner quota trims the start as well.
        let lead = snap(
            "a",
            "lead",
            spec(lines(&["a1", "a2"]), 10, 0, 0, true, Fallback::None),
        );
        let l = layout(
            &mut g,
            &files,
            &[lead, snap("a", "feed", Arc::clone(&feed))],
            250.0,
            5,
            3,
            false,
        );
        assert_eq!(texts(&l.rows), ["a1", "a2", "new1"]);
    }

    #[test]
    fn plain_layout_keeps_only_fallback_widgets() {
        let mut g = Glyphs::new();
        let files = FileMap::new();
        let widgets = vec![
            snap(
                "a",
                "bar",
                spec(lines(&["in the bar"]), 10, 0, 0, true, Fallback::Actionbar),
            ),
            snap(
                "a",
                "none",
                spec(lines(&["bar only"]), 5, 0, 0, true, Fallback::None),
            ),
            snap(
                "a",
                "chat",
                spec(lines(&["chat line"]), 0, 0, 0, true, Fallback::Chat),
            ),
        ];
        let l = layout(&mut g, &files, &widgets, 250.0, 5, 0, true);
        assert_eq!(texts(&l.rows), ["in the bar", "chat line"]);
        assert_eq!(l.widgets[0].fallback, Fallback::Actionbar);
        assert_eq!(l.widgets[1].fallback, Fallback::Chat);
        // Plain rows carry real colors and no negative-space suffix.
        for row in &l.rows {
            assert!(!row.json.contains("soulshale-ui:space"), "{}", row.json);
        }
        // Marked rows do carry the suffix.
        let l = layout(&mut g, &files, &widgets, 250.0, 5, 0, false);
        assert_eq!(texts(&l.rows), ["in the bar", "bar only", "chat line"]);
        assert!(l.rows[0].json.contains("soulshale-ui:space"));
    }

    #[test]
    fn rows_signature_tracks_content() {
        let a = Rendered {
            json: "{\"text\":\"a\"}".into(),
            width: 6,
        };
        let b = Rendered {
            json: "{\"text\":\"b\"}".into(),
            width: 6,
        };
        assert_eq!(rows_signature(&[a.clone()]), rows_signature(&[a.clone()]));
        assert_ne!(rows_signature(&[a.clone()]), rows_signature(&[b]));
        assert_ne!(
            rows_signature(&[a.clone()]),
            rows_signature(&[a.clone(), a])
        );
    }
}
