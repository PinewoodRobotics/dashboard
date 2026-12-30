//! Headless Bevy renderer for the GPUI host: views the host opens over the socket render into
//! rings of GPU textures it shares with this process. No window, no winit, no event loop.

mod centerline;
pub mod color_bars;
mod cover;
#[cfg(windows)]
mod d3d12;
#[cfg(any(windows, test))]
mod debug_log;
mod engine;
mod field;
mod field_holes;
mod field_parts;
mod field_places;
mod fuel_map;
mod ground;
mod heads_up;
mod link;
mod look;
mod model;
mod options;
mod others;
mod pace;
mod path_line;
mod producer;
mod robot_look;
mod sight;
mod slot;
mod stage;
mod tile_pass;
mod view;

pub use options::Options;

pub fn run(options: Options) -> anyhow::Result<()> {
    if options.debug_layer {
        #[cfg(windows)]
        d3d12::enable_debug_layer();
        #[cfg(not(windows))]
        anyhow::bail!("--debug-layer is for Direct3D 12; on macOS set MTL_DEBUG_LAYER=1 instead");
    }
    producer::Producer::start(options)?.run()
}
