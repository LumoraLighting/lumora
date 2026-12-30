//! Lumora engine: plays cues, computes DMX frames and sends them. It knows
//! nothing of how a show is made; a desk tells it what to play, see [`wire`].
//!
//! The Python modules under `lumora/` are the reference for most of it.
#![forbid(unsafe_code)]

pub mod artnet;
mod awake;
pub mod card;
pub mod cells;
pub mod client;
mod crew;
pub mod cues;
pub mod effects;
pub mod eventlog;
pub mod fade;
pub mod fixtures;
pub mod formula;
pub mod guard;
pub mod library;
pub mod link;
pub mod masters;
pub mod merge;
pub mod news;
pub mod offer;
pub mod output;
pub mod patch;
pub mod pixelwire;
pub mod playback;
pub mod profile;
pub mod rig;
pub mod route;
pub mod sacn;
pub mod server;
pub mod shown;
pub mod stage;
pub mod text;
pub mod wire;
