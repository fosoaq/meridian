# Meridian

A minimap and a world map for [Horizon](https://playhorizon.dev), the Rust rewrite of Minecraft: Java Edition.
It is written from scratch and uses only the public mod API.

**Prototype.** This version exists to judge how the map looks, how it moves and what it costs.

- **Minimap**, top right. It turns with you (or keeps north up), square or round, four sizes, zoom keys `=` and `-`.
- **World map**, `M`. Drag to move (it keeps drifting a little), the wheel zooms towards the cursor, arrow keys or
  `W A S D` move, `Space` returns to you, `+` and `-` zoom, `Esc` closes.
- Blocks are drawn with the mean colour of their own top texture (your resource pack included), tinted as the game tints
  them, shaded by the slope, with water laid over its floor by depth.

Built in Rust with no dependencies outside the SDK: the part that does not need the game is the crate
`src/core` (`cargo test --manifest-path src/core/Cargo.toml`).
