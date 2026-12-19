//! UI gallery: a test consumer of the Soulshale UI core, built on the `soulshale-ui-sdk` crate.
//!
//! HUD pages (`/gallery next`, `/gallery <page>`) show the limits of the HUD text overlay;
//! the other commands show the rest of the UI core:
//!
//! - `/gallery menu` — a paginated chest menu with bitmap icons in item names, buttons and
//!   in-place `update` on every click;
//! - `/gallery input` — an anvil text prompt (`menu_submit`);
//! - `/gallery dialog` and `/gallery confirm` — native dialogs with text, boolean, option and
//!   number inputs, and notice/confirmation buttons (`dialog_action`);
//! - `/gallery fx` — title, toast, sound, particles, action bar with TTL, sidebar scoreboard
//!   (right side of the screen) and tab list header/footer;
//! - `/gallery canvas` — a 128×128 map item drawn at 5 fps with dirty rectangles and cursors.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use soulshale_plugin::prelude::*;
use soulshale_plugin::scheduler::TaskId;
use soulshale_plugin::{Concurrent, Invocation};
use soulshale_ui_sdk::{
    ActionBar, AfterAction, Canvas, Color, Cursor, DialogAction, DialogButton, DialogSpec,
    DialogType, Fallback, Image, InputSpec, MapSpec, MenuClick, MenuClose, MenuSlot, MenuSpec,
    MenuSubmit, Particle, Session, Sidebar, SoulUi, Sound, Tab, Title, Toast, ToastStyle, UiText,
    Widget,
};

const OWNER: &str = "soulshale-ui-gallery";
const ICON_FONT: &str = "icons";

const PAGES: [&str; 9] = [
    "status", "mining", "map", "chat", "notices", "quests", "styles", "limits", "panel",
];
const STATUS: usize = 0;
const MINING: usize = 1;
const MAP: usize = 2;
const CHAT: usize = 3;
const NOTICES: usize = 4;
const QUESTS: usize = 5;
const STYLES: usize = 6;
const LIMITS: usize = 7;
const PANEL: usize = 8;

const GEM_PNG: &[u8] = include_bytes!("../assets/gem.png");
const HEART_PNG: &[u8] = include_bytes!("../assets/heart.png");
const STAR_PNG: &[u8] = include_bytes!("../assets/star.png");
const ALERT_PNG: &[u8] = include_bytes!("../assets/alert.png");
const COIN_PNG: &[u8] = include_bytes!("../assets/coin.png");
const GAS_PNG: &[u8] = include_bytes!("../assets/gas.png");
const PANEL_PNG: &[u8] = include_bytes!("../assets/panel.png");

/// The icons of the gallery font, in registration order: `(name, png, height)`.
const ICONS: [(&str, &[u8], u32); 7] = [
    ("gem", GEM_PNG, 8),
    ("heart", HEART_PNG, 8),
    ("star", STAR_PNG, 8),
    ("alert", ALERT_PNG, 8),
    ("coin", COIN_PNG, 8),
    ("gas", GAS_PNG, 8),
    // A 160×10 baked panel: background, border and the word PANEL in one glyph.
    ("panel", PANEL_PNG, 10),
];
const GEM: usize = 0;
const HEART: usize = 1;
const STAR: usize = 2;
const ALERT: usize = 3;
const COIN: usize = 4;
const GAS: usize = 5;
const PANEL_ICON: usize = 6;

struct CatalogItem {
    key: &'static str,
    name: &'static str,
    item: &'static str,
    icon: usize,
    price: &'static str,
    note: &'static str,
}

/// Items of the paginated `/gallery menu` (two pages: 7 + 3).
const CATALOG: [CatalogItem; 10] = [
    CatalogItem {
        key: "gem",
        name: "Gem",
        item: "minecraft:diamond",
        icon: GEM,
        price: "1 240 gold",
        note: "A shiny demo item.",
    },
    CatalogItem {
        key: "heal",
        name: "Healing draught",
        item: "minecraft:golden_apple",
        icon: HEART,
        price: "320 gold",
        note: "Restores the demo health.",
    },
    CatalogItem {
        key: "gas",
        name: "Gas mask",
        item: "minecraft:iron_helmet",
        icon: GAS,
        price: "880 gold",
        note: "For shaft 3.",
    },
    CatalogItem {
        key: "coin",
        name: "Gold pouch",
        item: "minecraft:gold_nugget",
        icon: COIN,
        price: "120 gold",
        note: "A small pile of coins.",
    },
    CatalogItem {
        key: "alert",
        name: "Alarm bell",
        item: "minecraft:bell",
        icon: ALERT,
        price: "210 gold",
        note: "Warns about collapses.",
    },
    CatalogItem {
        key: "star",
        name: "Lucky star",
        item: "minecraft:nether_star",
        icon: STAR,
        price: "9 999 gold",
        note: "Very rare.",
    },
    CatalogItem {
        key: "pick",
        name: "Miner's pick",
        item: "minecraft:iron_pickaxe",
        icon: GEM,
        price: "540 gold",
        note: "For the deep mine.",
    },
    CatalogItem {
        key: "torch",
        name: "Torch bundle",
        item: "minecraft:torch",
        icon: ALERT,
        price: "40 gold",
        note: "Lights the tunnels.",
    },
    CatalogItem {
        key: "bread",
        name: "Field ration",
        item: "minecraft:cooked_beef",
        icon: HEART,
        price: "60 gold",
        note: "Keeps you going.",
    },
    CatalogItem {
        key: "compass",
        name: "Old compass",
        item: "minecraft:compass",
        icon: STAR,
        price: "150 gold",
        note: "Points to the exit.",
    },
];
const SHOP_PER_PAGE: usize = 7;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn icon_font() -> String {
    format!("{OWNER}:{ICON_FONT}")
}

fn gem_image() -> &'static Image {
    static IMAGE: OnceLock<Image> = OnceLock::new();
    IMAGE.get_or_init(|| Image::from_png(GEM_PNG).expect("embedded gem.png is a valid PNG"))
}

/// State of the map canvas demo.
struct CanvasDemo {
    map_id: i32,
    canvas: Canvas,
    frame: u64,
    viewers: Vec<Uuid>,
    started: bool,
}

struct State {
    ui: SoulUi,
    seconds: AtomicU64,
    page: AtomicU64,
    blink_visible: AtomicBool,
    /// The character each icon of [`ICONS`] got.
    icons: Mutex<Vec<char>>,
    last_input: Mutex<String>,
    last_dialog: Mutex<String>,
    fx_on: AtomicBool,
    canvas: Mutex<Option<CanvasDemo>>,
}

impl State {
    fn icon(&self, index: usize) -> UiText {
        let ch = lock(&self.icons).get(index).copied().unwrap_or('?');
        UiText::icon(ch, &icon_font())
    }

    fn page(&self) -> usize {
        self.page.load(Ordering::Relaxed) as usize % PAGES.len()
    }

    fn last_input(&self) -> String {
        let v = lock(&self.last_input).clone();
        if v.is_empty() { "—".to_owned() } else { v }
    }

    fn last_dialog(&self) -> String {
        let v = lock(&self.last_dialog).clone();
        if v.is_empty() { "—".to_owned() } else { v }
    }

    // -----------------------------------------------------------------------------------------
    // HUD pages

    fn status_line(&self, player: Uuid) -> UiText {
        let state = self
            .ui
            .hud
            .map(|h| h.pack_state(player).name())
            .unwrap_or("none");
        let enabled = self.ui.hud.is_some_and(|h| h.hud_enabled(player));
        let page = self.page();
        UiText::join([
            UiText::color(
                &format!(
                    "pack: {state} · hud: {} · page {}/{} ",
                    if enabled { "on" } else { "off" },
                    page + 1,
                    PAGES.len()
                ),
                "#808080",
            ),
            UiText::color("· /gallery next", "#55FFFF"),
        ])
    }

    fn page_lines(&self, player: Uuid) -> Vec<UiText> {
        let page = self.page();
        let seconds = self.seconds.load(Ordering::Relaxed);
        match page {
            MINING => {
                let gas = 0.62 + (seconds % 10) as f32 * 0.02;
                let gas_color = if gas > 0.75 { "#FF5555" } else { "#55FF55" };
                let bar = |fill: f32, color: &str, width: usize| -> Vec<UiText> {
                    let filled =
                        ((fill.clamp(0.0, 1.0) * width as f32).round() as usize).min(width);
                    vec![
                        UiText::color("█".repeat(filled), color),
                        UiText::color("░".repeat(width - filled), "#4A4A4A"),
                    ]
                };
                let mut gas_line = vec![self.icon(GAS), UiText::color(" Gas    ", "#A0A0A0")];
                gas_line.extend(bar(gas, gas_color, 10));
                gas_line.push(UiText::color(
                    &format!(" {:>3}%", (gas * 100.0) as u32),
                    "#FFFFFF",
                ));
                let mut hp_line = vec![self.icon(HEART), UiText::color(" HP     ", "#A0A0A0")];
                hp_line.extend(bar(0.80, "#FF5555", 10));
                hp_line.push(UiText::color("  80%", "#FFFFFF"));
                vec![
                    UiText::join(gas_line),
                    UiText::join(hp_line),
                    UiText::join([
                        self.icon(COIN),
                        UiText::color(" Gold   ", "#A0A0A0"),
                        UiText::color("1 240", "#FFD166"),
                        UiText::color("  ·  ", "#808080"),
                        self.icon(GEM),
                        UiText::color(" 12", "#55FFFF"),
                    ]),
                    UiText::join([
                        UiText::color("Depth ", "#A0A0A0"),
                        UiText::color(&format!("-{}", 58 + seconds % 5), "#FFFFFF"),
                        UiText::color(" · gas rising in shaft 3", "#FFAA00"),
                    ]),
                ]
            }
            MAP => {
                // A little ASCII mine map: every cell is one coloured block glyph.
                let map = [
                    "################",
                    "#....#..G..#...#",
                    "#.##.#.###.#.#.#",
                    "#..P.#.....#..E#",
                ];
                map.iter()
                    .map(|row| {
                        UiText::join(row.chars().map(|c| {
                            let color = match c {
                                '#' => "#3A3A3A",
                                '.' => "#8A8A8A",
                                'P' => "#FFFFFF",
                                'G' => "#55FF55",
                                'E' => "#55FFFF",
                                _ => "#FF5555",
                            };
                            UiText::color(&c.to_string(), color)
                        }))
                    })
                    .collect()
            }
            CHAT => {
                let chat = |name: &str, color: &str, message: &str| {
                    UiText::join([
                        UiText::color(&format!("{name}: "), color),
                        UiText::plain(message),
                    ])
                };
                vec![
                    chat("Alex", "#55FFFF", "who is down for the mine?"),
                    chat("Steve", "#FFAA00", "me, at -40: there is a gas vein"),
                    chat("Alex", "#55FFFF", "coming, drop the coordinates"),
                    UiText::join([
                        UiText::color("[Twitch] ", "#AA00FF"),
                        UiText::color("streamer", "#FF55FF"),
                        UiText::plain(": kekw"),
                    ]),
                ]
            }
            NOTICES => vec![
                UiText::join([
                    self.icon(ALERT),
                    UiText::color(" Backup finished ", "#FFFFFF"),
                    UiText::color("12:04", "#808080"),
                ]),
                UiText::join([
                    self.icon(GEM),
                    UiText::color(" You found a diamond!", "#55FFFF"),
                ]),
                UiText::join([
                    self.icon(STAR),
                    UiText::color(" New quest: The Deep Mine", "#FFD166"),
                ]),
                UiText::join([
                    self.icon(GAS),
                    UiText::color(" Gas rising in shaft 3", "#FFAA00"),
                ]),
            ],
            QUESTS => vec![
                UiText::join([
                    self.icon(STAR),
                    UiText::color(" Quests", "#FFD166").bold(),
                    UiText::color(" · chapter 2", "#808080"),
                ]),
                UiText::join([
                    UiText::color("[x] ", "#55FF55"),
                    UiText::plain("Find a diamond vein"),
                    UiText::color(" 1/1", "#808080"),
                ]),
                UiText::join([
                    UiText::color("[ ] ", "#FFAA00"),
                    UiText::plain("The Deep Mine"),
                    UiText::color(" 0/5", "#808080"),
                ]),
                UiText::join([
                    UiText::color("[ ] ", "#FFAA00"),
                    UiText::plain("Reach depth -64"),
                    UiText::color(" 0/1", "#808080"),
                ]),
            ],
            STYLES => {
                const RAINBOW: [u32; 6] =
                    [0xFF5555, 0xFFAA00, 0xFFFF55, 0x55FF55, 0x55FFFF, 0xAA55FF];
                let text = "RAINBOW GRADIENT";
                let chars: Vec<char> = text.chars().collect();
                let last = RAINBOW.len() as f32 - 1.0;
                let span = (chars.len().saturating_sub(1)).max(1) as f32;
                let gradient = UiText::join(chars.iter().enumerate().map(|(i, c)| {
                    let t = i as f32 / span * last;
                    let lo = t.floor() as usize;
                    let hi = (lo + 1).min(RAINBOW.len() - 1);
                    let mix = |shift: u32| {
                        let a = ((RAINBOW[lo] >> shift) & 0xFF) as f32;
                        let b = ((RAINBOW[hi] >> shift) & 0xFF) as f32;
                        (a + (b - a) * (t - lo as f32)) as u32 & 0xFF
                    };
                    UiText::color(
                        &c.to_string(),
                        &format!("#{:02X}{:02X}{:02X}", mix(16), mix(8), mix(0)),
                    )
                }));
                vec![
                    UiText::join([
                        UiText::plain("normal "),
                        UiText::plain("bold ").bold(),
                        UiText::plain("italic ").italic(),
                        UiText::plain("underlined ").underlined(),
                        UiText::plain("struck").strikethrough(),
                    ]),
                    UiText::join([
                        UiText::color("red ", "#FF5555"),
                        UiText::color("gold ", "#FFAA00"),
                        UiText::color("green ", "#55FF55"),
                        UiText::color("aqua ", "#55FFFF"),
                        UiText::color("blue", "#5555FF"),
                    ]),
                    gradient,
                    UiText::join([
                        UiText::color("custom font: ", "#A0A0A0"),
                        self.icon(STAR),
                        UiText::color(" · hex #12AB34", "#12AB34"),
                    ]),
                ]
            }
            LIMITS => {
                // More lines than fit: wrapping, wide glyphs, an empty line, then the cut.
                let mut out = Vec::new();
                for i in 1..=18u32 {
                    let row = match i {
                        9 => UiText::join([
                            UiText::color(&format!("{i:02} "), "#808080"),
                            UiText::color("wide glyphs: ", "#A0A0A0"),
                            UiText::plain("你好世界 日本語"),
                        ]),
                        12 => UiText::join([]),
                        i if i % 6 == 0 => UiText::join([
                            UiText::color(&format!("{i:02} "), "#808080"),
                            UiText::color(
                                "a long line that has to wrap at the configured width because it holds many words and none of them are short",
                                "#FFFFFF",
                            ),
                        ]),
                        _ => UiText::join([
                            UiText::color(&format!("{i:02} "), "#808080"),
                            UiText::color("short line", "#A0A0A0"),
                        ]),
                    };
                    out.push(row);
                }
                out
            }
            PANEL => vec![
                // One baked 160×10 PNG glyph: background, border and the word PANEL.
                self.icon(PANEL_ICON),
                UiText::color("one PNG glyph: background + frame + baked text", "#A0A0A0"),
                UiText::color(
                    "the HUD cannot draw a real background behind live text",
                    "#808080",
                ),
                UiText::join([
                    UiText::color("input: ", "#808080"),
                    UiText::color(&self.last_input(), "#FFFFFF"),
                    UiText::color(" · dialog: ", "#808080"),
                    UiText::color(&self.last_dialog(), "#FFFFFF"),
                ]),
            ],
            _ => {
                // STATUS
                let state = self
                    .ui
                    .hud
                    .map(|h| h.pack_state(player).name())
                    .unwrap_or("none");
                let loaded = state == "loaded";
                let hud_on = self.ui.hud.is_some_and(|h| h.hud_enabled(player));
                vec![
                    UiText::join([
                        self.icon(STAR),
                        UiText::color(" UI Gallery", "#FFD166").bold(),
                        UiText::color(" · HUD demo", "#A0A0A0"),
                    ]),
                    UiText::join([
                        UiText::color("pack: ", "#A0A0A0"),
                        UiText::color(state, if loaded { "#55FF55" } else { "#FFAA00" }),
                        UiText::color(" · hud: ", "#A0A0A0"),
                        UiText::color(if hud_on { "on" } else { "off" }, "#FFFFFF"),
                    ]),
                    UiText::join([
                        UiText::color("page ", "#808080"),
                        UiText::color(&format!("{}/{}", page + 1, PAGES.len()), "#FFFFFF"),
                        UiText::color(&format!(" · {}", PAGES[page]), "#55FFFF"),
                        UiText::color(" · /gallery next", "#808080"),
                    ]),
                    UiText::join([
                        UiText::color("widgets: ", "#808080"),
                        UiText::color("3", "#FFFFFF"),
                        UiText::color(" · icons: ", "#808080"),
                        UiText::color(&format!("{}", ICONS.len()), "#FFFFFF"),
                        UiText::color(" · time: ", "#808080"),
                        UiText::color(&format!("{seconds}s"), "#FFFFFF"),
                    ]),
                ]
            }
        }
    }

    fn main_widget(&self, player: Uuid) -> Widget {
        let mut widget = Widget::new().priority(10).fallback(Fallback::Actionbar);
        if self.page() == LIMITS {
            // The limits page fills the HUD: max_rows cuts the wrapped rows first.
            widget = widget.max_rows(16);
        }
        widget.lines(self.page_lines(player))
    }

    fn status_widget(&self, player: Uuid) -> Widget {
        Widget::new()
            .priority(-10)
            .fallback(Fallback::None)
            .line(self.status_line(player))
    }

    fn blink_widget(&self) -> Widget {
        Widget::new()
            .priority(-5)
            .visible(false)
            .fallback(Fallback::None)
            .line("blink widget: set_visible toggles me every 5 s")
    }

    fn on_join(&self, player: Uuid) {
        let Some(hud) = self.ui.hud else {
            return;
        };
        let main = self.main_widget(player);
        let status = self.status_widget(player);
        let blink = self.blink_widget();
        let show = |r: soulshale_ui_sdk::Result<bool>| match r {
            Ok(_) => "ok".to_owned(),
            Err(e) => format!("failed ({e})"),
        };
        let a = show(hud.set_widget(player, OWNER, "main", &main));
        let b = show(hud.set_widget(player, OWNER, "status", &status));
        let c = show(hud.set_widget(player, OWNER, "blink", &blink));
        soulshale_plugin::info!(
            "gallery: join {}: main {a}, status {b}, blink {c}",
            soulshale_ui_sdk::uuid_to_string(player),
        );
        if self.fx_on.load(Ordering::Relaxed) {
            self.apply_fx(player);
        }
    }

    fn on_leave(&self, player: Uuid) {
        if let Some(hud) = self.ui.hud {
            let _ = hud.clear_owner(player, OWNER);
        }
        // Drop the player from the canvas viewers (holders are added by the core anyway).
        if let Some(maps) = self.ui.map {
            let viewers = {
                let mut guard = lock(&self.canvas);
                if let Some(demo) = guard.as_mut() {
                    demo.viewers
                        .retain(|v| v.hi != player.hi || v.lo != player.lo);
                    Some((demo.map_id, demo.viewers.clone()))
                } else {
                    None
                }
            };
            if let Some((map_id, viewers)) = viewers {
                let _ = maps.viewers(OWNER, map_id, &viewers);
            }
        }
        soulshale_plugin::info!(
            "gallery: leave {}",
            soulshale_ui_sdk::uuid_to_string(player)
        );
    }

    fn tick(&self) {
        let seconds = self.seconds.fetch_add(1, Ordering::Relaxed) + 1;
        let Ok(players) = Player::online() else {
            return;
        };
        let show_blink = self.page() == LIMITS && (seconds / 5) % 2 == 0;
        let flip = self.blink_visible.swap(show_blink, Ordering::Relaxed) != show_blink;
        let fx_on = self.fx_on.load(Ordering::Relaxed);
        let log_measure = seconds % 10 == 0;
        for (index, player) in players.iter().enumerate() {
            let uuid = player.uuid();
            if let Some(hud) = self.ui.hud {
                let main = self.main_widget(uuid);
                let status = self.status_widget(uuid);
                if let Err(e) = hud.set_widget(uuid, OWNER, "main", &main) {
                    soulshale_plugin::debug!("gallery: refresh main: {e}");
                }
                if let Err(e) = hud.set_widget(uuid, OWNER, "status", &status) {
                    soulshale_plugin::debug!("gallery: refresh status: {e}");
                }
                if flip {
                    let _ = hud.set_visible(uuid, OWNER, "blink", show_blink);
                }
                if log_measure
                    && index == 0
                    && let Ok(m) = hud.measure(&self.page_lines(uuid), 0)
                {
                    soulshale_plugin::info!(
                        "gallery: measure page {}: rows {}, widest {} px, height {} px",
                        PAGES[self.page()],
                        m.rows,
                        m.widest_px,
                        m.height_px
                    );
                }
            }
            if fx_on {
                self.apply_fx(uuid);
            }
        }
    }

    // -----------------------------------------------------------------------------------------
    // FX demo

    fn apply_fx(&self, player: Uuid) {
        let Some(fx) = self.ui.fx else {
            return;
        };
        let seconds = self.seconds.load(Ordering::Relaxed);
        let name = Player::new(player)
            .name()
            .unwrap_or_else(|_| "?".to_owned());
        let sidebar = Sidebar::new(UiText::join([
            self.icon(STAR),
            UiText::color(" UI Gallery", "#FFD166").bold(),
        ]))
        .line(UiText::color("soulshale-ui-fx sidebar", "#808080"))
        .line(UiText::join([
            UiText::color("Player: ", "#A0A0A0"),
            UiText::color(&name, "#FFFFFF"),
        ]))
        .line(UiText::join([
            UiText::color("HUD page: ", "#A0A0A0"),
            UiText::color(
                &format!("{}/{} {}", self.page() + 1, PAGES.len(), PAGES[self.page()]),
                "#55FFFF",
            ),
        ]))
        .line(UiText::join([
            UiText::color("Time: ", "#A0A0A0"),
            UiText::color(&format!("{seconds}s"), "#FFFFFF"),
        ]))
        .line(UiText::color(
            "This is the right side of the screen",
            "#55FF55",
        ))
        .line(UiText::color("/gallery fx to stop", "#808080"));
        if let Err(e) = fx.sidebar(player, OWNER, &sidebar) {
            soulshale_plugin::debug!("gallery: sidebar: {e}");
        }
        let tab = Tab::new()
            .header(UiText::join([
                self.icon(STAR),
                UiText::color(" UI Gallery", "#FFD166").bold(),
            ]))
            .footer(UiText::color(
                &format!("fx demo · {seconds}s · sidebar + tab list via soulshale-ui-fx"),
                "#808080",
            ));
        if let Err(e) = fx.tab(player, OWNER, &tab) {
            soulshale_plugin::debug!("gallery: tab: {e}");
        }
    }

    fn fx_burst(&self, player: Uuid) {
        let Some(fx) = self.ui.fx else {
            return;
        };
        let title = Title::new(UiText::color("UI Gallery FX", "#FFD166").bold())
            .subtitle(UiText::color(
                "title + subtitle through soulshale-ui-fx",
                "#FFFFFF",
            ))
            .timing(5, 40, 10);
        let _ = fx.title(player, OWNER, &title);
        let toast = Toast::new(UiText::color("Toast!", "#55FF55").bold())
            .subtitle(UiText::color("a title with a sound", "#A0A0A0"))
            .sound("minecraft:entity.player.levelup");
        let _ = fx.toast(player, OWNER, &toast);
        let bar = ActionBar::new(UiText::color(
            "Action bar with a 60-tick TTL and priority 5",
            "#55FFFF",
        ))
        .priority(5)
        .ttl_ticks(60);
        let _ = fx.actionbar(player, OWNER, &bar);
        let _ = fx.sound(
            player,
            OWNER,
            &Sound::new("minecraft:entity.experience_orb.pickup")
                .source("ui")
                .pitch(1.3),
        );
        let _ = fx.particle(
            player,
            OWNER,
            &Particle::new("minecraft:happy_villager")
                .count(8)
                .spread(0.4, 0.4, 0.4)
                .speed(0.05),
        );
    }

    fn set_fx(&self, on: bool) {
        self.fx_on.store(on, Ordering::Relaxed);
        let players = Player::online().unwrap_or_default();
        if on {
            for player in players {
                let uuid = player.uuid();
                self.apply_fx(uuid);
                self.fx_burst(uuid);
            }
        } else if let Some(fx) = self.ui.fx {
            for player in players {
                let _ = fx.clear(player.uuid(), OWNER);
            }
        }
    }

    // -----------------------------------------------------------------------------------------
    // Paginated menu

    fn shop_spec(&self, page: usize, selected: Option<&str>) -> MenuSpec {
        let pages = CATALOG.len().div_ceil(SHOP_PER_PAGE);
        let page = page.min(pages - 1);
        let mut special: Vec<MenuSlot> = Vec::new();
        let start = page * SHOP_PER_PAGE;
        for (i, item) in CATALOG.iter().skip(start).take(SHOP_PER_PAGE).enumerate() {
            let mut slot = MenuSlot::new(10 + i as u32, item.item)
                .name(UiText::join([
                    self.icon(item.icon),
                    UiText::plain(" "),
                    UiText::color(item.name, "#FFD166").bold(),
                ]))
                .lore([
                    UiText::color(item.price, "#FFAA00"),
                    UiText::color(item.note, "#A0A0A0"),
                ])
                .button(format!("item:{}", item.key));
            if selected == Some(item.key) {
                slot = slot.glint(true);
            }
            special.push(slot);
        }
        special.push(
            MenuSlot::new(4, "minecraft:barrier")
                .name(UiText::color("Close", "#FF5555"))
                .button("close"),
        );
        special.push(
            MenuSlot::new(18, "minecraft:arrow")
                .name(UiText::color("Previous page", "#55FFFF"))
                .button("prev"),
        );
        special.push(
            MenuSlot::new(26, "minecraft:arrow")
                .name(UiText::color("Next page", "#55FFFF"))
                .button("next"),
        );
        let mut info = MenuSlot::new(22, "minecraft:paper")
            .name(UiText::color("Gallery Shop", "#55FFFF").bold())
            .lore([
                UiText::color(&format!("Page {}/{}", page + 1, pages), "#FFFFFF"),
                UiText::color("Click an item to select it", "#A0A0A0"),
                UiText::color("Prev / Next change the page", "#A0A0A0"),
            ]);
        if let Some(key) = selected
            && let Some(item) = CATALOG.iter().find(|i| i.key == key)
        {
            info = info.button("item:selected").lore([UiText::color(
                &format!("Selected: {}", item.name),
                "#55FF55",
            )]);
        }
        special.push(info);

        let used: BTreeSet<u32> = special.iter().map(|s| s.slot).collect();
        let mut all: Vec<MenuSlot> = Vec::new();
        for slot in 0..27u32 {
            if !used.contains(&slot) {
                all.push(
                    MenuSlot::new(slot, "minecraft:gray_stained_glass_pane")
                        .name(UiText::plain(" ")),
                );
            }
        }
        all.extend(special);
        MenuSpec::new("shop")
            .title(UiText::join([
                self.icon(GEM),
                UiText::color(&format!(" Gallery Shop {}/{}", page + 1, pages), "#FFD166").bold(),
            ]))
            .context(format!("page={page};selected={}", selected.unwrap_or("")))
            .layout("generic_9x3")
            .slots(all)
    }

    fn shop_update(&self, player: Uuid, session: Session, page: usize, selected: Option<&str>) {
        let Some(menus) = self.ui.menu else {
            return;
        };
        let spec = self.shop_spec(page, selected);
        if let Err(e) = menus.update(player, OWNER, session, &spec) {
            soulshale_plugin::warn!("gallery: shop update failed: {e}");
        }
    }

    fn handle_click(&self, click: MenuClick) {
        if click.owner != OWNER {
            return;
        }
        soulshale_plugin::info!(
            "gallery: menu_click menu={} session={} slot={} button={:?} click={} mouse={} context={:?}",
            click.menu,
            click.session.0,
            click.slot,
            click.button,
            click.click,
            click.mouse,
            click.context
        );
        if click.menu != "shop" {
            return;
        }
        let pages = CATALOG.len().div_ceil(SHOP_PER_PAGE);
        let mut page = 0usize;
        let mut selected: Option<String> = None;
        for part in click.context.split(';') {
            if let Some(v) = part.strip_prefix("page=") {
                page = v.parse().unwrap_or(0);
            } else if let Some(v) = part.strip_prefix("selected=")
                && !v.is_empty()
            {
                selected = Some(v.to_owned());
            }
        }
        let page = page.min(pages - 1);
        match click.button.as_deref() {
            Some("prev") => {
                let next = (page + pages - 1) % pages;
                self.shop_update(click.player, click.session, next, selected.as_deref());
            }
            Some("next") => {
                let next = (page + 1) % pages;
                self.shop_update(click.player, click.session, next, selected.as_deref());
            }
            Some("close") => {
                if let Some(menus) = self.ui.menu
                    && let Err(e) = menus.close(click.player, OWNER, click.session)
                {
                    soulshale_plugin::warn!("gallery: close failed: {e}");
                }
            }
            Some(button) if button.starts_with("item:") => {
                let key = &button["item:".len()..];
                let Some(item) = CATALOG.iter().find(|i| i.key == key) else {
                    return;
                };
                self.shop_update(click.player, click.session, page, Some(key));
                if let Some(fx) = self.ui.fx {
                    let toast = Toast::new(UiText::join([
                        self.icon(item.icon),
                        UiText::plain(" "),
                        UiText::color(item.name, "#FFD166").bold(),
                    ]))
                    .style(ToastStyle::ActionBar)
                    .sound("minecraft:ui.button.click")
                    .timing(0, 30, 5);
                    let _ = fx.toast(click.player, OWNER, &toast);
                    let _ = fx.particle(
                        click.player,
                        OWNER,
                        &Particle::new("minecraft:happy_villager")
                            .count(4)
                            .spread(0.3, 0.3, 0.3),
                    );
                }
            }
            _ => {
                if let Some(fx) = self.ui.fx {
                    let toast = Toast::new(UiText::color(
                        &format!(
                            "slot {} · {} · mouse {}",
                            click.slot, click.click, click.mouse
                        ),
                        "#A0A0A0",
                    ))
                    .style(ToastStyle::ActionBar)
                    .sound("")
                    .timing(0, 20, 5);
                    let _ = fx.toast(click.player, OWNER, &toast);
                }
            }
        }
    }

    fn handle_close(&self, close: MenuClose) {
        if close.owner != OWNER {
            return;
        }
        soulshale_plugin::info!(
            "gallery: menu_close menu={} session={} kind={} reason={} context={:?}",
            close.menu,
            close.session.0,
            close.kind,
            close.reason,
            close.context
        );
        if close.menu == "shop"
            && (close.reason == "player" || close.reason == "plugin")
            && let Some(fx) = self.ui.fx
        {
            let toast = Toast::new(UiText::color(
                &format!("Menu closed ({})", close.reason),
                "#A0A0A0",
            ))
            .style(ToastStyle::ActionBar)
            .sound("minecraft:ui.button.click")
            .timing(0, 25, 5);
            let _ = fx.toast(close.player, OWNER, &toast);
        }
    }

    fn handle_submit(&self, submit: MenuSubmit) {
        if submit.owner != OWNER || submit.menu != "input" {
            return;
        }
        soulshale_plugin::info!(
            "gallery: menu_submit menu={} session={} value={:?}",
            submit.menu,
            submit.session.0,
            submit.value
        );
        *lock(&self.last_input) = submit.value.clone();
        let _ = Player::new(submit.player)
            .send(Text::plain(format!("UI Gallery input: {}", submit.value)));
        if let Some(fx) = self.ui.fx {
            let toast = Toast::new(UiText::color("Input received", "#55FF55").bold())
                .subtitle(UiText::color(
                    if submit.value.is_empty() {
                        "(empty)"
                    } else {
                        &submit.value
                    },
                    "#FFFFFF",
                ))
                .sound("minecraft:entity.player.levelup");
            let _ = fx.toast(submit.player, OWNER, &toast);
        }
    }

    fn announce_dialog(&self) -> DialogSpec {
        DialogSpec::new("announce")
            .title(UiText::join([
                self.icon(STAR),
                UiText::color(" Broadcast", "#FFD166").bold(),
            ]))
            .context("announce-demo")
            .line(UiText::color(
                "Compose a short announcement. The button sends every input back in one dialog_action event.",
                "#A0A0A0",
            ))
            .text_input("title", UiText::color("Title", "#FFFFFF"), "Server event", Some(32))
            .bool_input("loud", UiText::color("Bold title", "#FFFFFF"), true)
            .option_input(
                "color",
                UiText::color("Color", "#FFFFFF"),
                &[("gold", "Gold"), ("aqua", "Aqua"), ("green", "Green"), ("red", "Red")],
                Some("gold"),
            )
            .number_input(
                "seconds",
                UiText::color("Show for (seconds)", "#FFFFFF"),
                1.0,
                30.0,
                Some(1.0),
                Some(5.0),
            )
            .actions([
                DialogButton::new("apply", UiText::color("Apply", "#55FF55"))
                    .tooltip(UiText::plain("Show the announcement as a toast")),
                DialogButton::new("cancel", UiText::color("Cancel", "#FF5555")),
            ])
            .can_close_with_escape(true)
            .after_action(AfterAction::Close)
    }

    fn confirm_dialog(&self) -> DialogSpec {
        DialogSpec::new("confirm")
            .dialog_type(DialogType::Confirmation)
            .title(UiText::color("Clear demo state?", "#FFD166").bold())
            .context("confirm-demo")
            .line(UiText::color(
                "Resets the stored last input and dialog values shown on the HUD panel page.",
                "#A0A0A0",
            ))
            .yes_no(
                DialogButton::new("clear", UiText::color("Clear", "#FF5555")),
                DialogButton::new("keep", UiText::color("Keep", "#55FF55")),
            )
            .after_action(AfterAction::Close)
    }

    fn handle_dialog(&self, action: DialogAction) {
        if action.owner != OWNER {
            return;
        }
        soulshale_plugin::info!(
            "gallery: dialog_action dialog={} session={} action={} inputs={}",
            action.dialog,
            action.session.0,
            action.action,
            action.inputs
        );
        match action.dialog.as_str() {
            "announce" => match action.action.as_str() {
                "apply" => {
                    let title = action
                        .inputs
                        .get("title")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("")
                        .trim()
                        .to_owned();
                    let loud = action
                        .inputs
                        .get("loud")
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or(false);
                    let color_name = action
                        .inputs
                        .get("color")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("gold");
                    let color = match color_name {
                        "gold" => "#FFD166",
                        "aqua" => "#55FFFF",
                        "green" => "#55FF55",
                        "red" => "#FF5555",
                        _ => "#FFFFFF",
                    };
                    let seconds = action
                        .inputs
                        .get("seconds")
                        .and_then(serde_json::Value::as_f64)
                        .unwrap_or(5.0)
                        .round()
                        .clamp(1.0, 30.0) as i64;
                    let shown = if title.is_empty() {
                        "(empty)".to_owned()
                    } else {
                        title.clone()
                    };
                    let mut text = UiText::color(&shown, color);
                    if loud {
                        text = text.bold();
                    }
                    *lock(&self.last_dialog) = format!(
                        "{shown} [{color_name}{}] {seconds}s",
                        if loud { ", bold" } else { "" }
                    );
                    if let Some(fx) = self.ui.fx {
                        let toast = Toast::new(text)
                            .subtitle(UiText::color(
                                &format!("dialog action · shown for {seconds}s"),
                                "#A0A0A0",
                            ))
                            .sound("minecraft:entity.player.levelup")
                            .timing(5, (seconds * 20) as i32, 10);
                        let _ = fx.toast(action.player, OWNER, &toast);
                        let _ = fx.sound(
                            action.player,
                            OWNER,
                            &Sound::new("minecraft:ui.toast.challenge_complete").source("ui"),
                        );
                    }
                }
                "cancel" => {
                    if let Some(fx) = self.ui.fx {
                        let toast = Toast::new(UiText::color("Announcement cancelled", "#A0A0A0"))
                            .style(ToastStyle::ActionBar)
                            .sound("minecraft:ui.button.click")
                            .timing(0, 30, 5);
                        let _ = fx.toast(action.player, OWNER, &toast);
                    }
                }
                _ => {}
            },
            "confirm" => {
                let cleared = action.action == "clear";
                if cleared {
                    lock(&self.last_input).clear();
                    lock(&self.last_dialog).clear();
                }
                if let Some(fx) = self.ui.fx {
                    let toast = Toast::new(UiText::color(
                        if cleared {
                            "Demo state cleared"
                        } else {
                            "Kept the demo state"
                        },
                        "#FFFFFF",
                    ))
                    .style(ToastStyle::ActionBar)
                    .sound("minecraft:ui.button.click")
                    .timing(0, 30, 5);
                    let _ = fx.toast(action.player, OWNER, &toast);
                }
            }
            _ => {}
        }
    }

    // -----------------------------------------------------------------------------------------
    // Map canvas demo

    fn canvas_start(&self, player: Uuid) -> std::result::Result<String, String> {
        let Some(maps) = self.ui.map else {
            return Err("no soulshale-ui-map service".to_owned());
        };
        let (map_id, viewers) = {
            let mut guard = lock(&self.canvas);
            if guard.is_none() {
                let map_id = maps
                    .create(OWNER, &MapSpec::new().locked(true))
                    .map_err(|e| format!("create map: {e}"))?;
                *guard = Some(CanvasDemo {
                    map_id,
                    canvas: Canvas::new(),
                    frame: 0,
                    viewers: Vec::new(),
                    started: false,
                });
            }
            let demo = guard.as_mut().expect("just inserted");
            if !demo
                .viewers
                .iter()
                .any(|v| v.hi == player.hi && v.lo == player.lo)
            {
                demo.viewers.push(player);
            }
            (demo.map_id, demo.viewers.clone())
        };
        maps.viewers(OWNER, map_id, &viewers)
            .map_err(|e| e.to_string())?;
        // Put the filled map in the player's main hand on their owner (a command's context
        // does not own the player entity).
        let stack = ItemStack::of("minecraft:filled_map", 1)
            .map_err(|e| e.to_string())?
            .with_name(&Text::plain("UI Gallery canvas"))
            .map_err(|e| e.to_string())?;
        stack
            .set_component("minecraft:map_id", &map_id.to_string())
            .map_err(|e| e.to_string())?;
        soulshale_plugin::scheduler::run_on(Owner::of_entity(player), 0, move |ctx| {
            if let Err(e) = ctx
                .player(player)
                .entity()
                .set_slot("weapon.mainhand", &stack)
            {
                soulshale_plugin::warn!("gallery: cannot put the canvas map in the hand: {e}");
            }
            Ok(())
        })
        .map_err(|e| e.to_string())?;
        self.render_canvas();
        Ok(format!(
            "Canvas map #{map_id} is in your main hand at 5 fps (/gallery canvas stop stops it)"
        ))
    }

    fn canvas_stop(&self) -> bool {
        let demo = lock(&self.canvas).take();
        match demo {
            Some(demo) => {
                if let Some(maps) = self.ui.map {
                    let _ = maps.destroy(OWNER, demo.map_id);
                }
                true
            }
            None => false,
        }
    }

    fn render_canvas(&self) {
        let Some(maps) = self.ui.map else {
            return;
        };
        let seconds = self.seconds.load(Ordering::Relaxed);
        let mut guard = lock(&self.canvas);
        let Some(demo) = guard.as_mut() else {
            return;
        };
        draw_canvas(demo, seconds, gem_image());
        let cursor = {
            // The cursor sweeps along the free strip between the dynamic band and the icon.
            let angle = demo.frame as f32 * 0.22;
            let px = (64.0 + 50.0 * angle.sin()) as u32;
            Cursor::at_pixel(px, 76)
                .rotation(((demo.frame * 2) % 16) as u32)
                .name(UiText::plain("gallery"))
        };
        let _ = maps.cursors(OWNER, demo.map_id, std::slice::from_ref(&cursor));
        if let Err(e) = demo.canvas.flush(&maps, OWNER, demo.map_id) {
            soulshale_plugin::debug!("gallery: canvas flush: {e}");
        }
    }
}

/// Paints the canvas: every frame redraws the static parts once and then only the dynamic band
/// (so `present` sends a 120×52 dirty rectangle, not the whole 128×128 map).
fn draw_canvas(demo: &mut CanvasDemo, seconds: u64, gem: &Image) {
    let bg = Color::hex(0x101820);
    let band = Color::hex(0x1B2B44);
    let gold = Color::hex(0xFFD166);
    if !demo.started {
        demo.canvas.clear(bg);
        demo.canvas.frame(0, 0, 128, 128, 2, gold);
        demo.canvas.fill_rect(2, 2, 124, 16, Color::hex(0x243A5E));
        demo.canvas
            .text_centered(6, "SOULSHALE UI", Color::WHITE, 1);
        // Static picture: the gem icon decoded from PNG and drawn scaled to 24×24.
        demo.canvas.image(8, 82, 24, 24, gem);
        demo.canvas.frame(7, 81, 26, 26, 1, gold);
        demo.canvas.text(38, 86, "gem.png", Color::WHITE, 1);
        demo.canvas
            .text(38, 96, "Image::from_png", Color::hex(0xA0A0A0), 1);
        demo.canvas
            .text_centered(114, "dirty rect + cursor", Color::hex(0x808080), 1);
        demo.started = true;
    }
    // Dynamic band: (4, 22) 120×48 — erased and redrawn each frame.
    demo.canvas.fill_rect(4, 22, 120, 48, band);
    let frame = demo.frame;
    let gas = 0.5 + 0.4 * (frame as f32 * 0.35).sin();
    let hp = 0.55 + 0.35 * (frame as f32 * 0.22).cos();
    demo.canvas.text(
        8,
        24,
        &format!("T+{:03}s  frame {:03}", seconds % 1000, frame % 1000),
        gold,
        1,
    );
    demo.canvas.text(8, 35, "GAS", Color::WHITE, 1);
    demo.canvas.progress(
        34,
        35,
        86,
        8,
        gas,
        Color::hex(0x2B3B55),
        if gas > 0.78 { Color::RED } else { Color::GREEN },
    );
    demo.canvas.text(8, 47, "HP", Color::WHITE, 1);
    demo.canvas.progress(
        34,
        47,
        86,
        8,
        hp,
        Color::hex(0x2B3B55),
        Color::hex(0xFF5555),
    );
    demo.canvas.text(
        8,
        61,
        &format!(
            "GAS {:>3}%  HP {:>3}%",
            (gas * 100.0) as u32,
            (hp * 100.0) as u32
        ),
        Color::AQUA,
        1,
    );
    demo.frame = demo.frame.wrapping_add(1);
}

// ---------------------------------------------------------------------------------------------
// Plugin

pub struct Plugin {
    state: Mutex<Option<Arc<State>>>,
    tasks: Mutex<Vec<TaskId>>,
}

impl Plugin {
    fn state(&self) -> Option<Arc<State>> {
        lock(&self.state).clone()
    }
}

fn reply(inv: &Invocation<'_>, message: impl Into<String>) -> Result<()> {
    inv.reply(&Text::plain(message.into()))
}

fn switch_page(plugin: &Plugin, inv: &Invocation<'_>, page: usize) -> Result<i32> {
    if let Some(state) = plugin.state() {
        state.page.store(page as u64, Ordering::Relaxed);
    }
    reply(
        inv,
        format!(
            "UI Gallery page {}: {} (see it in the HUD)",
            page + 1,
            PAGES[page]
        ),
    )?;
    Ok(1)
}

fn page_literal(name: &'static str, page: usize) -> Command<Plugin, Concurrent> {
    Command::<Plugin, Concurrent>::literal(name)
        .executes(move |plugin, _ctx, inv| switch_page(plugin, inv, page))
}

fn need_state(plugin: &Plugin, inv: &Invocation<'_>) -> Result<Option<Arc<State>>> {
    let state = plugin.state();
    if state.is_none() {
        reply(inv, "UI gallery is not running")?;
    }
    Ok(state)
}

pub(crate) fn gallery_command() -> Command<Plugin, Concurrent> {
    Command::<Plugin, Concurrent>::literal("gallery")
        .requires("soulshale-ui-gallery.use")
        .executes(|plugin, _ctx, inv| {
            let page = plugin.state().map_or(0, |s| s.page());
            reply(
                inv,
                format!(
                    "UI Gallery page {}/{}: {} · pages: {} · commands: next, prev, hud, menu, input, dialog, confirm, fx, close, canvas [stop]",
                    page + 1,
                    PAGES.len(),
                    PAGES[page],
                    PAGES.join(", ")
                ),
            )?;
            Ok(1)
        })
        .then(Command::<Plugin, Concurrent>::literal("next").executes(|plugin, _ctx, inv| {
            let page = plugin.state().map_or(0, |s| s.page());
            switch_page(plugin, inv, (page + 1) % PAGES.len())
        }))
        .then(Command::<Plugin, Concurrent>::literal("prev").executes(|plugin, _ctx, inv| {
            let page = plugin.state().map_or(0, |s| s.page());
            switch_page(plugin, inv, (page + PAGES.len() - 1) % PAGES.len())
        }))
        .then(page_literal("status", STATUS))
        .then(page_literal("mining", MINING))
        .then(page_literal("map", MAP))
        .then(page_literal("chat", CHAT))
        .then(page_literal("notices", NOTICES))
        .then(page_literal("quests", QUESTS))
        .then(page_literal("styles", STYLES))
        .then(page_literal("limits", LIMITS))
        .then(page_literal("panel", PANEL))
        .then(
            Command::<Plugin, Concurrent>::literal("hud").executes(|plugin, _ctx, inv| {
                let player = inv.player()?.uuid();
                let Some(state) = need_state(plugin, inv)? else {
                    return Ok(0);
                };
                let Some(hud) = state.ui.hud else {
                    reply(inv, "HUD service is not available")?;
                    return Ok(0);
                };
                let enabled = !hud.hud_enabled(player);
                match hud.set_hud_enabled(player, enabled) {
                    Ok(_) => reply(
                        inv,
                        format!("HUD {}", if enabled { "enabled" } else { "disabled" }),
                    )?,
                    Err(e) => reply(inv, format!("HUD switch failed: {e}"))?,
                }
                Ok(1)
            }),
        )
        .then(
            Command::<Plugin, Concurrent>::literal("menu").executes(|plugin, _ctx, inv| {
                let player = inv.player()?.uuid();
                let Some(state) = need_state(plugin, inv)? else {
                    return Ok(0);
                };
                let Some(menus) = state.ui.menu else {
                    reply(inv, "Menu service is not available")?;
                    return Ok(0);
                };
                let spec = state.shop_spec(0, None);
                match menus.open(player, OWNER, &spec) {
                    Ok(session) => reply(
                        inv,
                        format!("Opened the Gallery Shop menu (session #{})", session.0),
                    )?,
                    Err(e) => reply(inv, format!("Cannot open the menu: {e}"))?,
                }
                Ok(1)
            }),
        )
        .then(
            Command::<Plugin, Concurrent>::literal("input").executes(|plugin, _ctx, inv| {
                let player = inv.player()?.uuid();
                let Some(state) = need_state(plugin, inv)? else {
                    return Ok(0);
                };
                let Some(menus) = state.ui.menu else {
                    reply(inv, "Menu service is not available")?;
                    return Ok(0);
                };
                let spec = InputSpec::new("input")
                    .title(UiText::color("Gallery input: type a name", "#FFD166"))
                    .context("input-demo");
                match menus.open_input(player, OWNER, &spec) {
                    Ok(session) => reply(
                        inv,
                        format!(
                            "Rename the paper in the anvil and click the result (session #{})",
                            session.0
                        ),
                    )?,
                    Err(e) => reply(inv, format!("Cannot open the input prompt: {e}"))?,
                }
                Ok(1)
            }),
        )
        .then(
            Command::<Plugin, Concurrent>::literal("dialog").executes(|plugin, _ctx, inv| {
                let player = inv.player()?.uuid();
                let Some(state) = need_state(plugin, inv)? else {
                    return Ok(0);
                };
                let Some(menus) = state.ui.menu else {
                    reply(inv, "Menu service is not available")?;
                    return Ok(0);
                };
                let spec = state.announce_dialog();
                match menus.open_dialog(player, OWNER, &spec) {
                    Ok(session) => reply(
                        inv,
                        format!("Opened a native dialog (session #{})", session.0),
                    )?,
                    Err(e) => reply(inv, format!("Cannot open the dialog: {e}"))?,
                }
                Ok(1)
            }),
        )
        .then(
            Command::<Plugin, Concurrent>::literal("confirm").executes(|plugin, _ctx, inv| {
                let player = inv.player()?.uuid();
                let Some(state) = need_state(plugin, inv)? else {
                    return Ok(0);
                };
                let Some(menus) = state.ui.menu else {
                    reply(inv, "Menu service is not available")?;
                    return Ok(0);
                };
                let spec = state.confirm_dialog();
                match menus.open_dialog(player, OWNER, &spec) {
                    Ok(session) => reply(
                        inv,
                        format!("Opened a confirmation dialog (session #{})", session.0),
                    )?,
                    Err(e) => reply(inv, format!("Cannot open the dialog: {e}"))?,
                }
                Ok(1)
            }),
        )
        .then(
            Command::<Plugin, Concurrent>::literal("close").executes(|plugin, _ctx, inv| {
                let player = inv.player()?.uuid();
                let Some(state) = need_state(plugin, inv)? else {
                    return Ok(0);
                };
                let Some(menus) = state.ui.menu else {
                    reply(inv, "Menu service is not available")?;
                    return Ok(0);
                };
                match menus.close_owner(player, OWNER) {
                    Ok(changed) => reply(
                        inv,
                        if changed {
                            "Closed the gallery session"
                        } else {
                            "No gallery session is open"
                        },
                    )?,
                    Err(e) => reply(inv, format!("Close failed: {e}"))?,
                }
                Ok(1)
            }),
        )
        .then(
            Command::<Plugin, Concurrent>::literal("fx").executes(|plugin, _ctx, inv| {
                let Some(state) = need_state(plugin, inv)? else {
                    return Ok(0);
                };
                if state.ui.fx.is_none() {
                    reply(inv, "FX service is not available")?;
                    return Ok(0);
                }
                let on = !state.fx_on.load(Ordering::Relaxed);
                state.set_fx(on);
                reply(
                    inv,
                    if on {
                        "FX demo on: title, toast, sound, particles, action bar (3 s), sidebar and tab list"
                    } else {
                        "FX demo off: action bar, sidebar and tab list cleared"
                    },
                )?;
                Ok(1)
            }),
        )
        .then(
            Command::<Plugin, Concurrent>::literal("canvas")
                .executes(|plugin, _ctx, inv| {
                    let player = inv.player()?;
                    let Some(state) = need_state(plugin, inv)? else {
                        return Ok(0);
                    };
                    match state.canvas_start(player.uuid()) {
                        Ok(msg) => reply(inv, msg)?,
                        Err(e) => reply(inv, format!("Canvas failed: {e}"))?,
                    }
                    Ok(1)
                })
                .then(
                    Command::<Plugin, Concurrent>::literal("stop").executes(|plugin, _ctx, inv| {
                        let Some(state) = need_state(plugin, inv)? else {
                            return Ok(0);
                        };
                        if state.canvas_stop() {
                            reply(inv, "Canvas stopped and the map session was released")?;
                        } else {
                            reply(inv, "No canvas is running")?;
                        }
                        Ok(1)
                    }),
                ),
        )
}

impl ConcurrentPlugin for Plugin {
    fn load(load: &mut Load<Self, Concurrent>) -> Result<Self> {
        load.on::<event::PlayerJoin>().handle(|this, _ctx, e| {
            if let Some(state) = this.state() {
                state.on_join(e.player());
            }
            Ok(())
        })?;
        load.on::<event::PlayerLeave>().handle(|this, _ctx, e| {
            if let Some(state) = this.state() {
                state.on_leave(e.player());
            }
            Ok(())
        })?;
        load.on_custom("soulshale-ui:menu_click")?
            .handle(|this, _ctx, e| {
                if let Some(state) = this.state()
                    && let Ok(text) = std::str::from_utf8(e.data())
                    && let Some(click) = MenuClick::parse(text)
                {
                    state.handle_click(click);
                }
                Ok(())
            })?;
        load.on_custom("soulshale-ui:menu_close")?
            .handle(|this, _ctx, e| {
                if let Some(state) = this.state()
                    && let Ok(text) = std::str::from_utf8(e.data())
                    && let Some(close) = MenuClose::parse(text)
                {
                    state.handle_close(close);
                }
                Ok(())
            })?;
        load.on_custom("soulshale-ui:menu_submit")?
            .handle(|this, _ctx, e| {
                if let Some(state) = this.state()
                    && let Ok(text) = std::str::from_utf8(e.data())
                    && let Some(submit) = MenuSubmit::parse(text)
                {
                    state.handle_submit(submit);
                }
                Ok(())
            })?;
        load.on_custom("soulshale-ui:dialog_action")?
            .handle(|this, _ctx, e| {
                if let Some(state) = this.state()
                    && let Ok(text) = std::str::from_utf8(e.data())
                    && let Some(action) = DialogAction::parse(text)
                {
                    state.handle_dialog(action);
                }
                Ok(())
            })?;
        load.permission("soulshale-ui-gallery.use", PermissionDefault::True)?;
        load.command(gallery_command())?;
        Ok(Plugin {
            state: Mutex::new(None),
            tasks: Mutex::new(Vec::new()),
        })
    }

    fn enable(&self, _ctx: &Ctx<'_>) -> Result<()> {
        let ui = SoulUi::find();
        let state = Arc::new(State {
            ui,
            seconds: AtomicU64::new(0),
            page: AtomicU64::new(0),
            blink_visible: AtomicBool::new(true),
            icons: Mutex::new(Vec::new()),
            last_input: Mutex::new(String::new()),
            last_dialog: Mutex::new(String::new()),
            fx_on: AtomicBool::new(false),
            canvas: Mutex::new(None),
        });
        soulshale_plugin::info!(
            "gallery: services: pack {}, hud {}, icons {}, fx {}, menu {}, map {}",
            ui.pack.is_some(),
            ui.hud.is_some(),
            ui.icons.is_some(),
            ui.fx.is_some(),
            ui.menu.is_some(),
            ui.map.is_some()
        );
        // Register the icons and a pack file once.
        if let Some(icons) = ui.icons {
            for (name, png, height) in ICONS {
                match icons.register(OWNER, ICON_FONT, name, png, height) {
                    Ok(icon) => {
                        soulshale_plugin::info!(
                            "gallery: icon {name}: U+{:04X} (changed: {})",
                            icon.codepoint,
                            icon.changed
                        );
                        lock(&state.icons).push(icon.ch);
                    }
                    Err(e) => {
                        soulshale_plugin::warn!("gallery: cannot register icon {name}: {e}");
                        lock(&state.icons).push('?');
                    }
                }
            }
        }
        if let Some(pack) = ui.pack {
            let files: [(&str, &[u8]); 1] = [(
                "assets/soulshale-ui-gallery/readme.txt",
                b"UI gallery: a file from the test consumer.\n",
            )];
            if let Err(e) = pack.put(OWNER, &files) {
                soulshale_plugin::warn!("gallery: pack put failed: {e}");
            }
        }
        *lock(&self.state) = Some(Arc::clone(&state));
        let tick_state = Arc::clone(&state);
        let tick = scheduler::every(Owner::Global, 20, 20, move |_ctx| {
            tick_state.tick();
            Ok(())
        })?;
        let canvas_state = Arc::clone(&state);
        let canvas = scheduler::every(Owner::Global, 4, 4, move |_ctx| {
            canvas_state.render_canvas();
            Ok(())
        })?;
        *lock(&self.tasks) = vec![tick, canvas];
        Ok(())
    }

    fn disable(&self, _ctx: &Ctx<'_>) -> Result<()> {
        for task in lock(&self.tasks).drain(..) {
            let _ = task.cancel();
        }
        if let Some(state) = self.state() {
            let players = Player::online().unwrap_or_default();
            for player in players {
                let uuid = player.uuid();
                if let Some(hud) = state.ui.hud {
                    let _ = hud.clear_owner(uuid, OWNER);
                }
                if let Some(fx) = state.ui.fx {
                    let _ = fx.clear(uuid, OWNER);
                }
                if let Some(menus) = state.ui.menu {
                    let _ = menus.close_owner(uuid, OWNER);
                }
            }
            state.canvas_stop();
        }
        *lock(&self.state) = None;
        Ok(())
    }
}

soulshale_plugin::export_plugin!(concurrent Plugin);
