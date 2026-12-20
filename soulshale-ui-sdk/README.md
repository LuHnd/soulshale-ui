# soulshale-ui-sdk

Typed builders and wrappers for the services of the [`soulshale-ui`](../README.md) plugin.
Requires Soulshale 0.1.0-beta.34 or newer. `SoulUi::hud` is found only when the
`soulshale-ui-hud` service is version 2 (widget specs with `trim`);
`IconsService::register_ascent` needs `soulshale-ui-icons` version 2 (the version 1 calls
`register`, `remove` and `clear` work on both).

| Service | SDK |
|---|---|
| `soulshale-ui-pack` | `SoulUi::pack` → `PackService` |
| `soulshale-ui-hud` | `SoulUi::hud` → `HudService`, `Widget`, `Fallback`, `PackState` |
| `soulshale-ui-icons` | `SoulUi::icons` → `IconsService`, `IconChar` |
| `soulshale-ui-fx` | `SoulUi::fx` → `FxService`, `ActionBar`, `Title`, `Toast`, `Sound`, `Particle`, `Sidebar`, `Tab` |
| `soulshale-ui-menu` | `SoulUi::menu` → `MenuService`, `MenuSpec`, `MenuSlot`, `InputSpec`, `DialogSpec`, `DialogButton`, `Session` |
| `soulshale-ui-map` | `SoulUi::map` → `MapService`, `MapSpec`, `Cursor`, `Canvas`, `Image`, `Color` |

Mutating calls return `Result<bool>` (`Ok(true)` = changed, `Ok(false)` = `UNCHANGED`) or
`Result<()>`; other calls return their value. Failures are `Err(Error(code))` with the core
status codes. Event parsers (`MenuClick`, `MenuClose`, `MenuSubmit`, `DialogAction`) live in
`events` and parse the payloads of `soulshale-ui:menu_click`, `soulshale-ui:menu_close`,
`soulshale-ui:menu_submit` and `soulshale-ui:dialog_action`.

## Usage

```toml
[dependencies]
soulshale-plugin = { git = "https://github.com/hthoene/soulshale", tag = "v0.1.0-beta.34+mc26.4" }
soulshale-ui-sdk = { path = "../soulshale-ui-sdk" }
```

```toml
# plugin.toml
soft-depends = ["soulshale-ui"]
```

```rust
use soulshale_ui_sdk::prelude::*;

let ui = SoulUi::find();   // in enable; each service is Option<Service>
let hud = ui.hud.ok_or(Error::new(code::DISABLED))?;
```

### Text

`UiText` builds JSON text components. Plain strings stay JSON strings; `join` wraps parts in
an unstyled root component.

```rust
let line = UiText::join([
    UiText::icon('\u{E000}', "my-plugin:icons"),
    UiText::color(" Gem ", "#FFD166").bold(),
    UiText::plain("12").italic(),
]);
```

Styles: `bold()`, `italic()`, `underlined()`, `strikethrough()`, `font(name)`.

### HUD

```rust
let widget = Widget::new()
    .priority(10)
    .fallback(Fallback::Actionbar)
    .max_rows(4)
    .trim(Trim::Start) // keep the last rows (a chat feed) instead of the first
    .line(line)
    .lines([UiText::plain("Depth: 42")]);
hud.set_widget(player, "my-plugin", "main", &widget)?;
hud.set_visible(player, "my-plugin", "main", false)?;
hud.remove_widget(player, "my-plugin", "main")?;
hud.clear_owner(player, "my-plugin")?;
let m = hud.measure(&[UiText::plain("hello world")], 0)?;
if hud.pack_state(player) == PackState::Loaded { /* overlay visible */ }
hud.set_hud_enabled(player, false)?;
```

### Pack and icons

```rust
pack.put("my-plugin", &[("assets/my-plugin/ui/note.txt", b"hi")])?;
let info = pack.info()?;
pack.remove("my-plugin", "assets/my-plugin/ui/note.txt")?;

let icon = icons.register("my-plugin", "icons", "gem", png_bytes, 8)?;
// UiText::icon(icon.ch, "my-plugin:icons")

// An explicit ascent (0..64 px from the baseline to the glyph top; icons default to height - 1):
// a 10 px HUD strip with ascent 7 starts at the top of its line.
let strip = icons.register_ascent("my-plugin", "icons", "card_header", png_bytes, 10, 7)?;

icons.remove("my-plugin", "icons", "gem")?;
```

### FX

```rust
fx.actionbar(player, "my-plugin", &ActionBar::new(UiText::plain("Saved")).priority(5).ttl_ticks(60))?;
fx.clear_actionbar(player, "my-plugin")?;

fx.title(player, "my-plugin", &Title::new("Boss down").subtitle("+250 gold").timing(5, 50, 10))?;
fx.clear_title(player, "my-plugin")?;

fx.toast(player, "my-plugin", &Toast::new("Quest complete").subtitle("The Deep Mine"))?;
fx.toast(player, "my-plugin", &Toast::new("Copied").style(ToastStyle::ActionBar).sound(""))?;

fx.sound(player, "my-plugin", &Sound::new("minecraft:ui.button.click").source("ui"))?;
fx.particle(player, "my-plugin", &Particle::new("minecraft:happy_villager").count(6).spread(0.3, 0.3, 0.3))?;

fx.sidebar(player, "my-plugin", &Sidebar::new("Stats").line("Kills: 12").line("Gold: 340"))?;
fx.clear_sidebar(player, "my-plugin")?;
fx.tab(player, "my-plugin", &Tab::new().header("My Server").footer("online: 3"))?;
fx.clear_tab(player, "my-plugin")?;
fx.clear(player, "my-plugin")?;
```

### Menus, input and dialogs

```rust
let menu = MenuSpec::new("shop")
    .title(UiText::color("Shop", "#FFD166"))
    .context("page=0")
    .layout("generic_9x3")
    .slot(MenuSlot::new(13, "minecraft:diamond")
        .name(UiText::plain("Diamond"))
        .lore([UiText::plain("Costs 5 gold")])
        .item_model("my-plugin:slot_bg") // minecraft:item_model from the pack
        .button("buy"));
let session: Session = menus.open(player, "my-plugin", &menu)?;

// replace the page in place:
let next = MenuSpec::new("shop").context("page=1").layout("generic_9x3").slots(new_slots);
menus.update(player, "my-plugin", session, &next)?;
menus.close(player, "my-plugin", session)?;
menus.close_owner(player, "my-plugin")?;
```

Text prompt (anvil; result arrives as `soulshale-ui:menu_submit`):

```rust
let session = menus.open_input(player, "my-plugin",
    &InputSpec::new("rename").title("Type a name").initial("Steve"))?;
```

Dialog (buttons and inputs arrive as `soulshale-ui:dialog_action`):

```rust
let dialog = DialogSpec::new("announce")
    .title("Broadcast")
    .line("Compose a short announcement.")
    .text_input("title", "Title", "Server event", Some(32))
    .bool_input("loud", "Bold title", true)
    .option_input("color", "Color", &[("gold", "Gold"), ("aqua", "Aqua")], Some("gold"))
    .number_input("seconds", "Show for (seconds)", 1.0, 30.0, Some(1.0), Some(5.0))
    .actions([
        DialogButton::new("apply", "Apply"),
        DialogButton::new("cancel", "Cancel"),
    ]);
let session = menus.open_dialog(player, "my-plugin", &dialog)?;
```

`DialogSpec::dialog_type(DialogType::Confirmation)` with `.yes_no(yes, no)` builds a
confirmation; `DialogType::Notice` with `.action(button)` a notice.
`menus.update_dialog(player, owner, session, &dialog)` replaces a dialog in the same session.

```rust
load.on_custom("soulshale-ui:menu_click")?.handle(|this, _ctx, e| {
    if let Ok(text) = std::str::from_utf8(e.data())
        && let Some(click) = MenuClick::parse(text)
        && click.owner == "my-plugin"
    {
        // click.session, click.menu, click.context, click.slot, click.button, click.mouse, click.click
    }
    Ok(())
})?;
```

### Map canvas

```rust
let map_id = maps.create("my-plugin", &MapSpec::new().locked(true))?;
let mut canvas = Canvas::new();
canvas.text_centered(4, "HELLO", Color::WHITE, 1);
canvas.progress(8, 20, 112, 8, 0.62, Color::DARK, Color::GREEN);
canvas.flush(&maps, "my-plugin", map_id)?;   // blits the dirty box and sends the dirty patch

maps.cursors("my-plugin", map_id, &[Cursor::at_pixel(64, 64).rotation(8)])?;
maps.viewers("my-plugin", map_id, &[player])?;
maps.destroy("my-plugin", map_id)?;
```

`Canvas` has `fill_rect`, `frame`, `progress`, `text`, `text_centered`, `image`, `image_png`,
`pixel`, `clear` and tracks its own dirty rectangle. `Image::from_png(bytes)` decodes an icon
or picture. Give the player a `filled_map` with `minecraft:map_id` set to `map_id`.
