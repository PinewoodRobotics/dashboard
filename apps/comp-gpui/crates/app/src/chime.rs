//! Plays `dash_core::chime` when an AI takes the robot and when a driver takes it back. The sound
//! plays on a thread of its own, so the UI never waits for it, and without a working audio device
//! nothing happens.

use std::sync::mpsc::{self, Sender};

use dash_core::chime::{Chime, Handover};
use dash_core::dash::DriveState;
use gpui_kit::*;

use crate::mock::MockData;

pub fn install(data: &Entity<MockData>, cx: &mut App) {
    let Some(player) = start_player() else {
        return;
    };
    let mut handover = Handover::default();
    handover.update(heard(data.read(cx)));
    cx.observe(data, move |data, cx| {
        if let Some(chime) = handover.update(heard(data.read(cx))) {
            let _ = player.send(chime);
        }
    })
    .detach();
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

    use super::heard;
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
}
