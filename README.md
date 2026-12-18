<div align="center">
  <img src="crates/rustclient/assets/rustclient-logo.png" alt="RustClient logo" width="160">
  <h1>RustClient</h1>
  <p>A Counter-Strike 1.6 client written in Rust.</p>
  <p>
    <a href="https://github.com/Rust-CS/client-beta/actions/workflows/build.yml"><img src="https://github.com/Rust-CS/client-beta/actions/workflows/build.yml/badge.svg?branch=main" alt="Build Linux and Windows"></a>
    <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue.svg" alt="MIT License"></a>
    <a href="https://crowdin.com/project/rust-cs"><img src="https://badges.crowdin.net/rust-cs/localized.svg" alt="Crowdin"></a>
  </p>
</div>

RustClient loads game data from your own Steam installation of Half-Life and
connects to Counter-Strike 1.6 servers that use the GoldSrc protocol. The game
files are not included here.

The project is still in active development. Live play, demos, the server
browser, the classic HUD, and the main menus are implemented; compatibility and
presentation are still being refined.

## What works

- Join LAN and internet servers using Protocol 48, including Steam auth and
  server file downloads.
- Browse servers, favourites, and recent connections.
- Play `.dem` recordings or load a map directly.
- Use the CS 1.6 HUD, weapons, player models, sounds, sprays, and menus from
  your installed game files.
- Share your current server through Discord Rich Presence on Linux.

## Requirements

- Counter-Strike 1.6 installed through Steam. RustClient looks for its files
  under `~/.steam/steam/steamapps/common/Half-Life/cstrike` by default.
- A stable Rust toolchain to build from source.

Pass `--game-dir PATH` if your game is installed somewhere else.

## Run

Open the menu:

```sh
cargo run --release -- --menu
```

Connect to a server:

```sh
cargo run --release -- --connect 127.0.0.1:27015
```

Load a map or demo:

```sh
cargo run --release -- ~/.steam/steam/steamapps/common/Half-Life/cstrike/maps/de_dust2.bsp
cargo run --release -- /path/to/demo.dem
```

W/A/S/D move, the mouse aims and fires, Space jumps, Ctrl ducks, and Esc opens
the in-game menu. B opens the buy menu, M opens team selection, and Tab shows
the scoreboard.

## Build

Prebuilt Linux and Windows binaries are published on the
[Releases page](https://github.com/Rust-CS/client-beta/releases). They are
standalone executables, not installers; Counter-Strike 1.6 game files must be
installed through Steam separately.

To build from source:

```sh
cargo build --release -p rustclient
```

The [Actions workflow](https://github.com/Rust-CS/client-beta/actions) checks
Linux and Windows builds on every push and pull request.

## Discord invites on Linux

With the desktop Discord app running, enable Rich Presence in RustClient. To
let links open the client when it is closed, register its URL handlers once:

```sh
rustclient --register-url-handlers
```

The handlers support `rustclient://open`,
`rustclient://connect/IP:PORT`, and `steam://connect/IP:PORT`. Re-run the
registration command if you move the executable.

## Project notes

RustClient is an independent implementation. The repository contains no Valve
game data; the client reads those files from the player's installation.
References such as Xash3D, ReHLDS, and ReGameDLL_CS are used to understand
GoldSrc formats and behavior, not as source code to copy.

## License

MIT. See [LICENSE](LICENSE). The Windows client embeds Valve's
`steam_api64.dll`, which is Valve's property and not under this license.

The server browser shows countries with
[IP Geolocation by DB-IP](https://db-ip.com) (CC BY 4.0) and flags from
[flag-icons](https://github.com/lipis/flag-icons) (MIT); see
[their notes](crates/rustclient/assets/geo/README.md).

Voice uses the system's libopus, or
[unsafe-libopus](https://github.com/DCNick3/unsafe-libopus) (BSD-3-Clause),
Opus in Rust, where there is none.
