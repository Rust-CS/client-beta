# RustClient — Project Guide & Agent Notes

A Counter-Strike 1.6 client written from scratch in Rust (edition 2024, `unsafe_code = "forbid"`). Reads game files from the user's Steam Half-Life/cstrike install (`~/.steam/steam/steamapps/common/Half-Life/cstrike`, overridable with `--game-dir`); no game assets are stored in this repository.

## Workspace Layout

- `crates/bsp` — GoldSrc BSP v30 parser, faces, lightmaps, clipping hulls, PVS
- `crates/demo` — `.dem` demo parser (segments and all frame kinds)
- `crates/gui` — Retained VGUI-style UI panels, `.res`/localization imports, clipped wgpu glyph/image layer
- `crates/protocol` — Protocol 48 netchan, `svc_*` messages, delta descriptions, packet entities, Steam/LAN auth, FastDL
- `crates/sprite` — GoldSrc `.spr` parser (all 5 orientations, 4 palette formats, frame groups)
- `crates/studio` — `.mdl` v10 studio model parser (bones, controllers, blends, skins, body groups, `T.mdl` / `01.mdl`)
- `crates/rustclient` — Main client binary: wgpu renderer, audio (`pacat`/`pw-cat`/`aplay`), `pm_shared` movement & prediction, weapons, temp entities, particles, HUD, kill feed, overview maps, demo playback, live play, and menus

## Workflow & Preferences (transferred from Claude memory)

1. **Staged workflow (`поэтапно`)**:
   - Split features into small sub-stages.
   - Finish and verify each sub-stage (build, tests, headless `--check --shot` render of a demo/menu/map), commit one sub-feature per commit, then report and continue.
   - Avoid accumulating large uncommitted piles.
   - Note: previously work was done on `demo-playback` while `main` held the base; check current branch before committing.

2. **GUI: like original CS 1.6, but with bugs fixed**:
   - Match original CS 1.6 GameUI layout, fonts, colors, and behavior closely.
   - Where the original GameUI is clearly buggy or inconvenient (e.g., text overflowing buttons, missing check marks in column menus), fix the bug instead of copying it, and explicitly mention the fix in the report.

3. **Clean-room rule (Sources)**:
   - All code is written independently in Rust.
   - Open projects (`Xash3D FWGS`, `ReHLDS`, `ReGameDLL_CS`, `cs16-client`, local `NextClient` / VGUI references) are used **only** to understand file formats, network protocol, and GoldSrc engine behavior — never copy or translate reference code.

## Recent Additions & Active Work

- **Extended Kill Feed (`crates/rustclient/src/kill_feed.rs`, `assets/kill_rarity.spr`)**: NextClient-style top-right kill notices supporting ReGameDLL `mp_deathmsg_flags` rarity icons (headshot, blind, noscope, penetrated, through smoke, flash assist, domination, revenge, in-air) and server-sent custom weapon sprites (`DeathMsgWpn`).
- **Spectator Overview Maps (`crates/rustclient/src/overview.rs`)**: `overviews/<map>.txt` + BMP layer loading and world-to-UV projection for spectator/radar overviews.
- **1:1 Certification Matrix**: Core client features (BSP, studio models, sprites, demos, Protocol 48 live play, prediction, full arsenal, HUD, decals/sprays, room DSP, voice receive/mute, Create Server, `record`/`stop`, `net_graph`) are implemented; focus is on feel parity and regressions against stock CS 1.6.

## Verification Commands

- Headless menu / dialog checks:
  `cargo run --release -- --check --menu --shot target/menu.ppm`
- Headless map / demo checks:
  `cargo run --release -- --check --shot frame.ppm <path/to/map.bsp|demo.dem>`
- Headless LAN live check:
  `cargo run --release -- --connect 127.0.0.1:27015 --check --shot target/lan.ppm`
