//! `soulshale-ui-hud`: HUD widgets in the top-left corner.

use serde_json::{Value, json};

use crate::abi::{self, UiHud};
use crate::text::UiText;
use crate::{Error, Result, Uuid, settle, settle_unit};

/// Where a widget's text goes while the player has no resource pack loaded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fallback {
    None,
    Actionbar,
    Chat,
}

impl Fallback {
    pub fn name(self) -> &'static str {
        match self {
            Fallback::None => "none",
            Fallback::Actionbar => "actionbar",
            Fallback::Chat => "chat",
        }
    }
}

/// Which rows of a widget are dropped when it is taller than its `max_rows` or the HUD has
/// room for: `End` (the default) keeps the first rows, `Start` keeps the last ones.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trim {
    Start,
    End,
}

impl Trim {
    pub fn name(self) -> &'static str {
        match self {
            Trim::Start => "start",
            Trim::End => "end",
        }
    }
}

/// A HUD widget: lines shown in the top-left corner, ordered by priority and cut to `max_rows`.
#[derive(Clone, Debug)]
pub struct Widget {
    pub priority: i32,
    pub order: i32,
    /// Most rows this widget may take (`0`: only the global `rows` limit).
    pub max_rows: u32,
    pub visible: bool,
    pub fallback: Fallback,
    pub trim: Trim,
    pub lines: Vec<UiText>,
}

impl Default for Widget {
    fn default() -> Widget {
        Widget {
            priority: 0,
            order: 0,
            max_rows: 0,
            visible: true,
            fallback: Fallback::None,
            trim: Trim::End,
            lines: Vec::new(),
        }
    }
}

impl Widget {
    pub fn new() -> Widget {
        Widget::default()
    }

    pub fn priority(mut self, priority: i32) -> Self {
        self.priority = priority;
        self
    }

    pub fn order(mut self, order: i32) -> Self {
        self.order = order;
        self
    }

    pub fn max_rows(mut self, rows: u32) -> Self {
        self.max_rows = rows;
        self
    }

    pub fn visible(mut self, visible: bool) -> Self {
        self.visible = visible;
        self
    }

    pub fn fallback(mut self, fallback: Fallback) -> Self {
        self.fallback = fallback;
        self
    }

    pub fn trim(mut self, trim: Trim) -> Self {
        self.trim = trim;
        self
    }

    pub fn line(mut self, line: impl Into<UiText>) -> Self {
        self.lines.push(line.into());
        self
    }

    pub fn lines(mut self, lines: impl IntoIterator<Item = impl Into<UiText>>) -> Self {
        self.lines.extend(lines.into_iter().map(Into::into));
        self
    }

    pub fn spec(&self) -> Value {
        json!({
            "slot": "top_left",
            "priority": self.priority,
            "order": self.order,
            "max_rows": self.max_rows,
            "visible": self.visible,
            "fallback": self.fallback.name(),
            "trim": self.trim.name(),
            "lines": self.lines.iter().map(|l| l.value().clone()).collect::<Vec<_>>(),
        })
    }

    pub fn to_json(&self) -> String {
        self.spec().to_string()
    }
}

/// The pack state of a player.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackState {
    None,
    Pending,
    Loaded,
    Declined,
    Failed,
    Discarded,
}

impl PackState {
    pub fn from_raw(state: u32) -> PackState {
        match state {
            abi::pack_state::PENDING => PackState::Pending,
            abi::pack_state::LOADED => PackState::Loaded,
            abi::pack_state::DECLINED => PackState::Declined,
            abi::pack_state::FAILED => PackState::Failed,
            abi::pack_state::DISCARDED => PackState::Discarded,
            _ => PackState::None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            PackState::None => "none",
            PackState::Pending => "pending",
            PackState::Loaded => "loaded",
            PackState::Declined => "declined",
            PackState::Failed => "failed",
            PackState::Discarded => "discarded",
        }
    }
}

/// Measurements of text at a width.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Measure {
    pub rows: u32,
    pub widest_px: u32,
    pub height_px: u32,
}

#[derive(Clone, Copy)]
pub struct HudService {
    table: &'static UiHud,
}

impl HudService {
    pub(crate) fn new(table: &'static UiHud) -> HudService {
        HudService { table }
    }

    /// Creates or replaces the widget `(owner, key)` of a player. `Ok(false)`: unchanged.
    pub fn set_widget(
        &self,
        player: Uuid,
        owner: &str,
        key: &str,
        widget: &Widget,
    ) -> Result<bool> {
        self.set_widget_json(player, owner, key, &widget.to_json())
    }

    /// Like [`HudService::set_widget`] with a raw JSON spec.
    pub fn set_widget_json(
        &self,
        player: Uuid,
        owner: &str,
        key: &str,
        spec: &str,
    ) -> Result<bool> {
        // SAFETY: every pointer is valid for the duration of the call; the table is version 1.
        let code = unsafe {
            (self.table.set_widget)(
                player.hi,
                player.lo,
                owner.as_ptr(),
                owner.len(),
                key.as_ptr(),
                key.len(),
                spec.as_ptr(),
                spec.len(),
            )
        };
        settle(code)
    }

    pub fn remove_widget(&self, player: Uuid, owner: &str, key: &str) -> Result<()> {
        // SAFETY: as above.
        let code = unsafe {
            (self.table.remove_widget)(
                player.hi,
                player.lo,
                owner.as_ptr(),
                owner.len(),
                key.as_ptr(),
                key.len(),
            )
        };
        settle_unit(code)
    }

    /// Hides or shows a widget without removing it. `Ok(false)`: already in that state.
    pub fn set_visible(&self, player: Uuid, owner: &str, key: &str, visible: bool) -> Result<bool> {
        // SAFETY: as above.
        let code = unsafe {
            (self.table.set_visible)(
                player.hi,
                player.lo,
                owner.as_ptr(),
                owner.len(),
                key.as_ptr(),
                key.len(),
                u32::from(visible),
            )
        };
        settle(code)
    }

    /// Removes every widget of the owner for the player.
    pub fn clear_owner(&self, player: Uuid, owner: &str) -> Result<()> {
        // SAFETY: as above.
        let code =
            unsafe { (self.table.clear_owner)(player.hi, player.lo, owner.as_ptr(), owner.len()) };
        settle_unit(code)
    }

    /// Measures lines at a width in GUI pixels (`width == 0`: the configured width).
    pub fn measure(&self, lines: &[UiText], width: u32) -> Result<Measure> {
        let json = serde_json::to_string(&lines.iter().map(|l| l.value()).collect::<Vec<_>>())
            .unwrap_or_else(|_| "[]".to_owned());
        let mut out = abi::Measure::default();
        // SAFETY: the JSON and `out` are valid for the call.
        let code = unsafe { (self.table.measure)(json.as_ptr(), json.len(), width, &mut out) };
        match code {
            abi::code::OK => Ok(Measure {
                rows: out.rows,
                widest_px: out.widest_px,
                height_px: out.height_px,
            }),
            other => Err(Error(other)),
        }
    }

    pub fn pack_state(&self, player: Uuid) -> PackState {
        // SAFETY: a plain call.
        PackState::from_raw(unsafe { (self.table.pack_state)(player.hi, player.lo) })
    }

    /// The player's personal HUD switch.
    pub fn hud_enabled(&self, player: Uuid) -> bool {
        // SAFETY: a plain call.
        unsafe { (self.table.hud_enabled)(player.hi, player.lo) != 0 }
    }

    /// Turns the player's personal HUD on or off. `Ok(false)`: already in that state.
    pub fn set_hud_enabled(&self, player: Uuid, enabled: bool) -> Result<bool> {
        // SAFETY: a plain call.
        let code =
            unsafe { (self.table.set_hud_enabled)(player.hi, player.lo, u32::from(enabled)) };
        settle(code)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widget_json() {
        let w = Widget::new()
            .priority(10)
            .order(2)
            .max_rows(3)
            .fallback(Fallback::Actionbar)
            .trim(Trim::Start)
            .line(UiText::color("Depth", "#A0A0A0"))
            .lines([UiText::plain("42")]);
        let v = w.spec();
        assert_eq!(v["slot"], "top_left");
        assert_eq!(v["priority"], 10);
        assert_eq!(v["order"], 2);
        assert_eq!(v["max_rows"], 3);
        assert_eq!(v["visible"], true);
        assert_eq!(v["fallback"], "actionbar");
        assert_eq!(v["trim"], "start");
        assert_eq!(Widget::new().spec()["trim"], "end");
        assert_eq!(v["lines"].as_array().unwrap().len(), 2);
        assert_eq!(v["lines"][0], json!({"text": "Depth", "color": "#A0A0A0"}));
        assert_eq!(
            PackState::from_raw(abi::pack_state::LOADED).name(),
            "loaded"
        );
        assert_eq!(PackState::from_raw(99), PackState::None);
    }
}
