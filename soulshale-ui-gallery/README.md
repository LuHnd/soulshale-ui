# soulshale-ui-gallery

Demo and test plugin for [`soulshale-ui`](../README.md), built on
[`soulshale-ui-sdk`](../soulshale-ui-sdk).

On enable it:

- registers the 30 glyphs of the icon font `soulshale-ui-gallery:icons`: sixteen 10×10 icons
  (`gem`, `sapphire`, `heart`, `star`, `alert`, `coin`, `gas`, `pickaxe`, `clock`, `bolt`,
  `shield`, `skull`, `crown`, `key`, `flame`, `scroll`), the 216×28 `logo` wordmark registered
  at 7 px (titles draw text at 4×, so it is 84 px tall with exactly 3 px per art pixel at GUI
  scale 3), and the HUD card strips (see below);
- puts item models and textures into the shared pack: 34 16×16 textures — slot tiles
  (`slot_bg`, `slot_spacer`, `ornament`), the `GALLERY` letter tiles (`tile_g`..`tile_y`),
  buttons (`btn_prev`, `btn_next`, `btn_close`, `icon_info`) and 21 catalog items — with, for
  each `<name>`, the item model definition `assets/soulshale-ui-gallery/items/<name>.json`,
  `models/item/<name>.json` and `textures/item/<name>.png`, addressable as
  `soulshale-ui-gallery:<name>`, plus `assets/soulshale-ui-gallery/readme.txt`;
- starts two tasks: one per second for the HUD/FX demo and one every 4 ticks (5 fps) for the
  map canvas.

On join it sets two HUD widgets: `main` (priority 10, action-bar fallback) and `blink`
(priority -5, hidden; on the `limits` page it is toggled with `set_visible` every 5 s).

## HUD cards

Each card page draws a 250×60 card from six 250×10 strip glyphs, one per HUD row: a per-page
header strip (`head_*`) and five shared body strips (`body_1`..`body_5`). The strips are
registered with ascent 7, so a strip starts at the top of its line and six strips on
consecutive rows tile the card without gaps. A card row is the strip glyph, then 249 px of
negative space in the core's space font (`soulshale-ui:space`), then the live text: the
negative space cancels the strip's 249 px advance, so the live text starts at the strip's left
edge and renders on top of it. `panel` shows the same layout with the last input/dialog values;
`limits` has no card and tests wrapping, CJK glyphs, an empty line and `max_rows = 16`.

Every line stays within the 250 px wrap width; the log line `gallery: measure page ...` prints
the row count and widest line every 10 s. A vanilla client at GUI scale 3 draws six boss-bar
rows in the top third of the screen, which is exactly one card.

## Commands

`/gallery`, `/gallery next`, `/gallery prev`, `/gallery <page>`, `/gallery hud`.

| Page | Shows |
|---|---|
| `status` | pack state, HUD switch, page and counters, pack size/revision, commands |
| `mining` | gas/vital bars, gold, sapphire and gem counts, depth, torches, alarm line |
| `map` | 24×4 tactical map of block glyphs with bitmap icons (player, gas, extraction, hostiles) and a legend |
| `chat` | squad chat with coloured names and timestamps |
| `notices` | five notifications with icons and tags |
| `quests` | chapter summary and four quest progress bars |
| `styles` | bold/italic/underline/strike, colours, gradient, icon row, hex colour and custom font |
| `limits` | 18 lines with wrapping, CJK glyphs and an empty line, cut to `max_rows = 16`; `blink` toggled every 5 s |
| `panel` | the strip-glyph card, how it works, and the last input/dialog values |

| Command | Shows |
|---|---|
| `/gallery menu` | 9×6 Gallery Shop menu: 3 pages of 7 of 21 items, header ornament + `GALLERY` letter tiles + close button, ornament-framed item rows, spacer row, prev/info/next footer. Item clicks select (glint and a lore line) with a toast and particles; `prev`/`next` update the menu in place |
| `/gallery input` | anvil text prompt (`menu_submit`); the value appears in chat, as a toast and on the `panel` page |
| `/gallery dialog` | multi-action Broadcast dialog with text, boolean, single-option and number-range inputs; Apply shows a title toast with sound |
| `/gallery confirm` | confirmation dialog that clears or keeps the stored demo state |
| `/gallery close` | `close_owner` |
| `/gallery fx` | toggles the FX demo: logo title + subtitle, sound, 3 s action bar, sidebar (`Rank`, `Uptime`, `Page`, `Gas` mini bar, `Gold`, `Vitals`, domain, hint) and tab list header/footer |
| `/gallery canvas` | puts a `filled_map` canvas in the main hand, drawn at 5 fps: 128×128 dashboard with a 2× gem PNG, radar rings/sweep/blips, 19-bar spectrum, `GAS`/`HP` values and bars, frame timer and an orbiting cursor; a flush sends the 118×86 dirty band |
| `/gallery canvas stop` | releases the map session |

`/ui debug` from the core plugin prints the pack/HUD state, FX owners, menu session and maps.

## Build

The gallery depends on `../soulshale-ui-sdk`, so run the build from the repository root
workspace:

```sh
docker run --rm -v "$PWD:/repo" -w /repo/soulshale-ui-gallery rust:1.99 sh build.sh
```

Writes `dist/soulshale-ui-gallery-<version>.soul`.

## Test client

`tools/mcclient.py` is a minimal Minecraft Java client that joins an offline server and logs
pack offers, boss bars, titles, action bar, tab list, sounds, scoreboard updates, menus,
dialogs and map patches. `--commands` accepts chat commands or player actions:

| Entry | Action |
|---|---|
| `@click <slot> [button] [mode]` | click a slot of the open menu |
| `@rename <text>` | type into the anvil name field |
| `@dialog <action> [key=value ...]` | click a dialog button with inputs |
| `@closecontainer` | close the open menu from the client |

```sh
python tools/mcclient.py --mode load --seconds 20 \
  --commands "4:gallery menu,6:@click 52,8:@click 16,10:@click 8,12:ui debug"
```

`--mode` selects the pack reply: `load`, `decline` or `discard`.
