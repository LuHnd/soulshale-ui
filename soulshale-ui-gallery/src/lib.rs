//! UI gallery: a test consumer of the Soulshale UI core, built on the `soulshale-ui-sdk` crate.
//!
//! HUD pages (`/gallery next`, `/gallery <page>`) draw a 250×60 card from six 250×10 strip
//! glyphs with five live text rows on top of it; the other commands show the rest of the UI core:
//!
//! - `/gallery menu` — a paginated 9×6 chest menu with custom item models, icons in names and
//!   lore, buttons and in-place `update` on every click;
//! - `/gallery input` — an anvil text prompt (`menu_submit`);
//! - `/gallery dialog` and `/gallery confirm` — native dialogs with text, boolean, option and
//!   number inputs, and notice/confirmation buttons (`dialog_action`);
//! - `/gallery fx` — title, sound, action bar with TTL, sidebar scoreboard and tab list
//!   header/footer;
//! - `/gallery canvas` — a 128×128 map item drawn at 5 fps with dirty rectangles and cursors.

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

macro_rules! png {
    ($name:literal) => {
        include_bytes!(concat!("../assets/", $name))
    };
}

// ---------------------------------------------------------------------------------------------
// Palette

const GOLD: &str = "#FFD166";
const AQUA: &str = "#5CE1E6";
const GREEN: &str = "#7AE582";
const RED: &str = "#FF6B6B";
const ORANGE: &str = "#FFA94D";
const VIOLET: &str = "#C19CFF";
const BLUE: &str = "#7AA2F7";
const WHITE: &str = "#F2F5FF";
const SOFT: &str = "#B8C2E0";
const DIM: &str = "#7C88AD";
const BAR_EMPTY: &str = "#3A4568";

// ---------------------------------------------------------------------------------------------
// Embedded assets

/// The bitmap glyphs of the `icons` font, in registration order: `(name, png, height, ascent)`.
///
/// The first sixteen are 10×10 glyphs for lines and tooltips, and `logo` is a 216×28 wordmark
/// registered at 7 px (titles draw text at 4×, so it is 84 px tall and exactly 3 px per art
/// pixel on a GUI scale 3 client).
/// Each HUD card is six 250×10 strips, one per HUD row: a per-page header strip (`head_*`) and
/// five shared body strips (`body_1`..`body_5`). The strips use ascent 7, so a strip starts at
/// the top of its line and the six strips of consecutive rows tile a 250×60 card without gaps.
/// Each row joins its strip with 249 px of negative space and then the live text, which draws
/// on top of the strip from its left edge.
const ICONS: [(&str, &[u8], u32, u32); 30] = [
    ("gem", png!("icons/gem.png"), 10, 9),
    ("sapphire", png!("icons/sapphire.png"), 10, 9),
    ("heart", png!("icons/heart.png"), 10, 9),
    ("star", png!("icons/star.png"), 10, 9),
    ("alert", png!("icons/alert.png"), 10, 9),
    ("coin", png!("icons/coin.png"), 10, 9),
    ("gas", png!("icons/gas.png"), 10, 9),
    ("pickaxe", png!("icons/pickaxe.png"), 10, 9),
    ("clock", png!("icons/clock.png"), 10, 9),
    ("bolt", png!("icons/bolt.png"), 10, 9),
    ("shield", png!("icons/shield.png"), 10, 9),
    ("skull", png!("icons/skull.png"), 10, 9),
    ("crown", png!("icons/crown.png"), 10, 9),
    ("key", png!("icons/key.png"), 10, 9),
    ("flame", png!("icons/flame.png"), 10, 9),
    ("scroll", png!("icons/scroll.png"), 10, 9),
    ("logo", png!("logo.png"), 7, 6),
    ("head_status", png!("cards/head_status.png"), 10, 7),
    ("head_mining", png!("cards/head_mining.png"), 10, 7),
    ("head_map", png!("cards/head_map.png"), 10, 7),
    ("head_chat", png!("cards/head_chat.png"), 10, 7),
    ("head_notices", png!("cards/head_notices.png"), 10, 7),
    ("head_quests", png!("cards/head_quests.png"), 10, 7),
    ("head_styles", png!("cards/head_styles.png"), 10, 7),
    ("head_panel", png!("cards/head_panel.png"), 10, 7),
    ("body_1", png!("cards/body_1.png"), 10, 7),
    ("body_2", png!("cards/body_2.png"), 10, 7),
    ("body_3", png!("cards/body_3.png"), 10, 7),
    ("body_4", png!("cards/body_4.png"), 10, 7),
    ("body_5", png!("cards/body_5.png"), 10, 7),
];
const GEM: usize = 0;
const SAPPHIRE: usize = 1;
const HEART: usize = 2;
const STAR: usize = 3;
const ALERT: usize = 4;
const COIN: usize = 5;
const GAS: usize = 6;
const PICKAXE: usize = 7;
const CLOCK: usize = 8;
const BOLT: usize = 9;
const SHIELD: usize = 10;
const SKULL: usize = 11;
const CROWN: usize = 12;
const KEY: usize = 13;
const FLAME: usize = 14;
const SCROLL: usize = 15;
const LOGO: usize = 16;
const HEAD_STATUS: usize = 17;
const HEAD_MINING: usize = 18;
const HEAD_MAP: usize = 19;
const HEAD_CHAT: usize = 20;
const HEAD_NOTICES: usize = 21;
const HEAD_QUESTS: usize = 22;
const HEAD_STYLES: usize = 23;
const HEAD_PANEL: usize = 24;
/// The five body strips shared by every card (rows 1..=5 of the card).
const BODY: [usize; 5] = [25, 26, 27, 28, 29];
/// Space-font characters moving the cursor back 249 px: -(128+64+32+16+8+1).
const BACK_249: &str = "\u{E007}\u{E006}\u{E005}\u{E004}\u{E003}\u{E000}";
/// The core's negative-space font (`assets/soulshale-ui/font/space.json`).
const SPACE_FONT: &str = "soulshale-ui:space";

/// Negative space cancelling a card strip's 249 px advance, so the row's live text starts at
/// the strip's left edge and draws on top of it.
fn strip_back() -> UiText {
    UiText::plain(BACK_249).font(SPACE_FONT)
}

/// 16×16 item textures put into the pack as item models (`<OWNER>:<name>`).
const ITEM_FILES: [(&str, &[u8]); 34] = [
    ("slot_bg", png!("items/slot_bg.png")),
    ("slot_spacer", png!("items/slot_spacer.png")),
    ("ornament", png!("items/ornament.png")),
    ("tile_g", png!("items/tile_g.png")),
    ("tile_a", png!("items/tile_a.png")),
    ("tile_l", png!("items/tile_l.png")),
    ("tile_e", png!("items/tile_e.png")),
    ("tile_r", png!("items/tile_r.png")),
    ("tile_y", png!("items/tile_y.png")),
    ("btn_prev", png!("items/btn_prev.png")),
    ("btn_next", png!("items/btn_next.png")),
    ("btn_close", png!("items/btn_close.png")),
    ("icon_info", png!("items/icon_info.png")),
    ("sapphire", png!("items/sapphire.png")),
    ("potion_health", png!("items/potion_health.png")),
    ("gas_mask", png!("items/gas_mask.png")),
    ("gold_pouch", png!("items/gold_pouch.png")),
    ("alarm_bell", png!("items/alarm_bell.png")),
    ("lucky_star", png!("items/lucky_star.png")),
    ("miner_pick", png!("items/miner_pick.png")),
    ("torch_bundle", png!("items/torch_bundle.png")),
    ("ration", png!("items/ration.png")),
    ("compass", png!("items/compass.png")),
    ("lantern", png!("items/lantern.png")),
    ("rope", png!("items/rope.png")),
    ("map_scroll", png!("items/map_scroll.png")),
    ("dynamite", png!("items/dynamite.png")),
    ("iron_helmet", png!("items/iron_helmet.png")),
    ("boots", png!("items/boots.png")),
    ("gear", png!("items/gear.png")),
    ("crystal", png!("items/crystal.png")),
    ("flask", png!("items/flask.png")),
    ("emerald", png!("items/emerald.png")),
    ("idol", png!("items/idol.png")),
];

// ---------------------------------------------------------------------------------------------
// HUD pages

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

struct CatalogItem {
    key: &'static str,
    name: &'static str,
    icon: usize,
    price: &'static str,
    rarity: &'static str,
    rarity_color: &'static str,
    stat: &'static str,
    stat_color: &'static str,
    note: &'static str,
}

/// Items of the paginated `/gallery menu` (three pages of seven).
const CATALOG: [CatalogItem; 21] = [
    CatalogItem {
        key: "sapphire",
        name: "Star sapphire",
        icon: SAPPHIRE,
        price: "1 240 gold",
        rarity: "RARE",
        rarity_color: AQUA,
        stat: "+8% gem yield",
        stat_color: GREEN,
        note: "Cut in the deep kilns of shaft 3.",
    },
    CatalogItem {
        key: "potion_health",
        name: "Healing draught",
        icon: HEART,
        price: "320 gold",
        rarity: "COMMON",
        rarity_color: SOFT,
        stat: "Restores 8 hearts",
        stat_color: GREEN,
        note: "Tastes faintly of sweet berries.",
    },
    CatalogItem {
        key: "gas_mask",
        name: "Gas mask",
        icon: GAS,
        price: "880 gold",
        rarity: "UNCOMMON",
        rarity_color: GREEN,
        stat: "+40% gas resistance",
        stat_color: GREEN,
        note: "Required for the lower shafts.",
    },
    CatalogItem {
        key: "gold_pouch",
        name: "Gold pouch",
        icon: COIN,
        price: "120 gold",
        rarity: "COMMON",
        rarity_color: SOFT,
        stat: "+50 carrying capacity",
        stat_color: GREEN,
        note: "A small pile of coins.",
    },
    CatalogItem {
        key: "alarm_bell",
        name: "Alarm bell",
        icon: ALERT,
        price: "210 gold",
        rarity: "UNCOMMON",
        rarity_color: GREEN,
        stat: "Warns about collapses",
        stat_color: GREEN,
        note: "Rings when the ceiling moves.",
    },
    CatalogItem {
        key: "lucky_star",
        name: "Lucky star",
        icon: STAR,
        price: "9 999 gold",
        rarity: "EPIC",
        rarity_color: VIOLET,
        stat: "+1 luck on every roll",
        stat_color: GOLD,
        note: "Very rare. Nobody knows why.",
    },
    CatalogItem {
        key: "miner_pick",
        name: "Miner's pick",
        icon: PICKAXE,
        price: "540 gold",
        rarity: "UNCOMMON",
        rarity_color: GREEN,
        stat: "+25% mining speed",
        stat_color: GREEN,
        note: "Balanced for the deep mine.",
    },
    CatalogItem {
        key: "torch_bundle",
        name: "Torch bundle",
        icon: FLAME,
        price: "40 gold",
        rarity: "COMMON",
        rarity_color: SOFT,
        stat: "Lights 24 blocks",
        stat_color: GREEN,
        note: "Lights the tunnels.",
    },
    CatalogItem {
        key: "ration",
        name: "Field ration",
        icon: HEART,
        price: "60 gold",
        rarity: "COMMON",
        rarity_color: SOFT,
        stat: "Restores 6 hunger",
        stat_color: GREEN,
        note: "Keeps you going.",
    },
    CatalogItem {
        key: "compass",
        name: "Old compass",
        icon: CLOCK,
        price: "150 gold",
        rarity: "COMMON",
        rarity_color: SOFT,
        stat: "Points to the exit",
        stat_color: GREEN,
        note: "The needle still spins.",
    },
    CatalogItem {
        key: "lantern",
        name: "Storm lantern",
        icon: STAR,
        price: "180 gold",
        rarity: "UNCOMMON",
        rarity_color: GREEN,
        stat: "Bright light · 32 blocks",
        stat_color: GREEN,
        note: "Burns through any storm.",
    },
    CatalogItem {
        key: "rope",
        name: "Rope coil",
        icon: KEY,
        price: "90 gold",
        rarity: "COMMON",
        rarity_color: SOFT,
        stat: "Descend 32 blocks safely",
        stat_color: GREEN,
        note: "Twelve meters of good hemp.",
    },
    CatalogItem {
        key: "map_scroll",
        name: "Frontier map",
        icon: SCROLL,
        price: "260 gold",
        rarity: "RARE",
        rarity_color: AQUA,
        stat: "Reveals sector 7G",
        stat_color: GREEN,
        note: "Hand-drawn. Mostly accurate.",
    },
    CatalogItem {
        key: "dynamite",
        name: "Dynamite",
        icon: BOLT,
        price: "450 gold",
        rarity: "RARE",
        rarity_color: AQUA,
        stat: "Blast radius: 4 blocks",
        stat_color: ORANGE,
        note: "Handle with steady hands.",
    },
    CatalogItem {
        key: "iron_helmet",
        name: "Miner's helmet",
        icon: SHIELD,
        price: "460 gold",
        rarity: "UNCOMMON",
        rarity_color: GREEN,
        stat: "+2 armor · built-in lamp",
        stat_color: GREEN,
        note: "The lamp is wired to your belt.",
    },
    CatalogItem {
        key: "boots",
        name: "Sturdy boots",
        icon: BOLT,
        price: "360 gold",
        rarity: "UNCOMMON",
        rarity_color: GREEN,
        stat: "+15% move speed",
        stat_color: GREEN,
        note: "Broken in on a thousand shifts.",
    },
    CatalogItem {
        key: "gear",
        name: "Spare gears",
        icon: KEY,
        price: "140 gold",
        rarity: "COMMON",
        rarity_color: SOFT,
        stat: "Repairs one tool",
        stat_color: GREEN,
        note: "Fits the lift winch.",
    },
    CatalogItem {
        key: "crystal",
        name: "Glow crystal",
        icon: SAPPHIRE,
        price: "720 gold",
        rarity: "RARE",
        rarity_color: AQUA,
        stat: "Emits light · 12 blocks",
        stat_color: GREEN,
        note: "Hums when gas is near.",
    },
    CatalogItem {
        key: "flask",
        name: "Stamina flask",
        icon: HEART,
        price: "280 gold",
        rarity: "UNCOMMON",
        rarity_color: GREEN,
        stat: "Restores 4 stamina",
        stat_color: GREEN,
        note: "Blue as a cold morning.",
    },
    CatalogItem {
        key: "emerald",
        name: "Emerald",
        icon: GEM,
        price: "2 400 gold",
        rarity: "EPIC",
        rarity_color: VIOLET,
        stat: "+12% trade value",
        stat_color: GREEN,
        note: "The traders love these.",
    },
    CatalogItem {
        key: "idol",
        name: "Golden idol",
        icon: CROWN,
        price: "12 500 gold",
        rarity: "LEGENDARY",
        rarity_color: GOLD,
        stat: "Quest item · chapter 3",
        stat_color: GOLD,
        note: "It watches you back.",
    },
];
const SHOP_PER_PAGE: usize = 7;

/// The 24-column map of the `/gallery map` HUD page: `#` wall, `.` floor, `P` player,
/// `G` gas leak, `E` extraction point, `H` hostiles.
const HUD_MAP: [&str; 4] = [
    "########################",
    "##....##.....###......##",
    "##.##G##.####.##.HH##.##",
    "##.##..P.##..E...##...##",
];

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn icon_font() -> String {
    format!("{OWNER}:{ICON_FONT}")
}

fn gem_image() -> &'static Image {
    static IMAGE: OnceLock<Image> = OnceLock::new();
    IMAGE.get_or_init(|| Image::from_png(png!("icons/gem.png")).expect("embedded gem.png is valid"))
}

/// Shortens `text` to at most `max` characters, ending with an ellipsis when cut.
fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_owned()
    } else {
        let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

fn pad(text: &str, color: &str) -> UiText {
    UiText::color(format!("  {text}"), color)
}

fn sep() -> UiText {
    UiText::color(" · ", DIM)
}

fn mix(a: Color, b: Color, t: f32) -> Color {
    let t = t.clamp(0.0, 1.0);
    Color(
        (a.0 as f32 + (b.0 as f32 - a.0 as f32) * t).round() as u8,
        (a.1 as f32 + (b.1 as f32 - a.1 as f32) * t).round() as u8,
        (a.2 as f32 + (b.2 as f32 - a.2 as f32) * t).round() as u8,
        255,
    )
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

    /// The header strip glyph of a page's card, if the page has one (`limits` has none).
    fn card_header(&self, page: usize) -> Option<usize> {
        Some(match page {
            STATUS => HEAD_STATUS,
            MINING => HEAD_MINING,
            MAP => HEAD_MAP,
            CHAT => HEAD_CHAT,
            NOTICES => HEAD_NOTICES,
            QUESTS => HEAD_QUESTS,
            STYLES => HEAD_STYLES,
            PANEL => HEAD_PANEL,
            _ => return None,
        })
    }

    // -----------------------------------------------------------------------------------------
    // HUD pages

    fn bar(&self, fill: f32, color: &str, width: usize) -> [UiText; 2] {
        let filled = ((fill.clamp(0.0, 1.0) * width as f32).round() as usize).min(width);
        [
            UiText::color("█".repeat(filled), color),
            UiText::color("░".repeat(width - filled), BAR_EMPTY),
        ]
    }

    /// The map page rows: block glyphs tinted per cell kind, with bitmap icons for the points
    /// of interest.
    fn map_line(&self, row: &str) -> UiText {
        let mut parts: Vec<UiText> = vec![pad("", WHITE)];
        let mut run = String::new();
        let mut run_color = "";
        let flush = |run: &mut String, color: &mut &str, parts: &mut Vec<UiText>| {
            if !run.is_empty() {
                parts.push(UiText::color(std::mem::take(run), color));
                *color = "";
            }
        };
        for ch in row.chars() {
            let (glyph, color, icon) = match ch {
                '#' => ("█", "#4E69BE", None),
                '.' => ("░", "#2A3D6C", None),
                'P' => ("", "", Some(CROWN)),
                'G' => ("", "", Some(GAS)),
                'E' => ("", "", Some(GEM)),
                'H' => ("", "", Some(SKULL)),
                _ => (" ", "#2A3D6C", None),
            };
            if let Some(icon) = icon {
                flush(&mut run, &mut run_color, &mut parts);
                parts.push(self.icon(icon));
                continue;
            }
            if color != run_color {
                flush(&mut run, &mut run_color, &mut parts);
                run_color = color;
            }
            run.push_str(glyph);
        }
        flush(&mut run, &mut run_color, &mut parts);
        UiText::join(parts)
    }

    fn page_lines(&self, player: Uuid) -> Vec<UiText> {
        let page = self.page();
        let seconds = self.seconds.load(Ordering::Relaxed);
        let mut out: Vec<UiText> = Vec::with_capacity(6);
        match page {
            MINING => {
                let gas = 0.62 + (seconds % 10) as f32 * 0.02;
                let gas_color = if gas > 0.75 {
                    RED
                } else if gas > 0.68 {
                    ORANGE
                } else {
                    GREEN
                };
                let pct = (gas * 100.0).round() as u32;
                let gas_bar = self.bar(gas, gas_color, 12);
                let hp_bar = self.bar(0.80, RED, 12);
                out.extend([
                    UiText::join([
                        pad("", WHITE),
                        self.icon(GAS),
                        UiText::plain(" GAS   "),
                        gas_bar[0].clone(),
                        gas_bar[1].clone(),
                        UiText::plain("  "),
                        UiText::color(&format!("{pct}%"), WHITE).bold(),
                    ]),
                    UiText::join([
                        pad("", WHITE),
                        self.icon(HEART),
                        UiText::plain(" VITAL "),
                        hp_bar[0].clone(),
                        hp_bar[1].clone(),
                        UiText::plain("  "),
                        UiText::color("80%", WHITE).bold(),
                    ]),
                    UiText::join([
                        pad("", WHITE),
                        self.icon(COIN),
                        UiText::color(" 1 240 gold", GOLD),
                        sep(),
                        self.icon(SAPPHIRE),
                        UiText::color(" 12", AQUA),
                        sep(),
                        self.icon(GEM),
                        UiText::color(" 3", AQUA),
                    ]),
                    UiText::join([
                        pad("", WHITE),
                        self.icon(PICKAXE),
                        UiText::color(" Depth ", SOFT),
                        UiText::color("-62", WHITE).bold(),
                        sep(),
                        self.icon(FLAME),
                        UiText::color(" Torches ", SOFT),
                        UiText::color("18", WHITE),
                        sep(),
                        self.icon(SHIELD),
                        UiText::color(" 94%", GREEN),
                    ]),
                    UiText::join([
                        pad("", WHITE),
                        self.icon(ALERT),
                        UiText::plain(" "),
                        UiText::color("Gas rising in shaft 3", ORANGE),
                        sep(),
                        UiText::color("evacuate!", SOFT),
                    ]),
                ]);
            }
            MAP => {
                for row in HUD_MAP {
                    out.push(self.map_line(row));
                }
                out.push(UiText::join([
                    pad("", WHITE),
                    self.icon(CROWN),
                    UiText::color(" You", WHITE),
                    sep(),
                    self.icon(GAS),
                    UiText::color(" Gas leak", GREEN),
                    sep(),
                    self.icon(GEM),
                    UiText::color(" Extraction", AQUA),
                    sep(),
                    self.icon(SKULL),
                    UiText::color(" Hostiles", RED),
                ]));
            }
            CHAT => {
                let line = |icon: usize,
                            name: &str,
                            name_color: &str,
                            time: &str,
                            message: &str,
                            message_color: &str| {
                    UiText::join([
                        pad("", WHITE),
                        self.icon(icon),
                        UiText::plain(" "),
                        UiText::color(name, name_color).bold(),
                        UiText::plain(" "),
                        UiText::color(time, DIM),
                        UiText::plain("  "),
                        UiText::color(message, message_color),
                    ])
                };
                out.extend([
                    line(
                        CROWN,
                        "Alex",
                        AQUA,
                        "12:04",
                        "who is down for the mine?",
                        WHITE,
                    ),
                    line(
                        PICKAXE,
                        "Steve",
                        GOLD,
                        "12:04",
                        "at -40: there is a gas vein",
                        WHITE,
                    ),
                    line(
                        GAS,
                        "Alex",
                        AQUA,
                        "12:05",
                        "coming, drop the coordinates",
                        WHITE,
                    ),
                    line(STAR, "Server", GOLD, "12:06", "Double ore: shaft 3", GOLD),
                    line(BOLT, "Steve", GOLD, "12:06", "gg, that was close", WHITE),
                ]);
            }
            NOTICES => {
                let notice = |icon: usize, text: &str, color: &str, tail: &str| {
                    UiText::join([
                        pad("", WHITE),
                        self.icon(icon),
                        UiText::plain(" "),
                        UiText::color(text, color),
                        sep(),
                        UiText::color(tail, DIM),
                    ])
                };
                out.extend([
                    notice(SHIELD, "Backup complete", WHITE, "12:04"),
                    notice(SAPPHIRE, "You found a star sapphire!", AQUA, "+1"),
                    notice(SCROLL, "New contract: The Deep Mine", GOLD, "0/5"),
                    notice(GAS, "Gas rising in shaft 3", ORANGE, "evacuate"),
                    notice(STAR, "Double XP weekend is live", VIOLET, "48h"),
                ]);
            }
            QUESTS => {
                let quest = |icon: usize,
                             label: &str,
                             fill: f32,
                             color: &str,
                             count: &str,
                             count_color: &str| {
                    let bar = self.bar(fill, color, 12);
                    UiText::join([
                        pad("", WHITE),
                        self.icon(icon),
                        UiText::color(label, WHITE),
                        bar[0].clone(),
                        bar[1].clone(),
                        UiText::plain(" "),
                        UiText::color(count, count_color).bold(),
                    ])
                };
                out.extend([
                    UiText::join([
                        pad("", WHITE),
                        self.icon(SCROLL),
                        UiText::plain(" "),
                        UiText::color("Chapter 2", GOLD).bold(),
                        UiText::color(" · The Deep Mine", SOFT),
                        sep(),
                        UiText::color("2/5", WHITE).bold(),
                        UiText::color(" done", DIM),
                    ]),
                    quest(CROWN, " Diamond vein  ", 1.0, GREEN, "1/1", GREEN),
                    quest(PICKAXE, " Depth -64    ", 4.0 / 6.0, ORANGE, "4/6", ORANGE),
                    quest(GAS, " Seal gas leaks  ", 2.0 / 5.0, ORANGE, "2/5", ORANGE),
                    quest(STAR, " Shaft warden   ", 0.0, RED, "0/1", SOFT),
                ]);
            }
            STYLES => {
                const RAINBOW: [u32; 6] =
                    [0xFF5555, 0xFFAA00, 0xFFFF55, 0x55FF55, 0x55FFFF, 0xAA55FF];
                let text = "RAINBOW GRADIENT SPECTRUM";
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
                out.extend([
                    UiText::join([
                        pad("normal ", SOFT),
                        UiText::color("bold ", WHITE).bold(),
                        UiText::color("italic ", WHITE).italic(),
                        UiText::color("underlined ", WHITE).underlined(),
                        UiText::color("struck", WHITE).strikethrough(),
                    ]),
                    UiText::join([
                        pad("", WHITE),
                        UiText::color("red ", RED),
                        UiText::color("gold ", GOLD),
                        UiText::color("green ", GREEN),
                        UiText::color("aqua ", AQUA),
                        UiText::color("blue ", BLUE),
                        UiText::color("violet", VIOLET),
                    ]),
                    UiText::join([pad("", WHITE), gradient]),
                    UiText::join([
                        pad("", WHITE),
                        self.icon(GEM),
                        self.icon(HEART),
                        self.icon(STAR),
                        self.icon(ALERT),
                        self.icon(COIN),
                        self.icon(GAS),
                        self.icon(PICKAXE),
                        self.icon(CLOCK),
                        UiText::color(" icon font 10 px", SOFT),
                    ]),
                    UiText::join([
                        pad("", WHITE),
                        self.icon(BOLT),
                        UiText::color(" hex ", SOFT),
                        UiText::color("#12AB34", "#12AB34"),
                        sep(),
                        UiText::color("custom bitmap font", SOFT),
                        sep(),
                        UiText::color("icon ", SOFT),
                        self.icon(STAR),
                    ]),
                ]);
            }
            LIMITS => {
                // More lines than fit: wrapping, wide glyphs, an empty line, then the cut.
                for i in 1..=18u32 {
                    let row = match i {
                        9 => UiText::join([
                            UiText::color(&format!("{i:02} "), DIM),
                            UiText::color("wide glyphs: ", SOFT),
                            UiText::plain("你好世界 日本語"),
                        ]),
                        12 => UiText::join([]),
                        i if i % 6 == 0 => UiText::join([
                            UiText::color(&format!("{i:02} "), DIM),
                            UiText::color(
                                "a long line that has to wrap at the configured width because it holds many words and none of them are short",
                                WHITE,
                            ),
                        ]),
                        _ => UiText::join([
                            UiText::color(&format!("{i:02} "), DIM),
                            UiText::color("short line", SOFT),
                        ]),
                    };
                    out.push(row);
                }
            }
            PANEL => {
                out.extend([
                    UiText::join([
                        pad("", WHITE),
                        self.icon(GEM),
                        UiText::color(" Six ", SOFT),
                        UiText::color("250x10", GOLD),
                        UiText::color(" strips = one ", SOFT),
                        UiText::color("250x60", GOLD),
                        UiText::color(" card", SOFT),
                    ]),
                    UiText::join([
                        pad("", WHITE),
                        self.icon(HEART),
                        UiText::color(" Ascent 7; -249 px space; live text on top", SOFT),
                    ]),
                    UiText::join([
                        pad("", WHITE),
                        self.icon(CLOCK),
                        UiText::color(" Last input: ", SOFT),
                        UiText::color(&clip(&self.last_input(), 20), WHITE).bold(),
                    ]),
                    UiText::join([
                        pad("", WHITE),
                        self.icon(SCROLL),
                        UiText::color(" Last dialog: ", SOFT),
                        UiText::color(&clip(&self.last_dialog(), 20), WHITE).bold(),
                    ]),
                    UiText::join([
                        pad("", WHITE),
                        self.icon(BOLT),
                        UiText::color(" /gallery canvas", AQUA),
                        sep(),
                        UiText::color("dialog", AQUA),
                        sep(),
                        UiText::color("input", AQUA),
                        sep(),
                        UiText::color("fx", AQUA),
                    ]),
                ]);
            }
            _ => {
                // STATUS
                let state = self
                    .ui
                    .hud
                    .map(|h| h.pack_state(player).name())
                    .unwrap_or("none");
                let loaded = state == "loaded";
                let hud_on = self.ui.hud.is_some_and(|h| h.hud_enabled(player));
                let fx_on = self.fx_on.load(Ordering::Relaxed);
                let (revision, kib) = self
                    .ui
                    .pack
                    .and_then(|p| p.info().ok())
                    .map_or((0, 0), |info| (info.revision, info.bytes.div_ceil(1024)));
                let uptime = {
                    let m = seconds / 60;
                    format!("{:02}:{:02}", m % 100, seconds % 60)
                };
                out.extend([
                    UiText::join([
                        pad("", WHITE),
                        self.icon(CROWN),
                        UiText::plain(" "),
                        UiText::color("UI Core 0.7.0", GOLD).bold(),
                        sep(),
                        UiText::color(concat!("gallery ", env!("CARGO_PKG_VERSION")), SOFT),
                    ]),
                    UiText::join([
                        pad("", WHITE),
                        self.icon(SHIELD),
                        UiText::color(" Pack ", SOFT),
                        UiText::color(state, if loaded { GREEN } else { ORANGE }).bold(),
                        sep(),
                        UiText::color("HUD ", SOFT),
                        UiText::color(if hud_on { "ON" } else { "OFF" }, WHITE).bold(),
                        sep(),
                        UiText::color("widgets 2", SOFT),
                    ]),
                    UiText::join([
                        pad("", WHITE),
                        self.icon(SCROLL),
                        UiText::color(" Page ", SOFT),
                        UiText::color(&format!("{}/{}", page + 1, PAGES.len()), WHITE).bold(),
                        UiText::plain(" "),
                        UiText::color(PAGES[page], AQUA),
                        sep(),
                        UiText::color(&format!("icons {}", ICONS.len()), SOFT),
                        sep(),
                        UiText::color("fx ", SOFT),
                        UiText::color(if fx_on { "on" } else { "off" }, WHITE),
                    ]),
                    UiText::join([
                        pad("", WHITE),
                        self.icon(CLOCK),
                        UiText::color(" Uptime ", SOFT),
                        UiText::color(&uptime, WHITE),
                        sep(),
                        UiText::color(&format!("pack {kib} KiB"), SOFT),
                        sep(),
                        UiText::color(&format!("rev {revision}"), SOFT),
                    ]),
                    UiText::join([
                        pad("", WHITE),
                        self.icon(BOLT),
                        UiText::color(" /gallery menu", AQUA),
                        sep(),
                        UiText::color("/gallery fx", AQUA),
                        sep(),
                        UiText::color("/gallery next", AQUA),
                    ]),
                ]);
            }
        }
        let Some(head) = self.card_header(page) else {
            return out;
        };
        // Row 0 is the header strip; rows 1..=5 are the shared body strips with the live text
        // joined after 249 px of negative space, so the text renders on top of the strip.
        let mut rows = Vec::with_capacity(6);
        rows.push(UiText::join([self.icon(head), strip_back()]));
        for (i, line) in out.into_iter().enumerate() {
            rows.push(UiText::join([
                self.icon(BODY[i % BODY.len()]),
                strip_back(),
                line,
            ]));
        }
        rows
    }

    fn main_widget(&self, player: Uuid) -> Widget {
        let mut widget = Widget::new().priority(10).fallback(Fallback::Actionbar);
        if self.page() == LIMITS {
            // The limits page fills the HUD: max_rows cuts the wrapped rows first.
            widget = widget.max_rows(16);
        }
        widget.lines(self.page_lines(player))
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
        let blink = self.blink_widget();
        let show = |r: soulshale_ui_sdk::Result<bool>| match r {
            Ok(_) => "ok".to_owned(),
            Err(e) => format!("failed ({e})"),
        };
        let a = show(hud.set_widget(player, OWNER, "main", &main));
        let c = show(hud.set_widget(player, OWNER, "blink", &blink));
        soulshale_plugin::info!(
            "gallery: join {}: main {a}, blink {c}",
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
                if let Err(e) = hud.set_widget(uuid, OWNER, "main", &main) {
                    soulshale_plugin::debug!("gallery: refresh main: {e}");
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
        let page = self.page();
        let gas = 0.62 + (seconds % 10) as f32 * 0.02;
        let gas_color = if gas > 0.75 {
            RED
        } else if gas > 0.68 {
            ORANGE
        } else {
            GREEN
        };
        let gas_bar = self.bar(gas, gas_color, 6);
        let uptime = format!("{:02}:{:02}", (seconds / 60) % 100, seconds % 60);
        let label = |text: &str| UiText::color(format!("{text:<8}"), SOFT);
        let sep_long = UiText::join([UiText::color("──────", GOLD), UiText::color("──────", AQUA)]);
        let sep_short = UiText::join([UiText::color("────", GOLD), UiText::color("────", AQUA)]);
        let sidebar = Sidebar::new(UiText::join([
            self.icon(STAR),
            UiText::color(" SOULSHALE UI", GOLD).bold(),
        ]))
        .line(sep_long)
        .line(UiText::join([
            self.icon(CROWN),
            UiText::plain(" "),
            label("Rank"),
            UiText::color("Operator", GOLD).bold(),
        ]))
        .line(UiText::join([
            self.icon(CLOCK),
            UiText::plain(" "),
            label("Uptime"),
            UiText::color(&uptime, WHITE),
        ]))
        .line(UiText::join([
            self.icon(SCROLL),
            UiText::plain(" "),
            label("Page"),
            UiText::color(&format!("{}/{} ", page + 1, PAGES.len()), AQUA),
            UiText::color(PAGES[page], WHITE),
        ]))
        .line(UiText::join([
            self.icon(GAS),
            UiText::plain(" "),
            label("Gas"),
            gas_bar[0].clone(),
            gas_bar[1].clone(),
            UiText::plain(" "),
            UiText::color(&format!("{:>3}%", (gas * 100.0).round() as u32), gas_color),
        ]))
        .line(UiText::join([
            self.icon(GEM),
            UiText::plain(" "),
            label("Gold"),
            UiText::color("1 240", GOLD),
        ]))
        .line(UiText::join([
            self.icon(HEART),
            UiText::plain(" "),
            label("Vitals"),
            UiText::color("80%", RED),
        ]))
        .line(sep_short)
        .line(UiText::join([
            self.icon(BOLT),
            UiText::color(" play.soulshale.dev", AQUA).bold(),
        ]))
        .line(UiText::join([
            self.icon(KEY),
            UiText::color(" /gallery fx to stop", DIM),
        ]));
        if let Err(e) = fx.sidebar(player, OWNER, &sidebar) {
            soulshale_plugin::debug!("gallery: sidebar: {e}");
        }
        let tab = Tab::new()
            .header(UiText::join([
                self.icon(STAR),
                UiText::color(" SOULSHALE UI", GOLD).bold(),
                UiText::color(" · ", DIM),
                UiText::color("UI Gallery", WHITE),
            ]))
            .footer(UiText::color(
                &format!("fx demo · {seconds}s · title + action bar + sidebar + tab list"),
                DIM,
            ));
        if let Err(e) = fx.tab(player, OWNER, &tab) {
            soulshale_plugin::debug!("gallery: tab: {e}");
        }
    }

    fn fx_burst(&self, player: Uuid) {
        let Some(fx) = self.ui.fx else {
            return;
        };
        let title = Title::new(self.icon(LOGO))
            .subtitle(UiText::join([
                self.icon(GEM),
                UiText::color(" MENUS", GOLD).bold(),
                UiText::color(" · ", DIM),
                self.icon(HEART),
                UiText::color(" HUD", GREEN).bold(),
                UiText::color(" · ", DIM),
                self.icon(BOLT),
                UiText::color(" MAPS", VIOLET).bold(),
            ]))
            .timing(5, 60, 10);
        let _ = fx.title(player, OWNER, &title);
        let _ = fx.sound(
            player,
            OWNER,
            &Sound::new("minecraft:ui.toast.challenge_complete").source("ui"),
        );
        let bar = ActionBar::new(UiText::join([
            self.icon(BOLT),
            UiText::color(" Action bar", AQUA).bold(),
            UiText::color(" · 60 ticks · priority 5 · ", SOFT),
            UiText::color("/gallery fx", WHITE),
        ]))
        .priority(5)
        .ttl_ticks(60);
        let _ = fx.actionbar(player, OWNER, &bar);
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
        let model = |name: &str| format!("{OWNER}:{name}");
        let tile = |slot: u32, name: &str| {
            MenuSlot::new(slot, "minecraft:paper")
                .item_model(model(name))
                .name(UiText::plain(" "))
        };
        let mut special: Vec<MenuSlot> = Vec::new();

        // Header row: an ornament, the word GALLERY one tile per letter, and the close button.
        special.push(tile(0, "ornament"));
        for (i, letter) in ["g", "a", "l", "l", "e", "r", "y"].into_iter().enumerate() {
            special.push(tile(1 + i as u32, &format!("tile_{letter}")));
        }
        special.push(
            MenuSlot::new(8, "minecraft:paper")
                .item_model(model("btn_close"))
                .name(UiText::color("Close", RED).bold())
                .lore([UiText::color("Close the Gallery Shop", DIM)])
                .button("close"),
        );

        // Three rows of seven items, framed by ornament tiles on the left and right.
        for row in 0..3u32 {
            let base = 9 + row * 9;
            special.push(tile(base, "ornament"));
            special.push(tile(base + 8, "ornament"));
            for col in 0..7u32 {
                let slot = base + 1 + col;
                let index = page * SHOP_PER_PAGE + (row * 7 + col) as usize;
                let Some(item) = CATALOG.get(index) else {
                    special.push(tile(slot, "slot_bg"));
                    continue;
                };
                let mut lore = vec![
                    UiText::join([
                        UiText::color(item.price, GOLD),
                        UiText::color(" · ", DIM),
                        UiText::color(item.rarity, item.rarity_color),
                    ]),
                    UiText::color(item.stat, item.stat_color),
                    UiText::color(item.note, DIM),
                ];
                if selected == Some(item.key) {
                    lore.push(UiText::color("Selected · click to inspect", GREEN));
                }
                let mut entry = MenuSlot::new(slot, "minecraft:paper")
                    .item_model(model(item.key))
                    .name(UiText::join([
                        self.icon(item.icon),
                        UiText::plain(" "),
                        UiText::color(item.name, item.rarity_color).bold(),
                    ]))
                    .lore(lore)
                    .button(format!("item:{}", item.key));
                if selected == Some(item.key) {
                    entry = entry.glint(true);
                }
                special.push(entry);
            }
        }

        // A quiet spacer row, then the footer: previous page, info, next page.
        special.push(tile(36, "ornament"));
        for slot in 37..44u32 {
            special.push(tile(slot, "slot_spacer"));
        }
        special.push(tile(44, "ornament"));
        special.push(tile(45, "ornament"));
        special.push(
            MenuSlot::new(46, "minecraft:paper")
                .item_model(model("btn_prev"))
                .name(UiText::color("Previous page", AQUA).bold())
                .lore([UiText::color(
                    &format!("Page {} of {pages}", (page + pages - 1) % pages + 1),
                    DIM,
                )])
                .button("prev"),
        );
        special.push(tile(47, "slot_spacer"));
        special.push(tile(48, "slot_spacer"));
        let mut info = MenuSlot::new(49, "minecraft:paper")
            .item_model(model("icon_info"))
            .name(UiText::join([
                self.icon(GEM),
                UiText::color(" Gallery Shop", GOLD).bold(),
            ]))
            .lore([
                UiText::color(&format!("Page {}/{}", page + 1, pages), WHITE),
                UiText::color("Click an item to select it", SOFT),
                UiText::color("Prev / Next turn the page", SOFT),
            ]);
        if let Some(key) = selected
            && let Some(item) = CATALOG.iter().find(|i| i.key == key)
        {
            info = info.lore([UiText::color(&format!("Selected: {}", item.name), GREEN)]);
        }
        special.push(info);
        special.push(tile(50, "slot_spacer"));
        special.push(tile(51, "slot_spacer"));
        special.push(
            MenuSlot::new(52, "minecraft:paper")
                .item_model(model("btn_next"))
                .name(UiText::color("Next page", AQUA).bold())
                .lore([UiText::color(
                    &format!("Page {} of {pages}", (page + 1) % pages + 1),
                    DIM,
                )])
                .button("next"),
        );
        special.push(tile(53, "ornament"));

        MenuSpec::new("shop")
            .title(UiText::join([
                self.icon(GEM),
                UiText::color(" Gallery Shop", GOLD).bold(),
                UiText::color(" · ", DIM),
                UiText::color(&format!("page {}/{}", page + 1, pages), AQUA),
            ]))
            .context(format!("page={page};selected={}", selected.unwrap_or("")))
            .layout("generic_9x6")
            .slots(special)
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
                        UiText::color(item.name, item.rarity_color).bold(),
                        UiText::color(" selected", GREEN),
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
                        SOFT,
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
                SOFT,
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
            let toast = Toast::new(UiText::color("Input received", GREEN).bold())
                .subtitle(UiText::color(
                    if submit.value.is_empty() {
                        "(empty)"
                    } else {
                        &submit.value
                    },
                    WHITE,
                ))
                .sound("minecraft:entity.player.levelup");
            let _ = fx.toast(submit.player, OWNER, &toast);
        }
    }

    fn announce_dialog(&self) -> DialogSpec {
        DialogSpec::new("announce")
            .title(UiText::join([
                self.icon(SCROLL),
                UiText::color(" Broadcast", GOLD).bold(),
            ]))
            .context("announce-demo")
            .line(UiText::color(
                "Compose a short announcement. The button sends every input back in one dialog_action event.",
                SOFT,
            ))
            .text_input(
                "title",
                UiText::color("Title", WHITE),
                "Server event",
                Some(32),
            )
            .bool_input("loud", UiText::color("Bold title", WHITE), true)
            .option_input(
                "color",
                UiText::color("Color", WHITE),
                &[
                    ("gold", "Gold"),
                    ("aqua", "Aqua"),
                    ("green", "Green"),
                    ("red", "Red"),
                ],
                Some("gold"),
            )
            .number_input(
                "seconds",
                UiText::color("Show for (seconds)", WHITE),
                1.0,
                30.0,
                Some(1.0),
                Some(5.0),
            )
            .actions([
                DialogButton::new("apply", UiText::color("Apply", GREEN))
                    .tooltip(UiText::plain("Show the announcement as a toast")),
                DialogButton::new("cancel", UiText::color("Cancel", RED)),
            ])
            .can_close_with_escape(true)
            .after_action(AfterAction::Close)
    }

    fn confirm_dialog(&self) -> DialogSpec {
        DialogSpec::new("confirm")
            .dialog_type(DialogType::Confirmation)
            .title(UiText::color("Clear demo state?", GOLD).bold())
            .context("confirm-demo")
            .line(UiText::color(
                "Resets the stored last input and dialog values shown on the HUD panel page.",
                SOFT,
            ))
            .yes_no(
                DialogButton::new("clear", UiText::color("Clear", RED)),
                DialogButton::new("keep", UiText::color("Keep", GREEN)),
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
                        "gold" => GOLD,
                        "aqua" => AQUA,
                        "green" => GREEN,
                        "red" => RED,
                        _ => WHITE,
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
                                SOFT,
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
                        let toast = Toast::new(UiText::color("Announcement cancelled", SOFT))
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
                        WHITE,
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
            // The cursor orbits the radar inside the dynamic band.
            let angle = demo.frame as f32 * 0.16;
            let px = (96.0 + 16.0 * angle.cos()).round().clamp(0.0, 127.0) as u32;
            let py = (48.0 + 16.0 * angle.sin()).round().clamp(0.0, 127.0) as u32;
            Cursor::at_pixel(px, py).rotation(((demo.frame * 2) % 16) as u32)
        };
        let _ = maps.cursors(OWNER, demo.map_id, std::slice::from_ref(&cursor));
        if let Err(e) = demo.canvas.flush(&maps, OWNER, demo.map_id) {
            soulshale_plugin::debug!("gallery: canvas flush: {e}");
        }
    }
}

/// Paints the canvas: the frame, header and footer are static; every frame redraws the dynamic
/// band (5, 21) 118×86 — gem icon box, radar, spectrum bars, stats text and the two progress
/// bars — so `present` sends that dirty rectangle instead of the whole 128×128 map.
fn draw_canvas(demo: &mut CanvasDemo, seconds: u64, gem: &Image) {
    let c = &mut demo.canvas;
    // Map pixels are quantised to the 61 base map colours × 4 shades, so the palette below uses
    // RGB values that land on the intended map colours.
    let gold = Color::rgb(250, 238, 77);
    let aqua = Color::rgb(92, 219, 213);
    let lime = Color::rgb(127, 204, 25);
    let green = Color::rgb(0, 217, 58);
    let orange = Color::rgb(216, 127, 51);
    let red = Color::rgb(189, 48, 49);
    let fire = Color::rgb(255, 0, 0);
    let white = Color::rgb(255, 252, 245);
    let soft = Color::rgb(199, 199, 199);
    let dim = Color::rgb(141, 145, 159);
    let navy = Color::rgb(27, 40, 94);
    let blue = Color::rgb(36, 54, 126);
    let blue_hi = Color::rgb(44, 66, 154);
    let steel = Color::rgb(54, 81, 114);
    let sky = Color::rgb(102, 153, 216);
    let teal = Color::rgb(22, 126, 134);
    let black = Color::rgb(25, 25, 25);
    if !demo.started {
        c.clear(black);
        c.frame(0, 0, 128, 128, 2, gold);
        c.frame(3, 3, 122, 122, 1, steel);
        // Header: three blue bands, the title and the FPS tag.
        c.fill_rect(5, 5, 118, 5, blue_hi);
        c.fill_rect(5, 10, 118, 5, blue);
        c.fill_rect(5, 15, 118, 4, navy);
        c.text(8, 8, "SOULSHALE UI", gold, 1);
        c.text(94, 8, "5 FPS", aqua, 1);
        c.fill_rect(5, 19, 118, 1, gold);
        // Footer line and labels.
        c.fill_rect(5, 109, 118, 1, steel);
        c.text(6, 113, "canvas demo", soft, 1);
        c.text(93, 113, "128px", dim, 1);
        demo.started = true;
    }

    // Dynamic band: (5, 21) 118×86 — erased and redrawn each frame.
    c.fill_rect(5, 21, 118, 86, navy);
    let frame = demo.frame;

    // Left: the gem PNG decoded once and drawn 2× at 20×20 inside a framed 28×28 box.
    c.fill_rect(6, 24, 28, 28, black);
    c.image(10, 28, 20, 20, gem);
    c.frame(6, 24, 28, 28, 1, sky);
    for (px, py) in [(6, 24), (33, 24), (6, 51), (33, 51)] {
        c.pixel(px, py, gold);
    }
    c.text(6, 55, "gem.png", white, 1);
    c.text(6, 63, "Image::", soft, 1);
    c.text(6, 71, "from_png", soft, 1);

    // Right: radar rings, crosshair, sweep and trail.
    let (cx, cy, radius) = (96.0f32, 48.0f32, 20.0f32);
    for y in 26..=70i32 {
        for x in 74..=118i32 {
            let dx = x as f32 - cx;
            let dy = y as f32 - cy;
            let d2 = dx * dx + dy * dy;
            if d2 > (radius + 1.0) * (radius + 1.0) {
                continue;
            }
            let d = d2.sqrt();
            let color = if (d - radius).abs() < 0.6 {
                Some(sky)
            } else if (d - 13.0).abs() < 0.55 || (d - 6.5).abs() < 0.5 {
                Some(steel)
            } else if (dx.abs() < 0.5 || dy.abs() < 0.5) && d < radius {
                Some(steel)
            } else {
                None
            };
            if let Some(col) = color {
                c.pixel(x, y, col);
            }
        }
    }
    let sweep = frame as f32 * 0.42;
    for step in 0..64 {
        let t = step as f32 / 63.0;
        let a = sweep - 0.6 * t;
        let r = 3.0 + (radius - 3.0) * t;
        let x = (cx + r * a.cos()).round() as i32;
        let y = (cy + r * a.sin()).round() as i32;
        c.pixel(x, y, mix(teal, aqua, (1.0 - t).powf(1.8)));
    }
    let (hot_x, hot_y) = (sweep.cos(), sweep.sin());
    for r in 2..=20 {
        let rf = r as f32;
        let x = cx + rf * hot_x;
        let y = cy + rf * hot_y;
        let level = 0.35 + 0.65 * (rf / radius);
        c.pixel(x.round() as i32, y.round() as i32, mix(aqua, white, level));
        c.pixel(
            (x + hot_y * 0.55).round() as i32,
            (y - hot_x * 0.55).round() as i32,
            mix(teal, aqua, level),
        );
    }
    let blips = [
        (0.70f32, 13.0f32, gold),
        (2.50, 16.0, fire),
        (4.20, 9.2, aqua),
        (5.50, 17.0, green),
    ];
    for (i, (angle, r, color)) in blips.into_iter().enumerate() {
        let x = (cx + r * angle.cos()).round() as i32;
        let y = (cy + r * angle.sin()).round() as i32;
        let bright = ((frame as i32) + i as i32 * 5) / 6 % 2 == 0;
        c.pixel(x, y, color);
        if bright {
            c.pixel(x + 1, y, color);
            c.pixel(x, y + 1, color);
            c.pixel(x + 1, y + 1, color);
        }
    }

    // Spectrum: 19 two-pixel bars dancing under the radar.
    for i in 0..19i32 {
        let wave = (frame as f32 * 0.55 + i as f32 * 0.62).sin() * 0.5 + 0.5;
        let ripple = (frame as f32 * 0.17 + i as f32 * 0.29).sin();
        let h = (2.0 + wave * 8.0 + ripple * 2.0).clamp(2.0, 13.0) as u32;
        let color = if h >= 10 {
            gold
        } else if h >= 6 {
            aqua
        } else {
            teal
        };
        let x = 65 + i * 3;
        c.fill_rect(x, 83 - h as i32, 2, h, color);
    }

    // Bottom: stats text and the two progress bars.
    let g = 0.50 + 0.40 * (frame as f32 * 0.35).sin();
    let hp = 0.55 + 0.35 * (frame as f32 * 0.22).cos();
    let gas_color = if g > 0.78 {
        red
    } else if g > 0.68 {
        orange
    } else {
        lime
    };
    c.text(6, 86, "GAS", soft, 1);
    c.text(26, 86, &format!("{:>3}%", (g * 100.0) as u32), gas_color, 1);
    c.text(54, 86, "HP", soft, 1);
    c.text(72, 86, &format!("{:>3}%", (hp * 100.0) as u32), red, 1);
    c.text(100, 86, &format!("T{:03}", seconds % 1000), dim, 1);
    for (y, fill, color) in [(95, g, gas_color), (101, hp, red)] {
        let w = 116u32;
        c.fill_rect(6, y, w, 5, blue_hi);
        let filled = ((fill.clamp(0.0, 1.0) * w as f32).round() as u32).min(w);
        c.fill_rect(6, y, filled, 5, color);
    }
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
                    .title(UiText::color("Gallery input: type a name", GOLD))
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
                        "FX demo on: title, sound, action bar (3 s), sidebar and tab list"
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
                    Command::<Plugin, Concurrent>::literal("stop").executes(
                        |plugin, _ctx, inv| {
                            let Some(state) = need_state(plugin, inv)? else {
                                return Ok(0);
                            };
                            if state.canvas_stop() {
                                reply(inv, "Canvas stopped and the map session was released")?;
                            } else {
                                reply(inv, "No canvas is running")?;
                            }
                            Ok(1)
                        },
                    ),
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
        // Register the icon font glyphs (10×10 icons, the wordmark and the HUD cards).
        if let Some(icons) = ui.icons {
            for (name, png, height, ascent) in ICONS {
                match icons.register_ascent(OWNER, ICON_FONT, name, png, height, ascent) {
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
        // Put the 16×16 textures and their item model definitions into the shared pack.
        if let Some(pack) = ui.pack {
            let mut files: Vec<(String, Vec<u8>)> = Vec::with_capacity(1 + ITEM_FILES.len() * 3);
            files.push((
                format!("assets/{OWNER}/readme.txt"),
                b"UI gallery: item models, textures and a readme from the demo consumer.\n"
                    .to_vec(),
            ));
            for (name, png) in ITEM_FILES {
                let model_def = format!(
                    "{{\"model\":{{\"type\":\"minecraft:model\",\"model\":\"{OWNER}:item/{name}\"}}}}"
                );
                let model = format!(
                    "{{\"parent\":\"minecraft:item/generated\",\"textures\":{{\"layer0\":\"{OWNER}:item/{name}\"}},\"display\":{{\"gui\":{{\"scale\":[1.125,1.125,1]}}}}}}"
                );
                files.push((
                    format!("assets/{OWNER}/items/{name}.json"),
                    model_def.into_bytes(),
                ));
                files.push((
                    format!("assets/{OWNER}/models/item/{name}.json"),
                    model.into_bytes(),
                ));
                files.push((
                    format!("assets/{OWNER}/textures/item/{name}.png"),
                    png.to_vec(),
                ));
            }
            let refs: Vec<(&str, &[u8])> = files
                .iter()
                .map(|(path, data)| (path.as_str(), data.as_slice()))
                .collect();
            if let Err(e) = pack.put(OWNER, &refs) {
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
