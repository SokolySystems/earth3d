//! MapLibre lighting for signed city layers. Attach one [`Facades`] plugin after
//! MapLibre queues vector and mesh draws. The host owns the sky, camera, data
//! sources and layer selection. Update [`EMISSION`] and [`STREETS`] in the map's
//! global state as the sun moves. Missing values leave lights off.

#[cfg(feature = "draw-audit")]
pub mod audit;
mod twilight;
mod windows;

pub use twilight::{CityLight, EMISSION, STREETS};
pub use windows::{EMISSION_WGSL, Facades, paint, uniform_bytes};
