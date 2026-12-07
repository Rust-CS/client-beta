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
- [ ] Chrome skins, model render modes and effects
- [x] Alternate texture frames (`+a`..`+j`) on entities whose `frame` is set, random tiling of `-0`..`-9` textures by face position
- [ ] Dynamic lights, entity motion (needs a server or demo)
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
- [x] Sound: the game's WAV files mixed and placed in space, sent to the system through `pacat`, `pw-cat` or `aplay`; gunshots, the view model's reload sounds, footsteps by the floor's material, and a demo's sounds
- [x] LAN protocol 48 client (`sv_lan 1`): challenge, reliable UDP channel, fragmented sign-on, resource checks and netchan file downloads
- [x] Live game view and controls with server-authoritative movement with local prediction, a weapon view model, health, HUD messages, chat, scores and command-based buying
- [x] Bullet marks and server decals from the installed decal WAD, blood stream particles and blood spray sprites
- [x] Startup menu and Esc overlay, classic olive utility windows, console and persistent options, and a LAN and favourites server browser
- [x] Retained GUI panels, VGUI resource and localization imports, and a clipped wgpu image and glyph layer
- [ ] VGUI bitmap font rendering
- [ ] Other temp entities (models, rings and disks), rotated brush decals and custom sprays

## Run

    cargo run --release -- --menu
    cargo run --release -- --check --menu --shot target/menu.ppm
    cargo run --release -- --check --menu --hover 1 --shot target/menu-hover.ppm
    cargo run --release -- --check --menu --window console --shot target/console.ppm
    cargo run --release -- --check --menu --window options --shot target/options.ppm
    cargo run --release -- --check --menu --window servers --shot target/servers.ppm

With no map, demo, or server argument, RustClient opens the main menu. It reads the installed game menu, scheme, English strings and artwork from Counter-Strike and Half-Life. The interface uses a RustClient layout and palette. The GUI rasterizes fonts with `ab_glyph` and uses Fontconfig on Linux to resolve installed families and substitutes.

Use the mouse, Tab or the up/down arrows to navigate, and Enter to activate a focused item. Esc closes a dialog or toggles the in-game menu and releases the mouse. New Game opens the direct-connect form. `--hover N` highlights the zero-based visible main-menu item in a preview. `--game-dir DIR` overrides the default installation path for the menu and LAN client.

The utility windows use the olive VGUI2-style theme from the `gui` crate. The theme loads installed `ClientScheme.res` and `SourceScheme.res` resources where available and supplies defaults for missing widget colours, borders, fonts, and metrics. Drag the title bar to move a window or the lower-right corner to resize it. Tab and Shift+Tab cycle controls.

- **Console** opens with the backquote/tilde key. Enter runs a command. Up and Down browse history, Tab completes a command or variable, and the wheel or Page Up and Page Down move through scrollback. Shift+Tab leaves the console input. Text fields support caret movement, selection, and a clipboard shared between RustClient fields. Server console output and incoming stufftext appear in the scrollback. Unknown commands are sent to the connected game server.
- **Options** has Mouse, Keyboard, Audio, Video, and Multiplayer tabs. Sliders, switches, and rebinding apply immediately. Select a row in Keyboard and press the new key or mouse button, or choose Unbind. In Multiplayer, press Enter or OK to save the player name.
- **Find Servers** opens Favourites and LAN. Add Server accepts a numeric IPv4 or IPv6 address, optionally with a port. With no port it uses 27015. Refresh queries favourites directly or discovers LAN servers with IPv4 A2S_INFO broadcasts on ports 27015–27020 and 27999. Select a row and click Connect. Click a column heading to sort, or click it again to reverse the order. The browser makes no master-server requests.

Settings, binds and favourites live in `$XDG_CONFIG_HOME/rustclient/config.cfg` (default `~/.config/rustclient/config.cfg`). The console accepts a cvar name to display its value or a name followed by a value to change it. Available cvars are `sensitivity`, `volume`, `fov`, `name`, `rate`, `vsync`, `crosshair_size` (scale), and `crosshair_color` (three RGB bytes). `--novsync` overrides the saved setting for that run.

Example console commands:

```text
help
sensitivity 2.5
crosshair_color "255 220 50"
bind w "+forward"
bind Mouse2 "+attack"
unbind w
exec practice.cfg
writeconfig
connect 127.0.0.1:27015
disconnect
```

Use `exec` to read cvar and bind lines from another file relative to the RustClient config directory. The main config is written automatically when settings change.

### Map and demo playback

To launch directly into a map or demo:

    cargo run --release -- [--novsync] [--dump-models] [--check [--shot frame.ppm]] [--view "x y z pitch yaw"] [--at <seconds>] ~/.steam/steam/steamapps/common/Half-Life/cstrike/maps/de_dust2.bsp

Click the gameplay view to capture the mouse. Esc opens the menu and releases it. With the default binds, W/A/S/D move, Space jumps, Ctrl ducks, Shift walks. The left button fires once the mouse is captured, R reloads, 1, 2 and 3 take the AK-47, the USP and the knife. V toggles noclip, where W/A/S/D fly, Space goes up, Ctrl goes down and Shift flies three times faster.

`--check` renders 120 frames into a texture without opening a window and quits; a wgpu validation error aborts it. `--shot` saves its last frame as a PPM image, and `--view` puts the camera somewhere other than the spawn point. `--dump-models` prints the placed studio models and quits. Given a `.dem` file instead of a map, it plays the demo on its map, found in the game directory the demo lies in; `--at` starts the map or the demo that many seconds in.

### LAN play

    cargo run --release -- --connect 127.0.0.1:27999
    cargo run --release -- --connect 127.0.0.1:27999 --check --shot target/lan.ppm

The server must run with `sv_lan 1`. RustClient looks for the server's BSP and resources in `~/.steam/steam/steamapps/common/Half-Life/cstrike`. Use `--game-dir /path/to/cstrike` for another installation. The client dismisses the briefing and joins CT automatically for interactive play.

- W/A/S/D move, Space jumps, Ctrl ducks, Shift walks, E uses, left click fires and R reloads. Keys 1–5 select weapon slots.
- T opens public chat. Enter sends the message, Backspace edits it and Esc cancels. Hold Tab for teams, kills and deaths.
- F2 requests an M4A1, F3 an AK-47, F4 primary ammo and F5 secondary ammo. These keys send server console commands. The server decides what you can buy based on your team, balance, buy time and buy zone.

The headless LAN check joins Terrorist so it can request an AK-47 through the F3 handler as soon as the server reports a playable spawn. The purchase requires an active buy window, a buy zone and at least $2,500. The check logs server purchase feedback and confirms ownership from clientdata. It saves the spawn view with `--shot`, then scripts forward movement, strafe, jump, duck and fire. The report includes the maximum predicted-origin error and the number of acknowledged usercmds compared.

Interactive movement and prediction sample feet, waist and eye contents for swimming and underwater tint. Look up or down to steer in water and on ladders. The camera and weapon model bob with movement, and jumping, landing and hard falls use local player sounds. Prediction starts from the latest server player state and replays outstanding commands. Moving brush support estimates translation from consecutive snapshots. Rotating brush collisions and contacts with other players still need prediction support.

Missing maps and supported assets advertised during sign-on are requested one at a time with `dlfile`. The client reassembles the reliable file stream, reads uncompressed and bzip2 payloads, and saves completed files under the sibling `<game>_downloads` directory. ReHLDS advances file fragments through netchan acknowledgments. Automatic map changes, HTTP FastDL, buy menus and spectator controls are pending. HUD text uses an ASCII bitmap font with English game strings when available. Decals are surface-aligned quads and can extend past face edges.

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
