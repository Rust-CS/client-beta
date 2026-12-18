# RustClient — Project Guide & Agent Notes

A Counter-Strike 1.6 client written from scratch in Rust (edition 2024, `unsafe_code = "forbid"`). Reads game files from the user's Steam Half-Life/cstrike install (`~/.steam/steam/steamapps/common/Half-Life/cstrike`, overridable with `--game-dir`); no game assets are stored in this repository.

## Workspace Layout

- `crates/bsp` — GoldSrc BSP v30 parser, faces, lightmaps, clipping hulls, PVS
- `crates/demo` — `.dem` demo parser (segments and all frame kinds)
- `crates/gui` — Retained VGUI-style UI panels, `.res`/localization imports, clipped wgpu glyph/image layer
- `crates/i18n` — Localization (`en.toml`, `ru.toml`, user overlays in `<config>/locales/`, pluralization/placeholder validation, `LC_ALL` → `LC_MESSAGES` → `LANG` fallback)
- `crates/protocol` — Protocol 48 netchan, `svc_*` messages, delta descriptions, packet entities, Steam/LAN auth, FastDL
- `crates/sprite` — GoldSrc `.spr` parser (all 5 orientations, 4 palette formats, frame groups)
- `crates/webview` — HTML/CSS/JS pages as RGBA frames: an installed Chromium based browser (Chrome, Edge, Chromium, Brave; `RUSTCLIENT_BROWSER` overrides) runs headless and is driven over the DevTools protocol. One shared process, started when connecting to and joining a server, with a spare tab ready, and closed after a minute without a page (`cl_html_browser`: `auto`, `always`, `off`; Options → Other → Startup); disk cache in `~/.cache/rustclient/web-cache`, cookies gone with the process; on Linux `setpriv --pdeathsig` ends it with a crashed game
- `crates/studio` — `.mdl` v10 studio model parser (bones, controllers, blends, skins, body groups, `T.mdl` / `01.mdl`)
- `crates/rustclient` — Main client binary: wgpu renderer, audio (`pacat`/`pw-cat`/`aplay`, on Windows WASAPI in `wasapi_audio.rs`), `pm_shared` movement & prediction, weapons, temp entities, particles, HUD, kill feed, overview maps, demo playback, live play, and menus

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
- **Sound groups (`sound.rs` `Group`)**: `volume` is the overall volume; `snd_weapons`, `snd_footsteps`, `snd_radio`, `snd_server` (`spk`, `play`, unlooped tracks over 8 s), `snd_other` (0–2) and `mp3volume`, `suitvolume` multiply it and apply to sounds already playing; voice is `volume * voice_scale`. `stopmusic` stops what the server plays.
- **Discord Rich Presence & Linux Integration (`crates/rustclient/src/discord_rpc.rs`, `single_instance.rs`)**: Background-thread Discord IPC (Linux IPC, `--rustclient-url` join invites, `rustclient.desktop` window class matching, 5 RPC assets: `rustclient`, `team_ct`, `team_t`, `spectator`, `demo`) and single-instance lock (`~/.cache/rustclient/instance.lock`); a later launch (`rustclient://`, `steam://connect`, `--connect`) sends its request to the running client over `instance.sock` beside it and exits.
- **Server browser columns (`crates/rustclient/src/menu/utility.rs`, `regions.rs`)**: headers drag to reorder (`ui_server_column_order`), and a Region column shows the country's flag from an embedded DB-IP Lite database (no lookups over the network; IPv4 only). The database does not update itself: before a larger release, rebuild `assets/geo` from a fresh CSV with `tools/geo/build_regions.py` and update the date in `assets/geo/README.md`. DB-IP must stay credited in the README and the release notes.
- **Connection analyzer (`crates/rustclient/src/net_analyzer.rs`, `menu/utility/options/network.rs`)**: Options → Network. For 14 s the client asks the server for `rate` 100000, `cl_updaterate` 102 and `cl_cmdrate` 101, measures ping (real round trip from netchan acknowledgements), jitter, loss, choke and delivered updates, restores the settings and suggests values (formulas on `evaluate`). The `rate` setting has no ceiling; the advice stops at the engine's 100000. `net_auto` never probes: from 5 s after joining it re-evaluates the ordinary traffic every 8 s (`Analyzer::adjust`: worse at once, better gradually; the interpolation delay is eased at 40 ms/s) and plays with that without touching the saved values. The client reports its interpolation to the server as `lerp_msec`.
- **FastDL (`crates/rustclient/src/fastdl.rs`)**: Concurrent HTTP/HTTPS downloader (up to 5 active requests, 3 retries).
- **MOTD (`crates/rustclient/src/menu/motd.rs`)**: retail-style window around a live `webview` page (HTML, address or plain text), with a text fallback when no browser is installed; closed on disconnect. Pages get the mouse, the keyboard (Ctrl+V pastes) and `window.rustclient`: `command(line)` (sent to the server only, never to the local console, and only just after a click, Enter or Space), `close()` and `info.{server,map,language}`. Links for a new window load in the same view, `<select>` is forced to `appearance: base-select` (the native popup is not painted headless), the page's CSS cursor becomes the game's, and a dead address shows a dark error page. A server can open such a page any time with `show_motd`; example: `tools/motd/bridge.html`, `say /motdtest` in `tools/amxx/rustclient_uitest.sma`. In live play an open page has `rustclient.game` (`LiveHud::page_state`: name, team, health, armor, money, weapon, ammo, score, round seconds, bomb, players), renewed when it changes with a `rustclient:game` event.
- **Crosshair (`hud.rs` `CROSSHAIR_STYLES`)**: `crosshair_style` picks the shape (cross, circle, square, corners, dot) and what moves it (firing, shot kick, firing and movement, nothing; `cl_dynamiccrosshair 0` stills all). Sniper rifles have none; a zoomed view turns by `fov/90 * zoom_sensitivity_ratio`. There is no "follow recoil": the CS 1.6 view already kicks with the bullets.
- **Extended Kill Feed (`crates/rustclient/src/kill_feed.rs`, `assets/kill_rarity.spr`)**: NextClient-style top-right kill notices supporting ReGameDLL `mp_deathmsg_flags` rarity icons (headshot, blind, noscope, penetrated, through smoke, flash assist, domination, revenge, in-air) and server-sent custom weapon sprites (`DeathMsgWpn`).
- **Console (`crates/rustclient/src/settings.rs`)**: commands go through a buffer with `alias`, `wait`, `toggle`, `incrementvar`, `setinfo`, `quit`; `exec` takes any command and also a `.toml` profile (default binds, then the file); `writeconfig name.cfg|name.toml` saves everything in effect as a profile, both listed in Options → Other → Configs; `userconfig.cfg` and `autoexec.cfg` in the config directory run at start. Binds send the `-` form of each `+` command on release. Commands the running game carries out (`slotN`, `impulse`, `messagemode`, `autobuy`, `+attack` in a script) pass through as `Effect::Forward` and are taken by `App::client_command` before the server. Server lag compensation needs both `cl_lw 1` and `cl_lc 1`; both are on by default.
- **Weapon menu (`weapon_menu.rs`)**: stock selection at the top left; a slot key opens a column, the wheel walks all, fire takes the choice (and shoots nothing), Escape closes; `hud_fastswitch` (0) takes a lone weapon at once. A `WeaponList` name may be a path (`i18/smoke/weapon_smoke`): it is the command sent and the HUD file `sprites/<name>.txt`.
- **Game menus are the server's**: `chooseteam`, `buyequip` and `showbriefing` go to the server, which answers with `VGUIMenu` or, from plugins, `ShowMenu`; only `buy` opens here (buy zone, sends `client_buy_open`). `_vgui_menus` is 1. A `ShowMenu` text is kept up to 1024 bytes (stock: 511), and besides stock's `\w \y \r \d \R` it takes `\g \b \c \o \p` and `\#RRGGBB`. The team and class pages (`menu/chooser.rs`) follow the Steam client: layout from `Teammenu.res`/`Classmenu_*.res`, the map text from `maps/<map>.txt`, class pictures from `cstrike_hd` when `cl_hdmodels` is 1, and the buttons shown are the slots in the server's `VGUIMenu` mask.
- **Voice**: ReVoice servers pick the codec from the `sv_version` cvar answer. With Steam running we answer as the stock client, send Steam Opus and leave SILK to `ISteamUser::DecompressVoice`; without it we answer "Bad CVAR request", count as a Speex client and send Speex. Opus is the system's libopus or the built-in `unsafe-libopus`; Speex needs a system libspeex, which Windows lacks.
- **Anti-aliasing and upscaled textures**: `gl_msaa` (MSAA 4x, on by default) and `gl_hd_textures` 0/2/4, both read as a map loads. `tools/textures/upscale.py <map.bsp>` makes the larger copies of a map's textures with Real-ESRGAN into `~/.cache/rustclient/textures/x{2,4}` (`hd_textures.rs`); they come from the player's game and are never committed or shipped. `upscale.py --assets <Half-Life>` does the same for models, sprites, decals and sky sides; those do not tile, so the exporter marks them `.c.tga` and their edges are carried on instead of wrapped. The HUD is not upscaled.
- **Snow**: stock rate, fall, wind and sway, only under open sky all the way down (visible brush entities are roofs too, `weather.rs`; stricter than stock, which drifts under eaves), lying 0.5 s where it lands; size and brightness are set by eye. Demos show the weather too.
- **Rain (`rain.rs`)**: `rain.spr` drops slanting with a turning wind, `wsplash3.spr` splashes, `ripple.spr` rings on world water and drifting `gas_puff_01.spr` spray, drawn as `sprites::Card`s; 500 drops a second per unit of `cl_weather` in a 800-unit square, only under open sky. Numbers follow cs16-client's behaviour, alphas are set by eye; `func_water` gets no ripples.
- **Spectator (`crates/rustclient/src/spectator.rs`)**: cameras and free flight behave as the stock client's (chase 112 units, death view, in-eye, director on by default and off after death or choosing free chase, `PM_SpectatorMove` prediction, map views drawn through a camera over the overview). Online the server owns modes and targets: `specmode`, `follownext 0|1`, `follow <name>`, `spec_set_ad`. The inset (`+use`) is the NextClient round radar outside the map views and the watched player's world inside them (`Renderer::render_views`); names on the map follow `spec_drawnames`. An HLTV proxy sends no observer data and no teams: the client keeps mode and target itself (`spectator::Hltv`), takes teams from player models, and must not send its resource list unasked or the proxy drops the `spawn` after it. Test server: `target/lan-server` (`hlds_linux -dll addons/metamod/metamod_i386.so` with Reunion, `hltv +connect …`); without Steam the client joins it only on a local address.
- **Overview Maps (`crates/rustclient/src/overview.rs`)**: `overviews/<map>.txt` + BMP layer loading and the mapping between world and image for spectator/radar overviews (8192×6144 units over `ZOOM`; unrotated, image up is world +X).
- **Engine Parity & Pending Work**:
  - Fixed M4A1 silenced/unsilenced animations & sounds (verified on LAN Protocol 48), frame-bound model sounds/muzzle flashes, ambient WAV looping & volume/pitch sync, surface/water/ladder/crouch footsteps, jump gravity, and FPS-independent auto-fire rate.
  - Movement prediction is active (0.008–0.014 unit max error on local Dust2).
  - **Weapon prediction (`gunplay.rs`)**: with `cl_lw 1` the server sends no weapon animations and none of the player's own shots, so the client runs the weapon rules (timers, clips, reloads, bursts, zoom state, recoil, spread from the shared seed, hands) over the unacknowledged usercmds, starting from `weapon_data_t`. `--connect … --check` prints how many acknowledged commands differed (AK-47, M3, AWP: none; M4A1: a shot one command early now and then, within the wire rounding). Not checked live: shield, grenades, C4, knife, the other guns one by one.
- **CI & Releases (`.github/workflows/build.yml`, `.github/release-notes.md`)**: GitHub Actions builds standalone Linux (`rustclient`) and Windows (`rustclient.exe`) release binaries; a pushed `v*` tag on `Rust-CS/client-beta` publishes the release (latest: `v0.1.0-beta.2`). That repository keeps its own squashed history: one commit per release on top of its `main`.

## Verification Commands

- Headless menu / dialog checks:
  `cargo run --release -- --check --menu --shot target/menu.ppm`
- Headless MOTD check:
  `cargo run --release -- --check --menu --motd motd.html --shot target/motd.ppm`
- Headless map / demo checks:
  `cargo run --release -- --check --shot frame.ppm <path/to/map.bsp|demo.dem>`
- Frame timings (plays the demo in real time with its menus, chat and messages on the HUD; run it on an idle machine):
  `cargo run --release -- --check --novsync --bench 20 --size 1920x1080 --at 300 <path/to/demo.dem>`
- Headless LAN live check:
  `cargo run --release -- --connect 127.0.0.1:27015 --check --shot target/lan.ppm`
