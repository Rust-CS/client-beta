# RustClient — Project Guide & Agent Notes

A Counter-Strike 1.6 client written from scratch in Rust (edition 2024, `unsafe_code = "forbid"`). Reads game files from the user's Steam Half-Life/cstrike install (`~/.steam/steam/steamapps/common/Half-Life/cstrike`, overridable with `--game-dir`); no game assets are stored in this repository.

## Workspace Layout

- `crates/bsp` — GoldSrc BSP v30 parser, faces, lightmaps, clipping hulls, PVS
- `crates/demo` — `.dem` demo parser (segments and all frame kinds)
- `crates/gui` — Retained VGUI-style UI panels, `.res`/localization imports, clipped wgpu glyph/image layer
- `crates/i18n` — Localization (`en.toml`, `ru.toml`, user overlays in `<config>/locales/`, pluralization/placeholder validation, `LC_ALL` → `LC_MESSAGES` → `LANG` fallback)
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

- **Full Localization (`crates/i18n`, `crates/rustclient/src/localization.rs`)**: English & Russian translations across main menu, all Options tabs, Server Browser, binds, HUD, MOTD, and optional Discord RPC language toggle (default English). Switchable live in `Options → Other → Language` (persisted in `config.toml`), via `--lang`, or `i18n_reload`.
- **Options UI Reorganization (`crates/rustclient/src/menu/utility/options/`, `hud_preview.rs`)**:
  - Merged `Keyboard` + `Mouse` into **Controls** (`Keyboard` / `Mouse` sub-tabs, default `Keyboard`).
  - Merged `Audio` + `Voice` into **Audio** (output device selector with live apply + "Test sound" button playing CS 1.6 "Go, go, go!").
  - Added **Game** tab (after Multiplayer) with **HUD** (RGB) and **Crosshair** (length, gap incl. negative, thickness, opacity, outline, T-shape, dot, shadow, dynamic) sub-tabs, both with live real-engine map previews (default `de_dust2`, selectable map & normal/bright/dark lighting).
- **Discord Rich Presence & Linux Integration (`crates/rustclient/src/discord_rpc.rs`, `single_instance.rs`)**: Background-thread Discord IPC (Linux IPC, `--rustclient-url` join invites, `rustclient.desktop` window class matching, 5 RPC assets: `rustclient`, `team_ct`, `team_t`, `spectator`, `demo`) and single-instance lock (`~/.cache/rustclient/instance.lock`).
- **FastDL (`crates/rustclient/src/fastdl.rs`)**: Concurrent HTTP/HTTPS downloader (up to 5 active requests, 3 retries).
- **Extended Kill Feed (`crates/rustclient/src/kill_feed.rs`, `assets/kill_rarity.spr`)**: NextClient-style top-right kill notices supporting ReGameDLL `mp_deathmsg_flags` rarity icons (headshot, blind, noscope, penetrated, through smoke, flash assist, domination, revenge, in-air) and server-sent custom weapon sprites (`DeathMsgWpn`).
- **Spectator Overview Maps (`crates/rustclient/src/overview.rs`)**: `overviews/<map>.txt` + BMP layer loading and world-to-UV projection for spectator/radar overviews.
- **Engine Parity & Pending Work**:
  - Fixed M4A1 silenced/unsilenced animations & sounds (verified on LAN Protocol 48), frame-bound model sounds/muzzle flashes, ambient WAV looping & volume/pitch sync, surface/water/ladder/crouch footsteps, jump gravity, and FPS-independent auto-fire rate.
  - Movement prediction is active (0.008–0.014 unit max error on local Dust2); **weapon prediction** in live play is still pending (currently waits for server confirmation).
- **CI & Releases (`.github/workflows/build.yml`, `.github/release-notes.md`)**: GitHub Actions builds standalone Linux (`rustclient`) and Windows (`rustclient.exe`) release binaries; `v0.1.0-beta.1` released on `Rust-CS/client-beta`.

## Verification Commands

- Headless menu / dialog checks:
  `cargo run --release -- --check --menu --shot target/menu.ppm`
- Headless map / demo checks:
  `cargo run --release -- --check --shot frame.ppm <path/to/map.bsp|demo.dem>`
- Headless LAN live check:
  `cargo run --release -- --connect 127.0.0.1:27015 --check --shot target/lan.ppm`
