//! The robot-to-dashboard contract `dash/1.3` (`.specs/robot-telemetry.md`): its wire format, the
//! model the screens read, and commands to the robot.
//!
//! For the screens: [`DashModel::robots`] (other robots to draw), [`DashModel::fuel`] (the ball map),
//! [`DashModel::fsd`] (the pin,
//! trip, stance and last end reason), [`DashModel::fsd_end`] (end cues), [`DashModel::path_cues`]
//! (contact and safety on the shown path), [`DashModel::fsd_refusal`] (refused engages),
//! [`DashModel::caps`], and [`fsd::FsdCommands`] to send
//! `fsd.engage`, `fsd.cancel`, `fsd.goto`, `fsd.clear` and `fsd.stance` and follow each
//! command's ack.

pub mod auto_select;
pub mod clock;
pub mod command;
pub mod fsd;
pub mod model;
pub mod replay;
pub mod time_format;
pub mod wire;

pub use clock::Clock;
pub use fsd::{
    CommandStatus, FsdAvailability, FsdCommand, FsdCommandKind, FsdCommands, FsdSendError,
};
pub use model::{
    ClockView, DashModel, FsdEnd, FsdRefusal, FsdView, Link, Notice, PathCues, PathShown,
    RobotView, RobotsView, Sample, TrackedRobot,
};
pub use wire::{
    Alliance, Caps, ContactKind, DashFuel, DriveState, EndCue, EndReason, FsdStatus, FsdTarget,
    FuelSource, RefusalSource, Safety, Trip,
};
