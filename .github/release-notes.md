Second beta for Linux and Windows.

### Play

- Predicted weapons: shots, reloads, recoil and zoom answer at once, with the
  server's lag compensation.
- Closer movement: swimming, water entities, duck taps, solid entities.
- The stock weapon selection menu, damage arcs, plant/defuse bar, train dial
  and Geiger counter.
- Team and class pages laid out as in the original, and server menus with more
  colours.
- Spectator cameras, map views with player names, and watching through HLTV.

### Picture and sound

- Rain and snow, smoke grenades, glow shells, other players' lights and sprays,
  player attachments such as hats, and many more temporary effects.
- MSAA 4x, and optional upscaled textures you make from your own game files.
- A volume for each group of sounds, MP3 played by servers, and voice codec
  fixes.
- Faster rendering of the HUD, models, sprites and decals.

### Menus and network

- MOTD windows show live HTML pages when a Chromium based browser is installed.
- Server browser: country flags, columns you can reorder, server passwords.
- Options → Network measures the connection and suggests settings.
- Console aliases, scripts and saved configuration profiles.
- Servers using GoldRust protocol 248, and host names in `connect`.
- Windows: menu fonts load from the system folder, and Steam's
  `steam_api64.dll` is built in, so there is nothing to copy.
- Windows: sound, microphone and voice chat, with the devices chosen in
  Options → Audio.

### Downloads

- **Windows:** `rustclient.exe`
- **Linux:** `rustclient` (64-bit executable)

These are standalone client binaries, not installers. Counter-Strike 1.6 must
be installed separately through Steam; game files are not included. The game is found in
any Steam library; pass `--game-dir` with the path to its `cstrike` directory
if it is somewhere else.

Country flags in the server browser use
[IP Geolocation by DB-IP](https://db-ip.com) (CC BY 4.0) and
[flag-icons](https://github.com/lipis/flag-icons) (MIT).

This is an early beta. Some server and platform combinations may not work yet.
