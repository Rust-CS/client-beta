# RustClient

A Counter-Strike 1.6 client written from scratch in Rust. It reads the game files from your own Steam copy of Half-Life; no game assets are part of this repository.

## Status

- [x] BSP v30: header, vertices, faces, edges, surface edges
- [x] Face outlines with index checks, triangle fans
- [x] Entity lump, spawn point
- [x] wgpu window: flat-shaded world, free camera

## Run

    cargo run --release -- ~/.steam/steam/steamapps/common/Half-Life/cstrike/maps/de_dust2.bsp

Click the window to capture the mouse, Esc releases it. W/A/S/D fly, Space goes up, Ctrl goes down, Shift flies three times faster.

## Sources

All code here is written independently. Open projects such as Xash3D FWGS, ReHLDS and ReGameDLL are used only to learn file formats, the network protocol and engine behavior; no code is copied or translated from them. The original GoldSrc engine is the reference for behavior.

## Acknowledgements

This client would be far harder to build without the people who opened up GoldSrc. Thanks to the authors of:

- [Xash3D FWGS](https://github.com/FWGS/xash3d-fwgs), an open GoldSrc-compatible engine, for showing how the engine side works: traces, hulls, the network channel and delta encoding.
- [ReHLDS](https://github.com/rehlds/ReHLDS), a reverse-engineered Half-Life dedicated server, for the details of protocol 48.
- [ReGameDLL_CS](https://github.com/rehlds/ReGameDLL_CS), the reverse-engineered Counter-Strike game library, for player movement and game rules.

## License

MIT, see [LICENSE](LICENSE).
