use anyhow::{Result, bail};
use bevy::render::renderer::{RenderDevice, RenderQueue};

use super::Slot;

pub fn create(
    _device: &RenderDevice,
    _view: u32,
    _generation: u32,
    _width: u32,
    _height: u32,
) -> Result<Slot> {
    bail!("the Bevy renderer has no shared textures on this platform yet")
}

pub fn notify_when_drawn(
    _queue: &RenderQueue,
    _slots: &[&Slot],
    _on_done: impl Fn() + Send + Sync + 'static,
) -> Result<()> {
    bail!("the Bevy renderer has no shared textures on this platform yet")
}
