//! Meridian's core: everything about the map that does not need the game. The game side only feeds it columns
//! read from the world and uploads the pixels it draws.

pub mod camera;
pub mod color;
pub mod layout;
pub mod render;
pub mod store;
pub mod view;

pub use camera::{Camera, NOTCH, ZOOM_MAX, ZOOM_MIN};
pub use color::Rgba;
pub use layout::{map_layout, mini_side};
pub use render::{Arrow, Options, draw_arrow, render};
pub use store::{CHUNK, Column, MapStore, Shading};
pub use view::{Shape, View};
