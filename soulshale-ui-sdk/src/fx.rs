//! `soulshale-ui-fx`: action bar, titles, toasts, sounds, particles, sidebar scoreboard and tab
//! list header/footer, built from small typed specs.

use serde_json::{Value, json};

use crate::abi::{FxSet, UiFx};
use crate::text::UiText;
use crate::{Result, Uuid, settle_unit};

/// The action bar: one slot per player shared by owners. The highest `priority` shows; equal
/// priorities show the latest set. A `ttl_ticks` above 0 hides the entry again after that many
/// ticks and reveals the next one.
#[derive(Clone, Debug)]
pub struct ActionBar {
    pub text: UiText,
    pub priority: i32,
    pub ttl_ticks: u64,
}

impl ActionBar {
    pub fn new(text: impl Into<UiText>) -> ActionBar {
        ActionBar {
            text: text.into(),
            priority: 0,
            ttl_ticks: 0,
        }
    }

    pub fn priority(mut self, priority: i32) -> Self {
        self.priority = priority;
        self
    }

    pub fn ttl_ticks(mut self, ticks: u64) -> Self {
        self.ttl_ticks = ticks;
        self
    }

    pub fn to_json(&self) -> String {
        json!({
            "text": self.text.value(),
            "priority": self.priority,
            "ttl_ticks": self.ttl_ticks,
        })
        .to_string()
    }
}

/// A title and/or subtitle with fade timings in ticks.
#[derive(Clone, Debug)]
pub struct Title {
    pub title: Option<UiText>,
    pub subtitle: Option<UiText>,
    pub fade_in: i32,
    pub stay: i32,
    pub fade_out: i32,
}

impl Title {
    pub fn new(title: impl Into<UiText>) -> Title {
        Title {
            title: Some(title.into()),
            subtitle: None,
            fade_in: 10,
            stay: 70,
            fade_out: 20,
        }
    }

    pub fn only_subtitle(subtitle: impl Into<UiText>) -> Title {
        Title {
            title: None,
            subtitle: Some(subtitle.into()),
            fade_in: 10,
            stay: 70,
            fade_out: 20,
        }
    }

    pub fn subtitle(mut self, subtitle: impl Into<UiText>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    pub fn timing(mut self, fade_in: i32, stay: i32, fade_out: i32) -> Self {
        self.fade_in = fade_in;
        self.stay = stay;
        self.fade_out = fade_out;
        self
    }

    pub fn to_json(&self) -> String {
        let mut spec = serde_json::Map::new();
        if let Some(t) = &self.title {
            spec.insert("title".into(), t.value().clone());
        }
        if let Some(s) = &self.subtitle {
            spec.insert("subtitle".into(), s.value().clone());
        }
        spec.insert("fade_in".into(), json!(self.fade_in));
        spec.insert("stay".into(), json!(self.stay));
        spec.insert("fade_out".into(), json!(self.fade_out));
        Value::Object(spec).to_string()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastStyle {
    /// A title (and subtitle) in the middle of the screen.
    Title,
    /// One line above the hotbar.
    ActionBar,
}

/// A toast: a short message with a sound. `Title` shows a title; `ActionBar` shows the action
/// bar for `stay` ticks.
#[derive(Clone, Debug)]
pub struct Toast {
    pub title: Option<UiText>,
    pub subtitle: Option<UiText>,
    pub style: ToastStyle,
    pub sound: String,
    pub volume: f32,
    pub pitch: f32,
    pub fade_in: i32,
    pub stay: i32,
    pub fade_out: i32,
    pub priority: i32,
}

impl Toast {
    pub fn new(title: impl Into<UiText>) -> Toast {
        Toast {
            title: Some(title.into()),
            subtitle: None,
            style: ToastStyle::Title,
            sound: "minecraft:entity.player.levelup".to_owned(),
            volume: 1.0,
            pitch: 1.0,
            fade_in: 5,
            stay: 40,
            fade_out: 10,
            priority: 0,
        }
    }

    pub fn subtitle(mut self, subtitle: impl Into<UiText>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    pub fn style(mut self, style: ToastStyle) -> Self {
        self.style = style;
        self
    }

    /// `""` for no sound.
    pub fn sound(mut self, id: impl Into<String>) -> Self {
        self.sound = id.into();
        self
    }

    pub fn volume(mut self, volume: f32) -> Self {
        self.volume = volume;
        self
    }

    pub fn pitch(mut self, pitch: f32) -> Self {
        self.pitch = pitch;
        self
    }

    pub fn timing(mut self, fade_in: i32, stay: i32, fade_out: i32) -> Self {
        self.fade_in = fade_in;
        self.stay = stay;
        self.fade_out = fade_out;
        self
    }

    pub fn to_json(&self) -> String {
        let mut spec = serde_json::Map::new();
        if let Some(t) = &self.title {
            spec.insert("title".into(), t.value().clone());
        }
        if let Some(s) = &self.subtitle {
            spec.insert("subtitle".into(), s.value().clone());
        }
        spec.insert(
            "style".into(),
            json!(match self.style {
                ToastStyle::Title => "title",
                ToastStyle::ActionBar => "actionbar",
            }),
        );
        spec.insert("sound".into(), json!(self.sound));
        spec.insert("volume".into(), json!(self.volume));
        spec.insert("pitch".into(), json!(self.pitch));
        spec.insert("fade_in".into(), json!(self.fade_in));
        spec.insert("stay".into(), json!(self.stay));
        spec.insert("fade_out".into(), json!(self.fade_out));
        spec.insert("priority".into(), json!(self.priority));
        Value::Object(spec).to_string()
    }
}

/// A sound for one player. Without `pos` it plays at the player's ears.
#[derive(Clone, Debug)]
pub struct Sound {
    pub id: String,
    pub source: String,
    pub volume: f32,
    pub pitch: f32,
    pub pos: Option<[f64; 3]>,
    pub seed: i64,
}

impl Sound {
    pub fn new(id: impl Into<String>) -> Sound {
        Sound {
            id: id.into(),
            source: "master".to_owned(),
            volume: 1.0,
            pitch: 1.0,
            pos: None,
            seed: 0,
        }
    }

    pub fn source(mut self, source: &str) -> Self {
        self.source = source.to_owned();
        self
    }

    pub fn volume(mut self, volume: f32) -> Self {
        self.volume = volume;
        self
    }

    pub fn pitch(mut self, pitch: f32) -> Self {
        self.pitch = pitch;
        self
    }

    pub fn at(mut self, pos: [f64; 3]) -> Self {
        self.pos = Some(pos);
        self
    }

    pub fn to_json(&self) -> String {
        let mut spec = serde_json::Map::new();
        spec.insert("id".into(), json!(self.id));
        spec.insert("source".into(), json!(self.source));
        spec.insert("volume".into(), json!(self.volume));
        spec.insert("pitch".into(), json!(self.pitch));
        spec.insert("seed".into(), json!(self.seed));
        if let Some(p) = self.pos {
            spec.insert("pos".into(), json!(p));
        }
        Value::Object(spec).to_string()
    }
}

/// Particles for one player. Without `pos` they appear at the player's eyes.
#[derive(Clone, Debug)]
pub struct Particle {
    pub id: String,
    pub count: i32,
    pub dx: f32,
    pub dy: f32,
    pub dz: f32,
    pub speed: f32,
    pub pos: Option<[f64; 3]>,
    pub force: bool,
}

impl Particle {
    pub fn new(id: impl Into<String>) -> Particle {
        Particle {
            id: id.into(),
            count: 1,
            dx: 0.0,
            dy: 0.0,
            dz: 0.0,
            speed: 0.0,
            pos: None,
            force: false,
        }
    }

    pub fn count(mut self, count: i32) -> Self {
        self.count = count;
        self
    }

    pub fn spread(mut self, dx: f32, dy: f32, dz: f32) -> Self {
        self.dx = dx;
        self.dy = dy;
        self.dz = dz;
        self
    }

    pub fn speed(mut self, speed: f32) -> Self {
        self.speed = speed;
        self
    }

    pub fn at(mut self, pos: [f64; 3]) -> Self {
        self.pos = Some(pos);
        self
    }

    pub fn force(mut self, force: bool) -> Self {
        self.force = force;
        self
    }

    pub fn to_json(&self) -> String {
        let mut spec = serde_json::Map::new();
        spec.insert("id".into(), json!(self.id));
        spec.insert("count".into(), json!(self.count));
        spec.insert("dx".into(), json!(self.dx));
        spec.insert("dy".into(), json!(self.dy));
        spec.insert("dz".into(), json!(self.dz));
        spec.insert("speed".into(), json!(self.speed));
        spec.insert("force".into(), json!(self.force));
        if let Some(p) = self.pos {
            spec.insert("pos".into(), json!(p));
        }
        Value::Object(spec).to_string()
    }
}

/// A per-player sidebar scoreboard (up to 15 lines) shown instead of the main scoreboard.
#[derive(Clone, Debug)]
pub struct Sidebar {
    pub title: UiText,
    pub lines: Vec<UiText>,
}

impl Sidebar {
    pub fn new(title: impl Into<UiText>) -> Sidebar {
        Sidebar {
            title: title.into(),
            lines: Vec::new(),
        }
    }

    pub fn line(mut self, line: impl Into<UiText>) -> Self {
        self.lines.push(line.into());
        self
    }

    pub fn lines(mut self, lines: impl IntoIterator<Item = impl Into<UiText>>) -> Self {
        self.lines.extend(lines.into_iter().map(Into::into));
        self
    }

    pub fn to_json(&self) -> String {
        json!({
            "title": self.title.value(),
            "lines": self.lines.iter().map(|l| l.value().clone()).collect::<Vec<_>>(),
        })
        .to_string()
    }
}

/// The tab list header and footer.
#[derive(Clone, Debug, Default)]
pub struct Tab {
    pub header: Option<UiText>,
    pub footer: Option<UiText>,
}

impl Tab {
    pub fn new() -> Tab {
        Tab::default()
    }

    pub fn header(mut self, header: impl Into<UiText>) -> Self {
        self.header = Some(header.into());
        self
    }

    pub fn footer(mut self, footer: impl Into<UiText>) -> Self {
        self.footer = Some(footer.into());
        self
    }

    pub fn to_json(&self) -> String {
        let mut spec = serde_json::Map::new();
        if let Some(h) = &self.header {
            spec.insert("header".into(), h.value().clone());
        }
        if let Some(f) = &self.footer {
            spec.insert("footer".into(), f.value().clone());
        }
        Value::Object(spec).to_string()
    }
}

#[derive(Clone, Copy)]
pub struct FxService {
    table: &'static UiFx,
}

impl FxService {
    pub(crate) fn new(table: &'static UiFx) -> FxService {
        FxService { table }
    }

    fn call(&self, f: FxSet, player: Uuid, owner: &str, spec: &str) -> Result<()> {
        // SAFETY: the strings are valid for the call; the table is version 1.
        let code = unsafe {
            f(
                player.hi,
                player.lo,
                owner.as_ptr(),
                owner.len(),
                spec.as_ptr(),
                spec.len(),
            )
        };
        settle_unit(code)
    }

    pub fn actionbar(&self, player: Uuid, owner: &str, bar: &ActionBar) -> Result<()> {
        self.call(self.table.actionbar, player, owner, &bar.to_json())
    }

    pub fn clear_actionbar(&self, player: Uuid, owner: &str) -> Result<()> {
        self.call(self.table.actionbar, player, owner, r#"{"clear":true}"#)
    }

    pub fn title(&self, player: Uuid, owner: &str, title: &Title) -> Result<()> {
        self.call(self.table.title, player, owner, &title.to_json())
    }

    pub fn clear_title(&self, player: Uuid, owner: &str) -> Result<()> {
        self.call(self.table.title, player, owner, r#"{"clear":true}"#)
    }

    pub fn toast(&self, player: Uuid, owner: &str, toast: &Toast) -> Result<()> {
        self.call(self.table.toast, player, owner, &toast.to_json())
    }

    pub fn sound(&self, player: Uuid, owner: &str, sound: &Sound) -> Result<()> {
        self.call(self.table.sound, player, owner, &sound.to_json())
    }

    pub fn particle(&self, player: Uuid, owner: &str, particle: &Particle) -> Result<()> {
        self.call(self.table.particle, player, owner, &particle.to_json())
    }

    pub fn sidebar(&self, player: Uuid, owner: &str, sidebar: &Sidebar) -> Result<()> {
        self.call(self.table.sidebar, player, owner, &sidebar.to_json())
    }

    pub fn clear_sidebar(&self, player: Uuid, owner: &str) -> Result<()> {
        self.call(self.table.sidebar, player, owner, r#"{"clear":true}"#)
    }

    pub fn tab(&self, player: Uuid, owner: &str, tab: &Tab) -> Result<()> {
        self.call(self.table.tab, player, owner, &tab.to_json())
    }

    pub fn clear_tab(&self, player: Uuid, owner: &str) -> Result<()> {
        self.call(self.table.tab, player, owner, r#"{"clear":true}"#)
    }

    /// Removes the owner's action bar entry, sidebar and tab list (if they are the shown ones).
    pub fn clear(&self, player: Uuid, owner: &str) -> Result<()> {
        // SAFETY: the string is valid for the call; the table is version 1.
        let code = unsafe { (self.table.clear)(player.hi, player.lo, owner.as_ptr(), owner.len()) };
        settle_unit(code)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn v(json: &str) -> Value {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn specs_match_the_core_schema() {
        let ab = ActionBar::new(UiText::plain("hi"))
            .priority(5)
            .ttl_ticks(40);
        let j = v(&ab.to_json());
        assert_eq!(j["text"], "hi");
        assert_eq!(j["priority"], 5);
        assert_eq!(j["ttl_ticks"], 40);

        let t = Title::new("Big").subtitle("small").timing(1, 2, 3);
        let j = v(&t.to_json());
        assert_eq!(j["title"], "Big");
        assert_eq!(j["subtitle"], "small");
        assert_eq!(j["fade_in"], 1);
        assert_eq!(j["stay"], 2);
        assert_eq!(j["fade_out"], 3);
        assert_eq!(v(&Title::only_subtitle("s").to_json()).get("title"), None);

        let toast = Toast::new("Saved")
            .subtitle("3 files")
            .style(ToastStyle::ActionBar)
            .sound("")
            .timing(1, 20, 5);
        let j = v(&toast.to_json());
        assert_eq!(j["style"], "actionbar");
        assert_eq!(j["sound"], "");
        assert_eq!(j["stay"], 20);

        let j = v(&Sound::new("minecraft:bell")
            .source("ui")
            .pitch(1.5)
            .to_json());
        assert_eq!(j["id"], "minecraft:bell");
        assert_eq!(j["source"], "ui");
        assert_eq!(j["pitch"], 1.5);
        assert!(j.get("pos").is_none());

        let j = v(&Particle::new("minecraft:flame")
            .count(5)
            .spread(0.1, 0.2, 0.3)
            .at([1.0, 2.0, 3.0])
            .to_json());
        assert_eq!(j["count"], 5);
        assert!((j["dy"].as_f64().unwrap() - 0.2).abs() < 1e-6);
        assert_eq!(j["pos"], serde_json::json!([1.0, 2.0, 3.0]));

        let j = v(&Sidebar::new("Stats").line("one").lines(["two"]).to_json());
        assert_eq!(j["title"], "Stats");
        assert_eq!(j["lines"].as_array().unwrap().len(), 2);

        let j = v(&Tab::new().header("Top").footer("Bottom").to_json());
        assert_eq!(j["header"], "Top");
        assert_eq!(j["footer"], "Bottom");
    }
}
