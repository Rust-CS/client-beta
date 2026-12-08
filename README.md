# RustClient

A Counter-Strike 1.6 client written from scratch in Rust. It reads the game files from your own Steam copy of Half-Life; no game assets are part of this repository.

## Status

- [x] BSP v30: header, vertices, faces, edges, surface edges
- [x] Face outlines with index checks, triangle fans
- [x] Entity lump, spawn point
- [x] wgpu window, free camera, back-face culling
- [x] Textures from the BSP and WAD3 files, masked `{` textures, world model only
- [x] Lightmaps (style 0) in one atlas, extents computed bit for bit as the map compiler did
- [x] Sky box from `gfx/env` TGA files (plain and RLE), drawn on the sky faces
- [x] Light styles: all four slots per face, animated presets 0-12, switchable lights 32-62 in their spawn state
- [x] Animated textures (`+0`..`+9`, 10 frames a second) and warped liquids (`!name`, `water*`, `laser*`)
- [x] Brush entities in their spawn state: render modes and effects, sorted translucency, waving `func_water`, conveyors, doors and plats placed as the game places them
- [x] GoldSrc gamma: `texgamma` on Half-Life textures, lightmaps built with the engine's integer steps and `lightgamma` table on the GPU
- [x] Studio models (`.mdl` v10 with `T.mdl` textures and `01.mdl` sequence groups): bones, controllers, blends, skins and body groups, skinned on the GPU
- [x] Model lighting as the engine does it: floor light with its gradient, sky light from `light_environment`, Lambert shading through `lightgamma`
- [x] Map models: hostages, `armoury_entity` weapons, `cycler` and `cycler_sprite` models; `--dump-models` prints them with pose and light
- [x] Sprites: `env_sprite`, `env_glow` and `cycler_sprite` with all five orientations, the four palette formats, frame groups, render modes and glow fading through walls
- [x] Chrome skins, model render modes and effects
- [x] Alternate texture frames (`+a`..`+j`) on entities whose `frame` is set, random tiling of `-0`..`-9` textures by face position
- [x] Dynamic / entity lights on studio models (TE_DLIGHT / TE_ELIGHT, explosions, muzzle flashes) and additive world dlights in the brush shader
- [x] Entity motion from demos and the live server
- [x] Player movement as `pm_shared` does it: the clipping hulls of the world and solid brush entities, gravity, friction, ground and air acceleration, sliding, steps, jumping and ducking
- [x] Guns in the hands: the view model mirrored into the right hand and kept in front of walls, its draw, shoot and reload animations, Counter-Strike's fire rates, spread and recoil, shots played as weapon events; a crosshair and the rounds left
- [x] Demo files (`.dem`): segments and every frame kind
- [x] Protocol 48 server messages: all `svc_*` commands, delta descriptions, baselines, packet entities with deltas, client data, events, resources, temp entities and user messages
- [x] Demo playback (`--demo` by file extension): the recorded view, brush entities, models and sprites placed from packet entities, the watched player hidden in first-person spectating
- [x] Players as Counter-Strike's client draws them: the model from the player's info, legs from the gait sequence turned toward the movement, the upper body aimed through the nine-blend grid, the weapon model on the hand bones
- [x] Entity interpolation: position history, drawn `ex_interp` (0.1 s) in the past, teleports not smoothed
- [x] Light styles the server sets, sequence transitions (0.2 s fade from the old sequence)
- [x] Sprite temp entities: explosions, smoke, sprites, glows and blood sprays, made and aged as the engine and client library do it
- [x] Temp entity beams: between points, entities and model attachments, with fractal noise and scrolling textures; trails behind entities, growing cylinders, `TE_KILLBEAM`
- [x] Weapon events as Counter-Strike's client plays them: the arguments completed from the firing entity, shells that fall, spin and bounce off the world, bullets traced through the world and thin walls, wall puffs in the color of the material from `sound/materials.txt`
- [x] Client studio events: muzzle flashes on the attachments of view and player models, sparks
- [x] Particles: the specks and spark streaks of bullet impacts, falling with gravity
- [x] Sound: the game's WAV files mixed and placed in space, sent to the system through `pacat`, `pw-cat` or `aplay`; gunshots (including silenced USP/M4A1), knife slash and deploy, dryfire, the view model's reload sounds, footsteps by material plus ladder/swim/wade, and a demo's sounds
- [x] Protocol 48 live client: Steam `InitiateGameConnection` tickets for public servers (plus LAN placeholder when Steam is unavailable), reliable UDP channel, fragmented sign-on, FastDL (`sv_downloadurl`) HTTP/.bz2 downloads, resource checks and netchan file downloads
- [x] Live game view and controls with server-authoritative movement with local prediction, a weapon view model, classic CS HUD (health/armor/helmet/money blink+delta/timer/ammo/weapon, team scores, status icons, flash fade, radar with bomb/hostage, scope, plant/bot bar, NVG, StatusText ID, ScreenShake, flashlight), interactive ShowMenu team/class/radio with SendAudio/ReloadSound/pickups, ClCorpse bodies, spectator HUD, MOTD, chat/team chat, scores and VGUI buy/team menus
- [x] Bullet marks and server decals from the installed decal WAD, blood stream particles and blood spray sprites
- [x] Startup menu and Esc overlay, classic olive utility windows, console and persistent options, and Internet / LAN / favourites server browser
- [x] Retained GUI panels, VGUI resource and localization imports, and a clipped wgpu image and glyph layer
- [x] In-game buy, team, class, MOTD and spectator chrome from installed `resource/UI/*.res` (B / M / `motd` / `spec_menu`); buy hover shows name/price; Player List reads the live scoreboard
- [x] VGUI scheme fonts (TrueType from ClientScheme; bitmap font files are rare in stock CS installs)
- [x] Other temp entities (models, rings and disks)
- [x] Rotated brush decals and custom sprays (`TE_PLAYERDECAL`, local `logos/*.bmp`, netchan `tempdecal.wad` upload, peer customizations)
- [x] Decals clipped to BSP faces (`R_DecalShoot` / Sutherland–Hodgman as in Xash3D)
- [x] Flashlight as a traced `EF_DIMLIGHT` dlight (`CL_UpdateFlashlight`)
- [x] Classic HUD sprites from installed `sprites/hud.txt` (digits, cross, dollar, suit, timer, death notices, radar, scope, status)
- [x] Full CS weapon arsenal offline + secondary attack (scope/silencer/burst)
- [x] Prediction for rotating brushes and other players (`PM_PlayerTraceExt` / `CL_SetSolidPlayers`)
- [x] Room DSP (`svc_roomtype`) and voice receive/mute UX (`svc_voicedata`)
- [x] Leaf PVS culling for brush entities, depth fog, smoke occlusion, lightmap-style dlights
- [x] Create Server spawns external ReHLDS/HLDS when present next to the install
- [x] Demo recording (`record` / `stop`) and `net_graph` latency/bandwidth HUD

## Run

    cargo run --release -- --menu
    cargo run --release -- --check --menu --shot target/menu.ppm
    cargo run --release -- --check --menu --size 1920x1080 --ui-scale 1.5 --hover 1 --shot target/menu-hover.ppm
    cargo run --release -- --check --menu --window console --shot target/console.ppm
    cargo run --release -- --check --menu --window options --shot target/options.ppm
    for tab in multiplayer keyboard mouse audio video voice misc; do
        cargo run --release -- --check --menu --options-tab "$tab" --shot "target/options-$tab.ppm"
    done
    cargo run --release -- --check --menu --window servers --shot target/servers.ppm
    cargo run --release -- --check --menu --window create --shot target/create.ppm
    cargo run --release -- --check --menu --window loading --shot target/loading.ppm
    cargo run --release -- --check --menu --window quit --shot target/quit.ppm
    cargo run --release -- --check --menu --window about --shot target/about.ppm
    cargo run --release -- --check --menu --window players --shot target/players.ppm

With no map, demo, or server argument, RustClient opens a menu driven by the installed `resource/GameMenu.res` (New Game, Find Servers, Options, Quit). New Game opens Create Server, and Find Servers opens the server browser. During a session, the menu dims the game view and adds Resume Game, Disconnect, and Player List above the regular items, with a blank separator as in CS 1.6.

The installed game's background tiles follow the placements in `resource/BackgroundLayout.txt`. The assembled image fills the window with a centered crop that preserves its aspect ratio. The bottom-left menu uses regular sans-serif labels about 16 logical pixels tall, a 28-pixel left inset, and 30-pixel row spacing. The last row is centered 83 logical pixels from the bottom. The menu and dialogs follow the window's DPI scale and shrink to fit when space is tight.

Use the mouse, Tab, or the up/down arrows to navigate. Enter activates the focused item. Menu shortcuts follow the GameUI labels (N, F, O, Q, plus R, D, and P during a session). The backquote/tilde key opens the console by default. Esc closes a dialog or toggles the in-game menu and releases the mouse.

Headless menu previews default to 1280×720 at UI scale 1. Pass `--size WIDTHxHEIGHT` for the output dimensions in pixels, `--ui-scale SCALE` to simulate a DPI scale from 0.25 to 8, or `--hover N` to highlight the zero-based visible menu item. `--game-dir DIR` overrides the default installation path. Use `--options-tab` to preview a specific Options page. `--window options` opens Multiplayer.

The utility dialogs use VGUI-style frames and take geometry from installed `.res` files where it matches an available control. Drag the title bar to move a window. Console and Servers can also be resized from the lower-right corner. Tab and Shift+Tab move between controls.

- **Console** opens with the backquote/tilde key. Enter runs a command. Up and Down browse history, Tab completes a command or variable, and the wheel or Page Up and Page Down move through scrollback. Shift+Tab leaves the console input. Text fields support caret movement, selection, and a clipboard shared between RustClient fields. Server console output and incoming stufftext appear in the scrollback. Unknown commands are sent to the connected game server.
- **Options** opens on Multiplayer, followed by Keyboard, Mouse, Audio, Video, and Voice. Apply saves edits and keeps the dialog open. OK saves and closes it. Cancel or Esc discards edits made since the last Apply. Keyboard reads action names from the installed game's `gfx/shell/kb_act.lst` and localization resources. An action can have any number of keys. Add key records one, Change replaces the selected one, and Remove, right-click or Delete takes it off. The search box filters by action or key. Use Defaults restores the stock CS 1.6 keys. Arrow-marked buttons advance to the next choice.
- **Applied settings** include player name, Admin/VIP `_pw` userinfo, network rate, crosshair, FOV, mouse look, mouse filtering, sensitivity, reverse mouse, raw input, sound effects / HEV (`suitvolume`) / MP3 (`mp3volume`) volumes, `hisound` quality filter, voice enable/scale/volume, HUD radar, `net_graph`, `cl_minmodels`, `cl_autowepswitch`, `cl_righthand`, window mode, resolution, `vid_aspect`, VSync, UI color scheme tint, auto-open server browser (`ui_disable_auto_browser`), and the initial server browser tab. Player List mute toggles local voice mute; hold K (`+voicerecord`) for a transmit stub. Gamma, brightness, and texture filtering apply on the next map load. Spray image/color tint local and networked sprays. With raw input off, RustClient uses pointer motion where the window system supports recentering and falls back to device motion otherwise.
- **Saved preferences with limited or no effect** include joystick, joystick look, auto-aim, alternate renderer choice (`wgpu` only), and shader toggle. Microphone Speex encode still needs a native codec on Linux; Options → Test Microphone plays a local tone.
- **Find Servers** opens Internet, Favourites, History and LAN. Internet queries community GoldSrc masters for `\gamedir\cstrike` (Valve's old hl1master DNS is gone), then A2S_INFO each address. History keeps recent connects for the session. Add Server accepts a numeric IPv4 or IPv6 address, optionally with a port. With no port it uses 27015. Refresh re-queries the active tab; LAN uses IPv4 A2S_INFO broadcasts on ports 27015–27020 and 27999. Select a row and click Connect. Click a column heading to sort, or click it again to reverse the order.
- **Create Server** opens from New Game, picks an installed map, and starts an external ReHLDS/HLDS binary found next to the install (`hlds_run`, `hlds_linux`, `rehlds`, `hlds.exe`), then connects to `127.0.0.1:27015`.
- **Loading** displays connection, resource download, and sign-on progress. Cancel or Esc stops the pending connection. The `--window loading` screenshot uses sample progress.
- **Quit** asks for confirmation before exiting.

Settings, binds and favourites live in `$XDG_CONFIG_HOME/rustclient/config.toml` (default `~/.config/rustclient/config.toml`), which lists only what differs from the defaults. An older `config.cfg` next to it is imported once and left in place. In `[binds]` each command has a list of keys, such as `"drop" = ["lctrl+r"]`; an empty list unbinds it. In a combination the last key triggers it while the others are held, and it replaces that key's own bind for that press. `ctrl`, `shift` and `alt` mean either side; `lctrl`, `rctrl` and so on name one. The console accepts a cvar name to display its value or a name followed by a value to change it. Type `help` for the full list. `crosshair_size` takes a scale and `crosshair_color` takes three RGB bytes. `--novsync` overrides the saved setting for that run.

Example console commands:

```text
help
sensitivity 2.5
crosshair_color "255 220 50"
net_graph 1
bind w "+forward"
bind Mouse2 "+attack"
unbind w
exec practice.cfg
writeconfig
connect 127.0.0.1:27015
record practice
stop
reconnect
disconnect
```

Use `exec` to read cvar and bind lines from another file relative to the RustClient config directory. The main config is written automatically when settings change and when you save Options.

### Map and demo playback

To launch directly into a map or demo:

    cargo run --release -- [--novsync] [--dump-models] [--check [--shot frame.ppm]] [--view "x y z pitch yaw"] [--at <seconds>] ~/.steam/steam/steamapps/common/Half-Life/cstrike/maps/de_dust2.bsp

Click the gameplay view to capture the mouse. Esc opens the menu and releases it. With the default binds, W/A/S/D move, Space jumps, Ctrl ducks, Shift walks. The left button fires once the mouse is captured, R reloads, 1, 2 and 3 take the AK-47, the USP and the knife. The `noclip` command (bind it to a key) toggles noclip, where W/A/S/D fly, Space goes up, Ctrl goes down and Shift flies three times faster.

`--check` renders 120 frames into a texture without opening a window and quits; a wgpu validation error aborts it. `--shot` saves its last frame as a PPM image, and `--view` puts the camera somewhere other than the spawn point. `--dump-models` prints the placed studio models and quits. Given a `.dem` file instead of a map, it plays the demo on its map, found in the game directory the demo lies in; `--at` starts the map or the demo that many seconds in.

### Live play

    cargo run --release -- --connect 127.0.0.1:27015
    cargo run --release -- --connect 127.0.0.1:27015 --check --shot target/lan.ppm

Keep the Steam client running and logged in. RustClient loads a 64-bit `libsteam_api.so` (Half-Life’s own copy is 32-bit) from Counter-Strike Source under the same Steam library, or from `RUSTCLIENT_STEAM_API`. Public servers that reject “no-steam p48” clients need a real Steam ticket; pure `sv_lan 1` servers still accept the LAN placeholder when Steam is unavailable. Game files come from `~/.steam/steam/steamapps/common/Half-Life/cstrike` (override with `--game-dir`). The client dismisses the briefing and joins CT automatically for interactive play.

- W/A/S/D move, Space jumps, Ctrl ducks, Shift walks, E uses, left click fires and R reloads. Keys 1–5 select weapon slots; Q is lastinv. Mouse2 is secondary attack (scope/silencer/burst).
- Z/X/C open radio menus, N toggles night vision, F flashlight, G drop, Y team chat, T public chat. Enter sends chat, Esc cancels. Hold Tab for the scoreboard.
- B opens buy, M chooses team. F2–F5 still send quick-buy console commands; the server decides what you can buy.

The headless LAN check joins Terrorist so it can request an AK-47 through the F3 handler as soon as the server reports a playable spawn. The purchase requires an active buy window, a buy zone and at least $2,500. The check logs server purchase feedback and confirms ownership from clientdata. It saves the spawn view with `--shot`, then scripts forward movement, strafe, jump, duck and fire. The report includes the maximum predicted-origin error and the number of acknowledged usercmds compared.

Interactive movement and prediction sample feet, waist and eye contents for swimming and underwater tint. Look up or down to steer in water and on ladders. The camera and weapon model bob with movement, and jumping, landing and hard falls use local player sounds. Viewmodel sequences blend over 0.2 s the way world players do. Prediction starts from the latest server player state and replays outstanding commands. Moving and rotating brush collisions use oriented hull traces; other players are solid AABB physents during prediction.

Missing maps and supported assets advertised during sign-on are fetched from FastDL (`svc_resourcelocation` / `sv_downloadurl`, plain or `.bz2`) when the server provides a URL, otherwise one at a time with `dlfile`. Completed files are saved under the sibling `<game>_downloads` directory. Mid-session map changes reconnect automatically to load the new BSP. Spectator modes follow server `iuser1` (jump / fire / altfire while dead). Buy (B), team (M), class, MOTD (`motd`) and spectator chrome (`spec_menu`) load from `resource/UI`. HUD text uses an ASCII bitmap font with English game strings when available. Decals are surface-aligned quads (including on rotated brush entities) and can extend past face edges.

## 1:1 certification matrix (feature freeze)

Side-by-side feel parity vs stock CS 1.6 — not bit-identical frames. Features above this line are frozen except for regressions.

**Demos (fixed `T`, same `.dem`):** spawn, muzzle, smoke, outdoor night, dark indoor, water, rotating door, spray.

**Maps:** `de_dust2`, `de_inferno`, `de_nuke`, `de_train`, `de_aztec`, `cs_office`, `cs_assault`, `as_oilrig`, `fy_iceworld`, rotating-door map, water-heavy, very dark.

**Servers:** LAN ReHLDS `sv_lan 1`; Steam auth + FastDL; community with custom sprays/consistency; mid-map `changelevel`; voice-enabled.

**Pass checklist:** HUD chrome; full arsenal; prediction feel on doors/crowd; spray round-trip; room DSP + voice UX; fog/smoke/PVS atmosphere; Options + Create Server; no soft-lock on the matrix.

## Sources

All code here is written independently. Open projects such as Xash3D FWGS, ReHLDS, ReGameDLL and cs16-client are used only to learn file formats, the network protocol and engine behavior. The same rule applies to local NextClient and VGUI references. RustClient does not copy or translate reference code. The original GoldSrc engine is the reference for behavior.

The server browser uses the A2S_INFO formats and challenge exchange documented in [Valve’s server query reference](https://developer.valvesoftware.com/wiki/Server_queries#A2S_INFO).

## Acknowledgements

This client would be far harder to build without the people who opened up GoldSrc. Thanks to the authors of:

- [Xash3D FWGS](https://github.com/FWGS/xash3d-fwgs), an open GoldSrc-compatible engine, for showing how the engine side works: traces, hulls, the network channel and delta encoding.
- [ReHLDS](https://github.com/rehlds/ReHLDS), a reverse-engineered Half-Life dedicated server, for the details of protocol 48.
- [ReGameDLL_CS](https://github.com/rehlds/ReGameDLL_CS), the reverse-engineered Counter-Strike game library, for player movement and game rules.
- [cs16-client](https://github.com/FWGS/cs16-client), a reconstruction of the Counter-Strike client library, for how players are animated.

## License

MIT, see [LICENSE](LICENSE).
