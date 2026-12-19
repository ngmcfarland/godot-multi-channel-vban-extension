pub mod mixer;

mod bridge;

use godot::prelude::*;

struct VbanSpatialMixerExtension;

#[gdextension]
unsafe impl ExtensionLibrary for VbanSpatialMixerExtension {}
pub mod vban;
