use std::path::PathBuf;

use anyhow::{Context as _, Result, bail};

/// GPU frames queued at once. Two keeps the GPU busy while the next frame is encoded.
const DEFAULT_GPU_FRAMES: usize = 2;

#[derive(Debug, Clone, PartialEq)]
pub struct Options {
    pub port: u16,
    pub robot: Option<PathBuf>,
    /// A lighter robot for the heads-up scene while the camera is not close.
    pub robot_far: Option<PathBuf>,
    pub field: Option<PathBuf>,
    /// Frames a view may have sent but not yet seen acked; 0 leaves only the ring size.
    pub max_ahead: usize,
    pub gpu_frames: usize,
    pub color_bars: bool,
    pub log_stats: bool,
    /// Prints where the heads-up camera is, every frame.
    pub log_camera: bool,
    /// Direct3D 12 only: checks every GPU call, and prints the errors and a running count.
    pub debug_layer: bool,
    /// Every frame moves the heads-up scene on by 1 / this many seconds, however long it took,
    /// which renders the same frames on any machine.
    pub step_hz: Option<f64>,
}

impl Options {
    pub fn from_args(args: impl IntoIterator<Item = String>) -> Result<Self> {
        let mut options = Self {
            port: 0,
            robot: None,
            robot_far: None,
            field: None,
            max_ahead: 0,
            gpu_frames: DEFAULT_GPU_FRAMES,
            color_bars: false,
            log_stats: false,
            log_camera: false,
            debug_layer: false,
            step_hz: None,
        };
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            let mut value = || args.next().with_context(|| format!("{arg} needs a value"));
            match arg.as_str() {
                "--port" => options.port = value()?.parse()?,
                "--robot" => options.robot = Some(value()?.into()),
                "--robot-far" => options.robot_far = Some(value()?.into()),
                "--field" => options.field = Some(value()?.into()),
                "--max-ahead" => options.max_ahead = value()?.parse()?,
                "--gpu-frames" => options.gpu_frames = value()?.parse::<usize>()?.max(1),
                "--color-bars" => options.color_bars = true,
                "--log-stats" => options.log_stats = true,
                "--log-camera" => options.log_camera = true,
                "--debug-layer" => options.debug_layer = true,
                "--step-hz" => options.step_hz = Some(value()?.parse()?),
                // For Godot's robot camera. The one here takes no input.
                "--no-idle-return" => {}
                other => bail!("unknown argument {other}"),
            }
        }
        if options.port == 0 {
            bail!("--port is required: the host listens there");
        }
        Ok(options)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Options> {
        Options::from_args(args.iter().map(|arg| arg.to_string()))
    }

    #[test]
    fn accepts_the_command_line_the_host_builds() {
        let options = parse(&[
            "--port",
            "4242",
            "--robot",
            "/models/robot one.glb",
            "--robot-far",
            "/models/robot far.glb",
            "--field",
            "/models/field.glb",
            "--no-idle-return",
            "--debug-layer",
        ])
        .unwrap();
        assert_eq!(options.port, 4242);
        assert_eq!(options.robot, Some("/models/robot one.glb".into()));
        assert_eq!(options.robot_far, Some("/models/robot far.glb".into()));
        assert_eq!(options.gpu_frames, DEFAULT_GPU_FRAMES);
        assert!(options.debug_layer);
    }

    #[test]
    fn rejects_a_missing_port_and_unknown_flags() {
        assert!(parse(&[]).is_err());
        assert!(parse(&["--port", "1", "--bogus"]).is_err());
        assert!(parse(&["--port"]).is_err());
    }
}
