//! GPU textures the host process can open, and the signal that the GPU has finished one.

#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
pub use mac::{create, notify_when_drawn};

#[cfg(not(target_os = "macos"))]
mod unsupported;
#[cfg(not(target_os = "macos"))]
pub use unsupported::{create, notify_when_drawn};

use bevy::render::render_resource::{Texture, TextureFormat};

/// Slots hold sRGB-encoded bytes in a format without the sRGB tag, which is what the host
/// samples them as.
pub const FORMAT: TextureFormat = TextureFormat::Rgba8Unorm;

pub struct Slot {
    pub texture: Texture,
    pub id: u32,
}
