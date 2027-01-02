//! Meridian's core: everything about the map that does not need the game. The game side only feeds it columns
//! read from the world, uploads the tiles and pictures it makes, and draws them.

pub mod anvil;
pub mod camera;
pub mod color;
pub mod command;
pub mod inflate;
pub mod layout;
pub mod light;
pub mod marker;
pub mod nbt;
pub mod persist;
pub mod radar;
pub mod render;
pub mod slice;
pub mod store;
pub mod tiles;
pub mod view;
pub mod waypoint;

pub use camera::{Camera, NOTCH, ZOOM_MAX, ZOOM_MIN};
pub use color::Rgba;
pub use layout::mini_side;
pub use light::Light;
pub use marker::Pointer;
pub use render::{Options, render};
pub use store::{CHUNK, Column, MapStore};
pub use tiles::{TILE, TileKey};
pub use view::{Shape, View};
