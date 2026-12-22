//! Screens and displays against `conformance/NAME.cues.json` and packed clips against `conformance/clip-vectors.json`.
//! All of these were worked out without this crate.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use serde::Deserialize;
use stick_show::*;

#[derive(Deserialize)]
struct Expect {
    sticks: String,
    samples: Vec<Sample>,
}

/// A screen is a clip and one of its pictures, or null for the menu.
#[derive(Deserialize)]
struct Sample {
    t: f64,
    left: Option<(String, u32)>,
    right: Option<(String, u32)>,
    displays: BTreeMap<String, Option<Video>>,
}

#[derive(Deserialize)]
struct Video {
    media: String,
    at: f64,
    moving: bool,
    opacity: f32,
    volume: f32,
}

fn folder() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("conformance")
}

fn show_named(name: &str) -> Show {
    let read = read_show(&fs::read_to_string(folder().join(format!("{name}.lightshow.json"))).unwrap()).unwrap();
    assert_eq!(read.notes, vec![], "{name}");
    read.show
}

fn vectors() -> serde_json::Value {
    serde_json::from_str(&fs::read_to_string(folder().join("clip-vectors.json")).unwrap()).unwrap()
}

fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0, |crc: u32, byte| {
        (0..8).fold(crc ^ *byte as u32, |v, _| if v & 1 == 1 { v >> 1 ^ 0xedb8_8320 } else { v >> 1 })
    })
}

#[test]
fn cues_are_as_expected() {
    let mut seen = 0;
    for file in fs::read_dir(folder()).unwrap() {
        let path = file.unwrap().path();
        let Some(name) = path.file_name().unwrap().to_str().unwrap().strip_suffix(".cues.json") else { continue };
        let expect: Expect = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        let show = show_named(name);
        let sticks = match expect.sticks.as_str() {
            "left" => Sticks::Left,
            "right" => Sticks::Right,
            _ => Sticks::Both,
        };
        let mut player = Player::new(&show, sticks, Guard::On);
        let picture = |cue: &Option<(String, u32)>| {
            cue.as_ref().map(|(id, index)| {
                let clip = show.screens.clips.iter().find(|clip| clip.id == *id).unwrap();
                *Clip::from_base64(&clip.data).unwrap().picture(*index)
            })
        };
        for sample in &expect.samples {
            let t = sample.t;
            let screens = player.screens(t);
            assert!(screens.left == picture(&sample.left), "{name} at {t} s, left screen");
            assert!(screens.right == picture(&sample.right), "{name} at {t} s, right screen");

            let cues = player.displays(t);
            let table = displays().iter().map(|d| &d.id).filter(|id| sample.displays.contains_key(*id));
            assert!(cues.iter().map(|cue| &cue.display).eq(table), "{name} at {t} s, which displays");
            for cue in &cues {
                let place = format!("{name} at {t} s, {}", cue.display);
                match (&cue.video, &sample.displays[&cue.display]) {
                    (None, None) => (),
                    (Some(video), Some(expected)) => {
                        assert_eq!((&video.media, video.moving), (&expected.media, expected.moving), "{place}");
                        assert!((video.at - expected.at).abs() < 1e-9, "{place}: {}", video.at);
                        assert!((video.opacity - expected.opacity).abs() < 1e-6, "{place}: {}", video.opacity);
                        assert!((video.volume - expected.volume).abs() < 1e-6, "{place}: {}", video.volume);
                    }
                    (video, _) => panic!("{place}: {video:?}"),
                }
            }
        }
        seen += 1;
    }
    assert_eq!(seen, 3);
}

#[test]
fn clips_come_out_as_in_the_vectors() {
    for vector in vectors()["clips"].as_array().unwrap() {
        let name = vector["name"].as_str().unwrap();
        let mut clip = Clip::from_base64(vector["base64"].as_str().unwrap()).unwrap();
        assert_eq!(clip.count() as u64, vector["count"].as_u64().unwrap(), "{name}");
        assert_eq!(clip.rate() as u64, vector["rate_millihertz"].as_u64().unwrap(), "{name}");
        let frames = vector["frames"].as_array().unwrap();
        for frame in frames.iter().chain(frames.iter().rev()) {
            let index = frame["index"].as_u64().unwrap() as u32;
            let picture = *clip.picture(index);
            assert_eq!(crc32(&picture) as u64, frame["crc"].as_u64().unwrap(), "{name}, picture {index}");
            for sample in frame["bytes"].as_array().unwrap() {
                assert_eq!(picture[sample[0].as_u64().unwrap() as usize] as u64, sample[1].as_u64().unwrap());
            }
        }
        let last = *clip.picture(clip.count() - 1);
        assert_eq!(*clip.picture(u32::MAX), last, "{name}, past the end");
    }
}

#[test]
fn damaged_clips_are_refused() {
    for vector in vectors()["damaged"].as_array().unwrap() {
        let name = vector["name"].as_str().unwrap();
        let error = Clip::from_base64(vector["base64"].as_str().unwrap()).unwrap_err();
        assert!(error.0.ends_with('.'), "{name}: {error}");
    }
    for text in ["", "=", "====", "RlNTQw==", "not base64"] {
        assert!(Clip::from_base64(text).is_err(), "{text}");
    }
}

/// With a right checksum, so that the checks behind it are reached.
#[test]
fn clips_with_random_damage_never_crash() {
    let mut dice = 9u64;
    let mut roll = |sides: usize| {
        dice ^= dice << 13;
        dice ^= dice >> 7;
        dice ^= dice << 17;
        (dice % sides as u64) as usize
    };
    let show = show_named("media");
    let clips: Vec<Vec<u8>> = show.screens.clips.iter().map(|clip| base64(&clip.data)).collect();
    let (mut read, mut refused) = (0, 0);
    for round in 0..40_000 {
        let mut bytes = clips[round % clips.len()].clone();
        for _ in 0..1 + roll(3) {
            let at = if roll(4) == 0 { roll(36) } else { roll(bytes.len()) };
            bytes[at] = [0, 0xff, 0x7f, 0x80, roll(256) as u8][roll(5)];
        }
        if roll(8) == 0 {
            bytes.truncate(roll(bytes.len()));
        }
        if let Some(end) = bytes.len().checked_sub(4) {
            if roll(4) > 0 && end >= 36 {
                let body = (end - 36) as u32;
                bytes[32..36].copy_from_slice(&body.to_le_bytes());
            }
            let crc = crc32(&bytes[..end]);
            bytes[end..].copy_from_slice(&crc.to_le_bytes());
        }
        match Clip::open(&bytes) {
            Err(_) => refused += 1,
            Ok(mut clip) => {
                read += 1;
                for _ in 0..4 {
                    let index = roll(clip.count() as usize + 2) as u32;
                    clip.picture(index);
                }
            }
        }
    }
    assert!(read > 2000 && refused > 2000, "{read} read, {refused} refused");
}

fn base64(text: &str) -> Vec<u8> {
    const DIGITS: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let bits = text.trim_end_matches('=').chars().map(|c| DIGITS.find(c).unwrap() as u32);
    let mut out = Vec::new();
    let (mut word, mut size) = (0u32, 0);
    for six in bits {
        word = (word << 6 | six) & 0xffff;
        size += 6;
        if size >= 8 {
            size -= 8;
            out.push((word >> size) as u8);
        }
    }
    out
}

#[test]
fn a_block_hides_what_is_below_even_without_a_picture() {
    let mut show = show_named("media");
    show.screens.clips.iter_mut().find(|clip| clip.id == "clipfour").unwrap().data.clear();
    let mut player = Player::new(&show, Sticks::Both, Guard::On);
    let screens = player.screens(2.5);
    assert_eq!((screens.left.is_none(), screens.right.is_some()), (true, true));
}

#[test]
fn a_changed_show_keeps_the_pictures_of_its_clips() {
    let mut show = show_named("media");
    let mut player = Player::new(&show, Sticks::Both, Guard::On);
    let before = player.screens(0.4).left.unwrap();
    for clip in &mut show.screens.clips {
        clip.data.clear();
    }
    show.screens.tracks[0].blocks[0].start = 0.2;
    player.update(&show);
    assert_eq!(player.screens(0.1), ScreenFrame::default());
    assert_eq!(player.screens(0.6).left, Some(before));

    player.set_clip("clipten0", None);
    assert_eq!(player.screens(0.6).left, None);
    let four = show_named("media").screens.clips.remove(1);
    player.set_clip("clipten0", Some(Clip::from_base64(&four.data).unwrap()));
    assert!(player.screens(0.6).left.is_some());
    show.screens.clips.remove(0);
    player.update(&show);
    assert_eq!(player.screens(0.6).left, None, "the clip is not in the show any more");
}

#[test]
fn shows_that_no_reader_checked_do_not_crash() {
    let odd = [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -1.0, 0.0, 1e300];
    for value in odd {
        let mut show = show_named("media");
        show.screens.fps_cap = Some(value);
        for block in show.screens.tracks.iter_mut().flat_map(|track| &mut track.blocks) {
            (block.from, block.to) = (value, Some(-value));
        }
        for block in show.displays.iter_mut().flat_map(|track| &mut track.blocks) {
            (block.from, block.fade_in) = (value, value);
        }
        for sticks in [Sticks::Both, Sticks::Left, Sticks::Right] {
            let mut player = Player::new(&show, sticks, Guard::On);
            for t in odd.into_iter().chain((0..60).map(|i| i as f64 * 0.21)) {
                player.screens(t);
                player.displays(t);
            }
        }
    }
}
