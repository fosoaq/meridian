# Meridian

A minimap and a world map for [Horizon](https://playhorizon.dev), the Rust rewrite of Minecraft: Java Edition.
It is written from scratch and uses only the public mod API.

**Prototype.** This version exists to judge how the map looks, how it moves and what it costs.

- **Minimap**, top right, sized to your screen. It turns with you (or keeps north up, with an N on its rim when it
  turns), square or round, four sizes, zoom keys `=` and `-`.
- **World map**, `M`. Drag to move (it keeps drifting a little), the wheel zooms smoothly towards the cursor, arrow
  keys or `W A S D` move, `Space` returns to you, `+` and `-` zoom, `Esc` or `M` closes. The line at the bottom shows
  the block under the cursor, its height and biome. The map opens at the zoom you left it at.
- **How it looks.** Each block is the mean colour of its own top texture (your resource pack included), tinted as the
  game tints it. A low sun in the north-north-west and a bluish sky light the relief, so every rise of the land draws
  a line. Water lies over its floor like tinted glass: clear in the shallows, where sand and seagrass show, deep blue
  far down. Flowers, snow, fallen leaves and kelp show; short grass, torches and glass are looked through.
- **Caves and the Nether.** In the Nether, and after a second out of sight of the sky anywhere else, the map turns to
  a slice of the place you are in: the rooms and tunnels at your height (rock over them is looked through, a lava sea
  or a lake shows its colour), with the solid rock round them left dark. It goes back to the surface once the sky is
  in sight. Each slice is remembered on its own.
- **How it moves.** The world map is made of tiles drawn once and stretched by the GPU: zooming or dragging moves no
  block, it only grows or shrinks. Zoomed out, tiles of averaged blocks take over, so nothing flickers.
- **What it knows.** Every chunk the game loads around you. In single player, also everything your world's save holds
  within about a thousand blocks, read in the background when you join.
  On a server, what you have seen is kept in the game's folder (`meridian/maps/<server>/<dimension>/`, one file for
  each 512 x 512 blocks) and comes back the next time you join.

## Install

In the Mors launcher, open Discover, Mods, and install Meridian; it is built for your game once and kept up to date.
Each release also attaches the `.hmod` file, which any Horizon launcher can install.

Built in Rust with no dependencies outside the SDK: the part that does not need the game is the crate
`src/core` (`cargo test --manifest-path src/core/Cargo.toml`). Setting `MERIDIAN_PERF` in the game's environment
prints what the map costs every five seconds.

## Licence

Copyright © 2026 fosoaq.

Meridian is free software: you can redistribute it and/or modify it under the terms of the GNU Lesser General Public
License as published by the Free Software Foundation, either version 3 of the License, or (at your option) any later
version. It is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied
warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE. See [LICENSE](LICENSE) (the LGPL) and
[LICENSE-GPL-3.0](LICENSE-GPL-3.0) (the GPL it builds on).
