`steam_api64.dll`: Valve's redistributable 64-bit Steamworks library, SDK 1.57
(file version 08.02.21.95, signed by Valve Corp.), embedded in the Windows
client. Copyright Valve Corporation; the MIT License of this repository does
not cover it.

Taken from `redistributable_bin/win64` as carried by
[steamworks-rs](https://github.com/Noxime/steamworks-rs) at `bc9f9c2`, SHA-256
`a44e5537939ae4eebc69000589aa9b2437a667813a1657cc779198bae9b815a9`.

Do not update it without changing `steam.rs`: SDK 1.58 and later no longer
export `SteamAPI_Init`, which the client calls.
