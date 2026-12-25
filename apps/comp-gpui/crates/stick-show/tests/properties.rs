use std::fs;
use std::path::Path;

use stick_show::*;

/// The frozen shows cover every pattern, link, path and layer.
fn shows() -> Vec<(String, String)> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("conformance");
    let mut shows: Vec<_> = fs::read_dir(folder)
        .unwrap()
        .map(|file| file.unwrap().path())
        .filter(|path| path.to_str().unwrap().ends_with(".lightshow.json"))
        .map(|path| (path.file_name().unwrap().to_str().unwrap().to_owned(), fs::read_to_string(&path).unwrap()))
        .collect();
    shows.sort();
    shows
}

struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % sides as u64) as usize
    }
}

#[test]
fn the_order_of_times_does_not_matter() {
    let mut dice = Dice(7);
    for (name, text) in shows() {
        let show = read_show(&text).unwrap().show;
        let mut player = Player::new(&show, Sticks::Both, Guard::On);
        let step = show.length / 300.0;
        let times: Vec<f64> = (0..300).map(|i| i as f64 * step).collect();
        let forward: Vec<Frame> = times.iter().map(|t| player.frame(*t)).collect();
        for _ in 0..150 {
            let i = dice.roll(times.len());
            assert_eq!(player.frame(times[i]), forward[i], "{name} at {}", times[i]);
            let screens = player.screens(times[i]);
            assert_eq!(screens, Player::new(&show, Sticks::Both, Guard::On).screens(times[i]), "{name}, screens");
        }
        let i = dice.roll(times.len());
        assert_eq!(Player::new(&show, Sticks::Both, Guard::On).frame(times[i]), forward[i], "{name}, a new player");
    }
}

#[test]
fn a_changed_show_draws_like_a_new_one() {
    let mut dice = Dice(11);
    for (name, text) in shows() {
        let mut show = read_show(&text).unwrap().show;
        let mut player = Player::new(&show, Sticks::Both, Guard::AsShow);
        for change in 0..6 {
            match change {
                0 => show.tracks[0].blocks[0]
                    .look
                    .controls
                    .insert("brightness".into(), Value::Number(0.4))
                    .map_or((), drop),
                1 => show.link = Link::Mirror,
                2 => show.theme[0].color = "#123456".into(),
                3 => show.grid.bpm = 97.0,
                4 => show.brightness = 0.5,
                _ => drop(show.tracks[0].blocks.pop()),
            }
            player.update(&show);
            let mut fresh = Player::new(&show, Sticks::Both, Guard::AsShow);
            for _ in 0..10 {
                let t = dice.roll((show.length * 1000.0) as usize) as f64 / 1000.0;
                assert_eq!(player.frame(t), fresh.frame(t), "{name}, change {change}, at {t}");
            }
        }
    }
}

#[test]
fn light_stays_between_dark_and_full_and_dark_outside_the_show() {
    for (name, text) in shows() {
        let show = read_show(&text).unwrap().show;
        let mut player = Player::new(&show, Sticks::Both, Guard::AsShow);
        for t in [-1.0, -1e-9, show.length, show.length + 5.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(player.frame(t), Frame::BLACK, "{name} at {t}");
        }
        for i in 0..500 {
            let frame = player.frame(show.length * i as f64 / 500.0);
            assert!(frame.left.iter().chain(&frame.right).flatten().all(|v| (0.0..=1.0).contains(v)), "{name}");
        }
    }
}

/// Whatever a file holds, reading it ends in a show that draws or in an error, never in a panic.
#[test]
fn damaged_files_do_not_crash() {
    let mut dice = Dice(3);
    let pieces = ["null", "-1", "1e308", "0", "\"\"", "[]", "{}", "true", ",", "\"x\"", "1e-308", "9999999999999"];
    let (mut read, mut refused) = (0, 0);
    for (_, text) in shows().iter().filter(|(_, text)| text.len() < 25_000) {
        for round in 0..400 {
            let mut damaged = text.clone();
            if round % 8 == 0 {
                damaged.truncate(dice.roll(text.len()));
            } else {
                // Swaps whole values, or most of the damage would only break the JSON.
                for _ in 0..1 + dice.roll(3) {
                    let colons: Vec<usize> = damaged.match_indices(": ").map(|(i, _)| i + 2).collect();
                    let from = colons[dice.roll(colons.len())];
                    let Some(length) = damaged[from..].find(['\n', ',']) else { continue };
                    if !damaged[from..from + length].contains(['{', '[']) {
                        damaged.replace_range(from..from + length, pieces[dice.roll(pieces.len())]);
                    }
                }
            }
            match read_show(&damaged) {
                Ok(result) => {
                    read += 1;
                    let mut player = Player::new(&result.show, Sticks::Both, Guard::On);
                    for i in 0..5 {
                        let frame = player.frame(result.show.length * i as f64 / 5.0);
                        assert!(frame.left.iter().flatten().all(|v| (0.0..=1.0).contains(v)), "{damaged}");
                        player.screens(result.show.length * i as f64 / 5.0);
                        for video in player.displays(result.show.length * i as f64 / 5.0).iter().flat_map(|c| &c.video)
                        {
                            assert!(video.at.is_finite() && video.at >= 0.0, "{damaged}");
                            assert!((0.0..=1.0).contains(&video.opacity) && (0.0..=1.0).contains(&video.volume));
                        }
                    }
                    let again = read_show(&write_show(&result.show)).unwrap();
                    assert_eq!(again.show, result.show);
                }
                Err(error) => {
                    refused += 1;
                    assert!(!error.0.is_empty());
                }
            }
        }
    }
    assert!(read > 500 && refused > 500, "{read} read, {refused} refused");
}

fn full_strobe(per_second: f64) -> Show {
    let mut show = empty_show(8.0);
    let mut block = block_of(preset("strobe").unwrap(), "strobe00", 0.0, 8.0);
    block.look.controls.insert("rhythm".into(), Value::Text("x...x...x...x...".into()));
    block.look.controls.insert("fade".into(), Value::Number(0.5));
    block.look.rate = Rate { per: Per::Seconds, n: 4.0 / per_second };
    show.tracks[0].blocks = vec![block];
    show
}

fn swing(player: &mut Player, from: f64, to: f64) -> f32 {
    let mean = |frame: Frame| frame.left.iter().flatten().sum::<f32>() / 72.0;
    let means: Vec<f32> =
        (0..).map(|i| from + i as f64 * 0.005).take_while(|t| *t < to).map(|t| mean(player.frame(t))).collect();
    means.iter().fold(0.0, |top: f32, v| top.max(*v)) - means.iter().fold(1.0, |low: f32, v| low.min(*v))
}

#[test]
fn fast_flashing_is_softened_and_slow_flashing_is_not() {
    for per_second in [4.0, 6.0, 8.0, 12.0, 20.0, 25.0, 50.0, 70.0] {
        let mut player = Player::new(&full_strobe(per_second), Sticks::Both, Guard::AsShow);
        let swing = swing(&mut player, 2.0, 6.0);
        assert!(swing <= 0.1, "{per_second} a second: {swing}");
    }
    for per_second in [1.0, 2.0, 3.0] {
        let show = full_strobe(per_second);
        let mut guarded = Player::new(&show, Sticks::Both, Guard::On);
        let mut free = Player::new(&Show { flash_guard: false, ..show }, Sticks::Both, Guard::AsShow);
        for i in 0..400 {
            assert_eq!(guarded.frame(i as f64 * 0.02), free.frame(i as f64 * 0.02), "{per_second} a second");
        }
    }
    let raw = Show { flash_guard: false, ..full_strobe(8.0) };
    assert!(swing(&mut Player::new(&raw, Sticks::Both, Guard::AsShow), 2.0, 6.0) > 0.5);
    assert!(swing(&mut Player::new(&raw, Sticks::Both, Guard::On), 2.0, 6.0) <= 0.1, "a player can insist");
}

#[cfg(feature = "export")]
#[test]
fn baked_frames_hold_the_same_levels() {
    let mut show = sample_show();
    show.length = 2.5;
    let bytes = bake(&show, 30, Sticks::Both);
    assert_eq!(&bytes[..4], b"FSF1");
    assert_eq!(bytes[4..12], [1, 0, 30, 3, 24, 99, 0, 0]);
    assert_eq!(u32::from_le_bytes(bytes[12..16].try_into().unwrap()), 75);
    assert_eq!(u32::from_le_bytes(bytes[16..20].try_into().unwrap()), 2500);
    assert_eq!(bytes.len(), 32 + 75 * 144);
    let mut player = Player::new(&show, Sticks::Both, Guard::AsShow);
    for n in [0usize, 31, 74] {
        let frame = player.frame(n as f64 / 30.0);
        let levels: Vec<u8> =
            frame.left.iter().chain(&frame.right).flatten().map(|light| light_to_level(*light)).collect();
        assert_eq!(bytes[32 + n * 144..][..144], levels);
    }
    assert_eq!(bake(&show, 30, Sticks::Right).len(), 32 + 75 * 72);
}

#[cfg(feature = "next-f2")]
#[test]
fn keyframes_are_in_order_and_quiet_when_nothing_moves() {
    let mut show = empty_show(20.0);
    show.tracks[0].blocks = vec![block_of(preset("solid").unwrap(), "solid000", 0.0, 20.0)];
    let still = keyframes(&show, Sticks::Left);
    assert!(still.sticks.right.is_none());
    assert!(still.sticks.left.unwrap().len() <= 3);
    show.tracks[0].blocks = vec![block_of(preset("breathe").unwrap(), "breathe0", 0.0, 20.0)];
    let slow = keyframes(&show, Sticks::Both).sticks.left.unwrap();
    assert!(slow.len() < 120, "{}", slow.len());
    let early = slow[1..].windows(2).find(|pair| pair[1].at - pair[0].at < 0.033);
    assert!(early.is_none(), "{early:?}");
}
