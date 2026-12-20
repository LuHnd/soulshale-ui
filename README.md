# soulshale-ui

UI core plugin for [Soulshale](https://github.com/hthoene/soulshale). One plugin provides a
shared resource pack and six services other plugins build UI on:

| Service | Purpose |
|---|---|
| `soulshale-ui-pack` | shared resource pack: HTTP, versions, ETag, dedup |
| `soulshale-ui-hud` | HUD widgets in the top-left corner (boss bars + shader + pack) |
| `soulshale-ui-icons` | PNG images as bitmap-font glyphs |
| `soulshale-ui-fx` | action bar, titles, toasts, sounds, particles, sidebar, tab list |
| `soulshale-ui-menu` | chest menus, anvil text prompts, native dialogs |
| `soulshale-ui-map` | 128×128 map canvases with dirty rectangles and cursors |

The workspace also contains [`soulshale-ui-sdk`](soulshale-ui-sdk), a typed Rust wrapper for
plugin authors, and [`soulshale-ui-gallery`](soulshale-ui-gallery), a demo plugin.

## Screenshots

From `soulshale-ui-gallery` on Minecraft 26.4 with only the server's resource pack (1920×991,
GUI scale 3):

| | |
|---|---|
| ![Chest menu](screenshots/menu.png) Gallery Shop: 9×6 chest menu with pack item models and icon tooltips (`/gallery menu`) | ![FX](screenshots/fx.png) Logo title, sidebar, action bar and HUD card (`/gallery fx`) |
| ![Map canvas](screenshots/canvas-map.png) Map canvas in hand: gem icon, radar, spectrum and bars (`/gallery canvas`) | ![Dialog](screenshots/dialog.png) Native dialog with text, toggle, option and range inputs (`/gallery dialog`) |
| ![HUD: mining](screenshots/hud-mining.png) HUD card: mining telemetry (`/gallery mining`) | ![HUD: text styles](screenshots/hud-styles.png) HUD card: text styles, colours, gradient and icon font (`/gallery styles`) |
| ![HUD: tactical map](screenshots/hud-map.png) HUD card: tactical map with bitmap icons (`/gallery map`) | ![HUD: strip glyphs](screenshots/hud-panel.png) HUD card: six 250×10 strip glyphs with live text on top (`/gallery panel`) |

The HUD cards are drawn from six 250×10 strip glyphs (`head_*` and `body_1`..`body_5`) joined
with negative space in the core's space font; see [`soulshale-ui-gallery`](soulshale-ui-gallery).

## Install

Requires Soulshale 0.1.0-beta.34 or newer (built against
`soulshale-plugin` v0.1.0-beta.34+mc26.4).

Put `soulshale-ui-<version>.soul` into the server's `plugins/` folder and set `port` in
`plugins/soulshale-ui/config.toml` to a TCP port players can reach. The pack is served there
(or through `public-url` behind a proxy) and offered on join.

| Key | Default | |
|---|---|---|
| `port` | `0` | TCP port for the pack; `0` disables the pack (no HUD overlay) |
| `prompt` | empty | Text shown when the pack is offered |
| `bind` | `0.0.0.0` | Address the HTTP server listens on |
| `public-url` | empty | Base URL behind a proxy/TLS, e.g. `https://play.example.com/pack` |
| `threads` | `4` | HTTP workers (1..16) |
| `required` | `0` | Require the pack (1) or not (0) |
| `max-pack-mb` | `64` | Pack size limit in MiB (1..512) |
| `rebuild-delay-ms` | `1000` | Debounce before a rebuild |
| `keep-versions` | `2` | Pack versions kept for running downloads (1..8) |
| `rows` | `5` | Most HUD lines (1..20) |
| `width` | `250` | Wrap width in GUI pixels (50..1000) |
| `x`, `y` | `4`, `4` | First line position in GUI pixels from the top-left corner |
| `line` | `10` | Line height in GUI pixels |
| `per-owner-rows` | `0` | Row quota per plugin; `0` = none |

## Using the services

Consumers declare `soft-depends = ["soulshale-ui"]` in `plugin.toml`. The typed SDK crate is in
`soulshale-ui-sdk/`:

```rust
use soulshale_ui_sdk::prelude::*;

let ui = SoulUi::find();
let hud = ui.hud.ok_or(Error::new(code::DISABLED))?;
hud.set_widget(player, "my-plugin", "main", &Widget::new().line("Hello"))?;
```

Raw tables are in [src/abi.rs](src/abi.rs); find them with
`soulshale_plugin::find_service::<UiHud>("soulshale-ui-hud")`. Service versions: `UiPack`,
`UiFx`, `UiMenu` and `UiMap` are version 1; `UiHud` is provided as version 2 (same table layout;
widget specs gained `trim`); `UiIcons` is provided as version 2 (the version 1 table prefix
plus `register_ascent` appended to the table). Raw callers that send `trim` need `UiHud`
version 2 and raw callers of `register_ascent` need `UiIcons` version 2. The SDK's
`SoulUi::find()` exposes `hud` only when `UiHud` version 2 is present; the icons service is
found with version 1 and `register_ascent` returns `DISABLED` on a version 1 table.

All functions are thread-safe and return a status code:

| Code | Name | Code | Name |
|---|---|---|---|
| 0 | `OK` | 12 | `BAD_SPEC` |
| 1 | `UNCHANGED` | 13 | `NOT_OWNER` |
| 2 | `INVALID` | 14 | `NOT_FOUND` |
| 10 | `BAD_PATH` | 15 | `TOO_LARGE` |
| 11 | `BAD_JSON` | 16 | `LIMIT` |
| 17 | `NO_PACK` | 18 | `DISABLED` |
| 19 | `INTERNAL` | | |

An **owner** is the calling plugin's id (`[a-z0-9_-]{1,64}`). `soulshale-ui` and `minecraft`
are reserved. Strings are `(ptr, len)` UTF-8; JSON specs are capped at 64 KiB.

### Shared limits

| What | Limit |
|---|---|
| HUD rows / width | 20 / 50..1000 px |
| HUD widget lines | 64 |
| `measure` lines | 4096 |
| pack `put` batch | 1024 files |
| icons per `(owner, font)` | 1024 (`U+E000..U+E3FF`) |
| icon PNG | 256×256 px, 64 KiB |
| action bar TTL | 1200 ticks |
| sidebar lines | 15 |
| menu slots / lore lines | 54 / 32 |
| dialog body / inputs / buttons | 16 / 16 / 16 |
| maps per owner / total | 32 / 256 |
| map size / cursors / viewers | 128×128 / 32 / 64 |

---

## `soulshale-ui-hud`

Widgets are rendered only in the top-left corner (`slot: "top_left"`). Lines are carried by
per-player boss bars whose text is moved into the corner by the pack's `text.vsh` shader. The
first row starts at `x, y`, each next row is `line` pixels lower, lines wrap at `width`, and at
most `rows` rows are shown.

A line is a Minecraft text component: text parts with `color`, `bold`, `italic`,
`underlined`, `strikethrough` and `font` (icon fonts from `soulshale-ui-icons`, etc.).

```json
{
  "slot": "top_left",
  "priority": 100,
  "order": 10,
  "max_rows": 3,
  "visible": true,
  "fallback": "actionbar",
  "lines": [
    [{"text": "\uE000 ", "color": "#FFD166", "font": "my-plugin:icons"},
     {"text": "Mine", "color": "#FFFFFF", "bold": true}],
    {"text": "Depth: 42", "color": "#A0A0A0"}
  ]
}
```

`UiHud`:

- `set_widget(player, owner, key, spec_json)`, `remove_widget(player, owner, key)`
- `set_visible(player, owner, key, visible)`, `clear_owner(player, owner)`
- `measure(lines_json, width, out)` → `{ rows, widest_px, height_px }` (`width = 0`: config width)
- `pack_state(player)`: 0 none, 1 pending, 2 loaded, 3 declined, 4 failed, 5 discarded
- `set_hud_enabled(player, enabled)`, `hud_enabled(player)` — the player's `/hud` switch

Widgets are ordered by `priority` (higher first), `order` (lower first), then owner and key.
`max_rows` cuts a widget after wrapping; `per-owner-rows` quotas rows per owner; `fallback`
(`none`, `actionbar`, `chat`) is used while the pack is not loaded. `trim` (`"end"` by default,
or `"start"`) chooses which rows go when a widget has more rows than `max_rows` or the HUD has
room for: `"end"` keeps the first rows, `"start"` keeps the last ones (a chat feed). The action
bar fallback is registered in the FX action bar slot under the internal owner `soulshale-ui` at
priority 0.

## `soulshale-ui-pack`

Pack files live under `assets/<owner>/...`.

- `put(owner, files, count)`: atomically add/replace files; one bad path applies nothing;
  identical bytes answer `UNCHANGED` without a rebuild.
- `remove(owner, path)`, `clear(owner)` (owner files only; icon service files stay).
- `info(out)`: state (0 off, 1 building, 2 ready), revision, files, bytes, zip SHA-1.

Rebuilds are debounced (`rebuild-delay-ms`) and deterministic. Versions are served at
`/pack-<sha1[..8]>.zip` with `GET`/`HEAD`, `ETag`/`If-None-Match` (304) and immutable caching.

## `soulshale-ui-icons`

Registers PNG images as glyphs of `<owner>:<font>`, generating
`assets/<owner>/textures/ui/<font>/<name>.png` and `assets/<owner>/font/<font>.json`.

- `register(owner, font, name, png, height, out_char)`: PNG ≤ 256×256 and 64 KiB, `height`
  1..64 GUI pixels; the ascent is `height - 1`; returns the code point (`U+E000..U+E3FF`); same
  name keeps its code point.
- `register_ascent(owner, font, name, png, height, ascent, out_char)` (`soulshale-ui-icons`
  version 2): the same with an explicit `ascent` (0..64 GUI pixels from the baseline up to the
  glyph top). The glyph starts `ascent` pixels above the text baseline: 10 px icons with
  ascent 9 sit 2 px above their line, and `ascent = 7` puts the glyph top on the line top (the
  baseline is 7 px below it). Keep a glyph inside its boss-bar row band (text rows sit in
  19 px bands; taller glyphs are placed per vertex and come out misplaced): the gallery draws
  its 250×60 HUD cards as six 10 px strips with ascent 7.
- `remove(owner, font, name)`, `clear(owner)`.

Use the returned character as `{"text": "\uE000", "font": "<owner>:<font>"}`.

## `soulshale-ui-fx`

All calls take `(player, owner, spec_json)`.

- **`actionbar`**: `{"text": <component>, "priority": 0, "ttl_ticks": 0}`; `{"clear": true}`
  removes the owner's entry. One shared slot per player: highest priority wins, ties go to the
  latest; a TTL (0..1200 ticks) hides the entry and reveals the next one.
- **`title`**: `{"title": <component>, "subtitle": <component>, "fade_in": 10, "stay": 70, "fade_out": 20}`
  (0..1200 each) or `{"clear": true}`.
- **`toast`**: `{"title", "subtitle", "style": "title"|"actionbar", "sound": "minecraft:...",
  "volume", "pitch", "fade_in", "stay", "fade_out", "priority"}`. Default sound
  `minecraft:entity.player.levelup`; `""` disables it. Action bar style uses `stay` as TTL.
- **`sound`**: `{"id", "source": "master"|"music"|...|"ui"|0..10, "volume": 1, "pitch": 1, "pos": [x,y,z], "seed"}`.
  Without `pos` plays at the player's ears.
- **`particle`**: `{"id", "count": 1, "dx", "dy", "dz", "speed", "pos": [x,y,z], "force"}`.
  `id` takes `/particle` syntax (including SNBT options).
- **`sidebar`**: `{"title": <component>, "lines": [<component>, ...]}` (up to 15) or
  `{"clear": true}`. Private per-player scoreboard shown instead of the main scoreboard; last
  caller wins; clearing restores the main scoreboard.
- **`tab`**: `{"header": <component>, "footer": <component>}` or `{"clear": true}`.
- **`clear`**: removes the owner's action bar entry, sidebar and tab list.

## `soulshale-ui-menu`

One session per player; the session id and your `context` string are echoed in events.

- `open(player, owner, spec_json, out_session)` — replaces any open session (close event reason
  `replaced`).
- `update(player, owner, session, spec_json)` — updates a chest menu in place (same session,
  same layout) or shows a new dialog definition for a dialog session; input prompts cannot be
  updated.
- `close(player, owner, session)`, `close_owner(player, owner)`.

Common spec fields: `kind` (`"menu"` default, `"input"`, `"dialog"`), `id` (echoed as `menu` /
`dialog`), `context` (≤1024 chars), `title` (component).

### Chest menu

```json
{
  "kind": "menu", "id": "shop", "context": "page=0", "title": {"text": "Shop"},
  "layout": "generic_9x3",
  "slots": [
    {"slot": 13, "item": "minecraft:diamond", "count": 1,
     "name": {"text": "Diamond"}, "lore": [{"text": "Costs 5 gold"}],
     "glint": true, "item_model": "my-plugin:slot_bg", "button": "buy"}
  ]
}
```

`layout` is `generic_9x1`..`generic_9x6` (with or without `minecraft:`). Each slot has an `item`
(base stack), optional `count`, `name` and `lore` components, `glint`, `item_model` and a
`button` id. `item_model` sets the `minecraft:item_model` component to `<namespace>:<path>`,
the item model definition `assets/<namespace>/items/<path>.json` contributed to the pack, so a
plugin can replace the vanilla look of its items with its own textures. Slots are unique and
inside the layout. Menus are read-only: clicks and drags in them are cancelled by the core and
reported as events; inventories are never modified.

### Input prompt

```json
{"kind": "input", "id": "rename", "context": "c", "title": "Rename", "initial": "Steve"}
```

Opens an anvil with a named paper; clicking the result slot reports `menu_submit` with the
typed value and closes the menu (close reason `action`).

### Dialog

```json
{
  "kind": "dialog", "id": "announce", "context": "c",
  "dialog_type": "multi_action",
  "title": {"text": "Broadcast"},
  "body": [{"text": "Compose an announcement."}],
  "inputs": [
    {"type": "text", "key": "title", "label": {"text": "Title"}, "initial": "Server event", "max_length": 32},
    {"type": "boolean", "key": "loud", "label": {"text": "Bold title"}, "initial": true},
    {"type": "single_option", "key": "color", "label": {"text": "Color"},
     "options": [{"id": "gold", "display": "Gold", "initial": true}, {"id": "aqua", "display": "Aqua"}]},
    {"type": "number_range", "key": "seconds", "label": {"text": "Show for"}, "start": 1, "end": 30, "step": 1, "initial": 5}
  ],
  "actions": [
    {"id": "apply", "label": {"text": "Apply"}, "tooltip": {"text": "Show it"}},
    {"id": "cancel", "label": {"text": "Cancel"}}
  ],
  "can_close_with_escape": true, "pause": false, "after_action": "close"
}
```

- `dialog_type`: `notice` (`action` button), `confirmation` (`yes`/`no`) or `multi_action`
  (`actions`, 1..16).
- `body`: component or array (≤16).
- `inputs` (≤16, unique keys `[a-z0-9_]{1,32}`, not `session`/`action`): `text`, `boolean`,
  `single_option`, `number_range` as in the example, with optional `max_length`, `width`,
  `on_true`/`on_false`, `label_format`.
- Buttons: `id` (`[a-z0-9_-]{1,64}`), optional `label`, `tooltip`, `width`.
- `after_action`: `close` (default), `none`, `wait_for_response`.
- Button clicks arrive as `soulshale-ui:dialog_action` with `action` = button id and `inputs`
  keyed by input keys. Closing with Escape sends no event.

### Events

| Event | Payload fields |
|---|---|
| `soulshale-ui:menu_click` | `player`, `session`, `owner`, `menu`, `context`, `slot`, `button` (or null), `mouse`, `click` (`pickup`, `quick_move`, `swap`, `clone`, `throw`, `quick_craft`, `pickup_all`) |
| `soulshale-ui:menu_close` | `player`, `session`, `owner`, `menu`, `context`, `kind` (`menu`/`input`/`dialog`), `reason` (`player`, `plugin`, `replaced`, `server`, `leave`, `action`, `error`) |
| `soulshale-ui:menu_submit` | `player`, `session`, `owner`, `menu`, `context`, `value` |
| `soulshale-ui:dialog_action` | `player`, `session`, `owner`, `dialog`, `context`, `action`, `inputs` |

Custom events are subscribed with `load.on_custom(name)` in `load`; payloads are UTF-8 JSON.
`menu_click` is emitted for clicks inside the menu slots (other clicks are cancelled silently).

## `soulshale-ui-map`

A map session is a 128×128 colour canvas backed by a real map id. Show it by giving the player
a `minecraft:filled_map` item with `minecraft:map_id` set to the map id (or put it in an item
frame). The core marks the map plugin-drawn so the world does not overwrite it.

- `create(owner, spec_json, out_id)`: `{"scale": 0..4, "locked": true, "dimension": "minecraft:overworld", "x": 0, "z": 0, "viewers": ["<uuid>", ...]}`.
- `blit(owner, map_id, x, y, width, height, rgba, len)`: upload RGBA pixels (alpha < 128 is
  transparent; other pixels are matched to the nearest map palette colour) and mark the
  changed pixels' bounding box dirty.
- `present(owner, map_id)`: send the dirty rectangle and pending cursors to the map's holders
  plus extra viewers. Nothing is sent without viewers; the dirty area stays pending.
- `cursors(owner, map_id, json)`: array of `{"kind": "minecraft:player", "x": -128..127, "z": -128..127, "rotation": 0..15, "name": <component>}`.
- `viewers(owner, map_id, json)`: array of extra viewer UUID strings.
- `destroy(owner, map_id)`: release the session (the map id stays in the world's map store).

## SDK

[`soulshale-ui-sdk`](soulshale-ui-sdk) wraps all services with typed builders (`Widget`,
`ActionBar`, `Title`, `Toast`, `Sidebar`, `MenuSpec`, `DialogSpec`, `Canvas`, ...) and parses
the events (`MenuClick`, `MenuClose`, `MenuSubmit`, `DialogAction`). See
[soulshale-ui-sdk/README.md](soulshale-ui-sdk/README.md).

## Other events

- `soulshale-ui:pack_state` — `{"player", "state"}`
- `soulshale-ui:pack_rebuilt` — `{"revision", "sha1", "files", "bytes"}`
- `soulshale-ui:hud_toggled` — `{"player", "enabled"}`

## Commands and permissions

Permission `soulshale-ui.use` (default true).

- `/hud [toggle|on|off|status|pack]` — HUD switch, state, re-offer the pack.
- `/ui` — list services; `/ui debug` — current state for the player.

## Build

```sh
docker run --rm -v "$PWD:/src" -w /src rust:1.99 sh build.sh
```

Writes `dist/soulshale-ui-<version>.soul` for Linux x86_64 (glibc 2.28+). Run all workspace
tests with `cargo test --release --workspace`.
