# soulshale-hud

A [Soulshale](https://github.com/hthoene/soulshale) plugin: text in the top-left corner of the screen for other plugins, and one resource pack for all of them.

Minecraft has no HUD a server can draw on. Each line goes into a boss bar only its player sees; the resource pack hides those bars and moves their text to the corner. Players who decline the pack see nothing.

## Setup

Set `port` in `plugins/soulshale-hud/config.toml` to a TCP port open to players. The pack is served there over HTTP at the address players connect to, and offered on join. Plugins that add files to it rebuild it; players online get the new one.

| Key | Default | |
|---|---|---|
| `port` | `0` | TCP port serving the pack; `0`: no pack, no HUD |
| `prompt` | empty | Text the client shows when it offers the pack |
| `rows` | `5` | Most lines on screen |
| `width` | `250` | Widest line in GUI pixels; longer text wraps |
| `x`, `y` | `4`, `4` | Where the first line starts, in GUI pixels from the top-left corner |
| `line` | `10` | Distance between lines in GUI pixels |

Boss bars are drawn only in the top third of the screen: about 5 lines at a large GUI scale. White boss bars are taken for the HUD; other plugins should use other colors.

## For plugins

Declare `soft-depends = ["soulshale-hud"]` (or `depends`) in `plugin.toml`, copy the `Hud` table from [src/lib.rs](src/lib.rs) and find it in `enable`:

```rust
// SAFETY: version 1 of the service is `Hud`.
let hud = unsafe { soulshale_plugin::find_service::<Hud>("soulshale-hud") }?.map(|(hud, _version)| hud);
```

- `add_file(path, data)`: adds a file under `assets/` to the pack, e.g. a font.
- `set_lines(player, key, json)`: replaces the lines a plugin shows a player under its key. `json` is an array of text components; `text`, `extra`, `color`, `font`, `bold`, `italic`, `underlined` and `strikethrough` count. `[]` removes them. Keys show in the order they were first used.
- `has_pack(player)`: whether the player loaded the pack.

Example: [soulshale-twitch](https://github.com/LuHnd/soulshale-twitch) puts its badge images in the pack and Twitch chat in the HUD.

## Building

```sh
docker run --rm -v "$PWD:/src" -w /src rust:1.99 sh build.sh
```

Writes `dist/soulshale-hud-<version>.soul` for Linux x86_64 (glibc 2.28+). A pushed `v*` tag builds a GitHub release.
