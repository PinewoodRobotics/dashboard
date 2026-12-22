//! Plays `dash_core::chime` when an AI takes the robot and when a driver takes it back. The sound
//! plays on a thread of its own, so the UI never waits for it, and without a working audio device
//! nothing happens.

use std::sync::mpsc::{self, Sender};

use dash_core::chime::{Chime, Handover};
use dash_core::dash::{DriveState, EndCue, FsdEnd};
use gpui_kit::*;

use crate::mock::MockData;

pub fn install(data: &Entity<MockData>, cx: &mut App) {
    let Some(player) = start_player() else {
        return;
    };
    let mut handover = Handover::default();
    handover.update(heard(data.read(cx)));
    let mut end_seen = data.read(cx).dash.fsd_end().map(|e| e.seq);
    cx.observe(data, move |data, cx| {
        let data = data.read(cx);
        let state = heard(data);
        let end = data.dash.fsd_end();
        let new_end = end.filter(|e| Some(e.seq) != end_seen);
        end_seen = end.map(|e| e.seq);
        let chime = handover.update(state).or_else(|| {
            new_end
                .filter(|_| state.is_some())
                .and_then(|e| end_chime(&e))
        });
        if let Some(chime) = chime {
            let _ = player.send(chime);
        }
    })
    .detach();
}

/// The handover already falls for every end that gives the robot to the driver. Any other end
/// that should be heard falls here.
pub fn end_chime(end: &FsdEnd) -> Option<Chime> {
    (end.cue() != EndCue::Nothing && end.to != DriveState::Human).then_some(Chime::Disengage)
}

pub fn heard(data: &MockData) -> Option<DriveState> {
    let audible = data.replay.as_ref().is_none_or(|r| r.audible);
    data.drive.state.filter(|_| audible && data.dash.is_live())
}

fn start_player() -> Option<Sender<Chime>> {
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("chime".into())
        .spawn(move || {
            let mut output = platform::Output::new();
            for chime in rx {
                output.play(chime);
            }
        })
        .ok()?;
    Some(tx)
}

#[cfg(target_os = "macos")]
mod platform {
    use dash_core::chime::{Chime, wav};
    use objc2::AnyThread;
    use objc2::rc::{Retained, autoreleasepool};
    use objc2_app_kit::NSSound;
    use objc2_foundation::NSData;

    pub struct Output {
        engage: Option<Retained<NSSound>>,
        disengage: Option<Retained<NSSound>>,
    }

    impl Output {
        pub fn new() -> Self {
            autoreleasepool(|_| Self {
                engage: sound(Chime::Engage),
                disengage: sound(Chime::Disengage),
            })
        }

        pub fn play(&mut self, chime: Chime) {
            autoreleasepool(|_| {
                // This thread has no run loop, so NSSound never hears that a sound ended and
                // refuses to play it again until it is stopped.
                for sound in [&self.engage, &self.disengage].into_iter().flatten() {
                    sound.stop();
                }
                let sound = match chime {
                    Chime::Engage => &self.engage,
                    Chime::Disengage => &self.disengage,
                };
                if let Some(sound) = sound {
                    sound.play();
                }
            });
        }
    }

    fn sound(chime: Chime) -> Option<Retained<NSSound>> {
        NSSound::initWithData(NSSound::alloc(), &NSData::with_bytes(&wav(chime)))
    }
}

#[cfg(windows)]
mod platform {
    use std::sync::OnceLock;

    use dash_core::chime::{Chime, wav};
    use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
    use windows::core::PCWSTR;

    /// SND_ASYNC reads the file from memory while it plays, so it must outlive any sound.
    static SOUNDS: OnceLock<[Vec<u8>; 2]> = OnceLock::new();

    pub struct Output;

    impl Output {
        pub fn new() -> Self {
            SOUNDS.get_or_init(|| [wav(Chime::Engage), wav(Chime::Disengage)]);
            Self
        }

        pub fn play(&mut self, chime: Chime) {
            let Some(sounds) = SOUNDS.get() else {
                return;
            };
            let file = match chime {
                Chime::Engage => &sounds[0],
                Chime::Disengage => &sounds[1],
            };
            // SAFETY: with SND_MEMORY the pointer is a whole WAV file that lives forever.
            unsafe {
                let _ = PlaySoundW(
                    PCWSTR(file.as_ptr().cast()),
                    None,
                    SND_MEMORY | SND_ASYNC | SND_NODEFAULT,
                );
            }
        }
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod platform {
    use dash_core::chime::Chime;

    pub struct Output;

    impl Output {
        pub fn new() -> Self {
            Self
        }

        pub fn play(&mut self, _: Chime) {}
    }
}

#[cfg(test)]
mod tests {
    use dash_core::dash::DriveState;

    use dash_core::chime::Chime;
    use dash_core::dash::{EndReason, FsdEnd};

    use super::{end_chime, heard};
    use crate::mock::{MockData, Scenario};

    #[test]
    fn nothing_is_heard_while_the_link_is_down() {
        assert_eq!(
            heard(&MockData::new(Scenario::Autonomous)),
            Some(DriveState::Auto)
        );
        assert_eq!(
            heard(&MockData::new(Scenario::Teleop)),
            Some(DriveState::Human)
        );
        let lost = MockData::new(Scenario::NtDisconnected);
        assert_eq!(lost.drive.state, Some(DriveState::Human));
        assert_eq!(heard(&lost), None);
    }

    #[test]
    fn an_end_falls_once_whichever_way_it_comes() {
        let end = |to, reason| FsdEnd {
            seq: 1,
            at_us: 0,
            to,
            reason,
        };
        assert_eq!(
            end_chime(&end(DriveState::Human, Some(EndReason::NoRoute))),
            None
        );
        assert_eq!(
            end_chime(&end(DriveState::Hold, Some(EndReason::Disabled))),
            None
        );
        assert_eq!(
            end_chime(&end(DriveState::Fault, None)),
            Some(Chime::Disengage)
        );
        assert_eq!(
            end_chime(&end(DriveState::Fault, Some(EndReason::Unknown(40)))),
            Some(Chime::Disengage)
        );
    }
}
