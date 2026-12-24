//! When a Godot frame actually reaches the display. The patched renderer reports which surface
//! buffers each presented drawable carried and when it was presented; views record which frame
//! each buffer held when they painted it.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use crate::stats::{FpsCounter, Smoothed};

#[derive(Clone, Copy)]
pub struct Painted {
    pub view: u32,
    pub seq: u64,
    pub ready_us: u64,
    pub input_stamp: u64,
}

#[derive(Default, Clone, Copy)]
pub struct PresentStats {
    pub age_ms: Smoothed,
    pub input_ms: Smoothed,
    pub fps: FpsCounter,
    /// Presents since launch that showed the same frame as the one before.
    pub repeated: u64,
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    last_seq: u64,
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    last_input: u64,
}

#[derive(Default)]
struct Tracker {
    buffers: HashMap<usize, Painted>,
    views: HashMap<u32, PresentStats>,
    observed: bool,
}

fn tracker() -> &'static Mutex<Tracker> {
    static TRACKER: OnceLock<Mutex<Tracker>> = OnceLock::new();
    TRACKER.get_or_init(Default::default)
}

pub fn install() {
    #[cfg(target_os = "macos")]
    gpui_apple::metal_renderer::set_surface_present_observer(|buffers| {
        let frames = frames_in(buffers);
        Box::new(move |presented_s| presented(&frames, host_time_to_wall_us(presented_s)))
    });
}

/// The frames these buffers hold now. A frame reaches the display about 40 ms after its draw, and
/// by then the ring may have put a newer one in its buffer, so this has to be asked at the draw.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn frames_in(buffers: &[usize]) -> Vec<Painted> {
    let tracker = tracker().lock().unwrap();
    buffers
        .iter()
        .filter_map(|address| tracker.buffers.get(address).copied())
        .collect()
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn presented(frames: &[Painted], present_us: u64) {
    let mut tracker = tracker().lock().unwrap();
    tracker.observed = true;
    for frame in frames {
        let stats = tracker.views.entry(frame.view).or_default();
        if frame.seq > stats.last_seq {
            stats.last_seq = frame.seq;
            stats.fps.tick();
            stats
                .age_ms
                .push(present_us.saturating_sub(frame.ready_us) as f32 / 1000.0);
        } else if frame.seq == stats.last_seq {
            stats.repeated += 1;
        }
        if frame.input_stamp > stats.last_input {
            stats.last_input = frame.input_stamp;
            stats
                .input_ms
                .push(present_us.saturating_sub(frame.input_stamp) as f32 / 1000.0);
        }
    }
}

/// Whether the renderer has reported any presentation; until then views fall back to paint time.
pub fn is_observed() -> bool {
    tracker().lock().unwrap().observed
}

pub fn painted(buffer_address: usize, frame: Painted) {
    tracker()
        .lock()
        .unwrap()
        .buffers
        .insert(buffer_address, frame);
}

pub fn forget(buffer_address: usize) {
    tracker().lock().unwrap().buffers.remove(&buffer_address);
}

pub fn stats(view: u32) -> PresentStats {
    tracker()
        .lock()
        .unwrap()
        .views
        .get(&view)
        .copied()
        .unwrap_or_default()
}

/// `presentedTime` is on the CACurrentMediaTime clock (mach_absolute_time in seconds).
#[cfg(target_os = "macos")]
#[allow(deprecated)]
fn host_time_to_wall_us(host_s: f64) -> u64 {
    let mut timebase = libc::mach_timebase_info { numer: 0, denom: 0 };
    let now_ticks = unsafe {
        libc::mach_timebase_info(&mut timebase);
        libc::mach_absolute_time()
    };
    let now_s = now_ticks as f64 * f64::from(timebase.numer) / f64::from(timebase.denom) / 1e9;
    let behind_us = ((now_s - host_s) * 1e6).max(0.0) as u64;
    protocol::now_us().saturating_sub(behind_us)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_buffer_reused_before_its_frame_is_presented_does_not_change_that_frame() {
        const BUFFER: usize = 0x1000;
        let frame = |seq| Painted {
            view: 900,
            seq,
            ready_us: seq * 10_000,
            input_stamp: 0,
        };
        painted(BUFFER, frame(1));
        let drawn = frames_in(&[BUFFER]);
        painted(BUFFER, frame(5));
        presented(&drawn, 57_000);
        let stats = stats(900);
        assert_eq!(stats.age_ms.get(), Some(47.0));
        assert_eq!(stats.last_seq, 1);
    }

    #[test]
    fn a_frame_presented_again_counts_as_repeated() {
        let frame = |seq| Painted {
            view: 901,
            seq,
            ready_us: 0,
            input_stamp: 0,
        };
        for seq in [1, 2, 2, 3, 3, 3, 5] {
            presented(&[frame(seq)], 1);
        }
        assert_eq!(stats(901).repeated, 3);
    }
}
