# soulshale-ui-gallery

Demo and test plugin for [`soulshale-ui`](../README.md), built on
[`soulshale-ui-sdk`](../soulshale-ui-sdk).

On enable it registers seven bitmap icons (`gem`, `heart`, `star`, `alert`, `coin`, `gas`, and a
160×10 `panel` glyph), adds `assets/soulshale-ui-gallery/readme.txt` to the pack, and starts
two tasks: one per second for the HUD/FX demo and one every 4 ticks (5 fps) for the map canvas.
On join it sets three HUD widgets: `main` (priority 10, action-bar fallback), `status`
(priority -10) and `blink` (priority -5, hidden until the `limits` page).

## Commands

`/gallery`, `/gallery next`, `/gallery prev`, `/gallery <page>`, `/gallery hud`.

| Page | Shows |
|---|---|
| `status` | pack state, HUD switch, page, counters |
| `mining` | gas/HP bars, gold and diamonds, depth |
| `map` | ASCII mine map, one coloured block glyph per cell |
| `chat` | chat panel with coloured names |
| `notices` | notifications with bitmap icons |
| `quests` | quest tracker with progress |
| `styles` | bold/italic/underline/strike, colours, gradient, icon font |
| `limits` | 18 lines with wrapping, CJK glyphs, an empty line, `max_rows = 16`; `blink` toggled with `set_visible` every 5 s |
| `panel` | one baked 160×10 PNG glyph and the last input/dialog values |

| Command | Shows |
|---|---|
| `/gallery menu` | paginated 9×3 chest menu with icons in item names; `prev`/`next` update in place, item clicks select and glint, `Close` closes |
| `/gallery input` | anvil text prompt (`menu_submit`); the value appears in chat, as a toast and on the `panel` page |
| `/gallery dialog` | multi-action dialog with text, boolean, single-option and number-range inputs; Apply shows the result as a toast with sound |
| `/gallery confirm` | confirmation dialog that clears or keeps the stored demo state |
| `/gallery close` | `close_owner` |
| `/gallery fx` | toggles the FX demo: title, toast, sounds, particles, 3 s action bar, live sidebar and tab list header/footer |
| `/gallery canvas` | puts a `filled_map` canvas in the main hand, drawn at 5 fps (static header, PNG icon, animated bars, moving cursor) |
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
  --commands "4:gallery menu,6:@click 26,8:@click 13,10:@click 4,12:ui debug"
```

`--mode` selects the pack reply: `load`, `decline` or `discard`.
