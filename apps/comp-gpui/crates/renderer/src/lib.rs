//! Headless Bevy renderer for the GPUI host: views the host opens over the socket render into
//! rings of GPU textures it shares with this process. No window, no winit, no event loop.

pub mod color_bars;
mod engine;
mod link;
mod model;
mod options;
mod producer;
mod slot;
mod stage;
mod view;

pub use options::Options;

pub fn run(options: Options) -> anyhow::Result<()> {
    producer::Producer::start(options)?.run()
}
