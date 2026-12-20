//! GPU textures the host process can open, and the signal that the GPU has finished one.

#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
pub use mac::{create, notify_when_drawn};

#[cfg(windows)]
mod win;
#[cfg(windows)]
pub use win::{create, notify_when_drawn, release_to_host};

#[cfg(not(any(target_os = "macos", windows)))]
mod unsupported;
#[cfg(not(any(target_os = "macos", windows)))]
pub use unsupported::{create, notify_when_drawn};

use bevy::render::render_resource::{Texture, TextureFormat};

/// Slots hold sRGB-encoded bytes in a format without the sRGB tag, which is what the host
/// samples them as.
pub const FORMAT: TextureFormat = TextureFormat::Rgba8Unorm;

pub struct Slot {
    pub texture: Texture,
    pub id: u32,
    #[cfg(windows)]
    _share: win::Share,
}
