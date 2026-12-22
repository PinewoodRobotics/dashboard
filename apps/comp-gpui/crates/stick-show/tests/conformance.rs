//! Every `NAME.expect.json` in `conformance/` belongs to a `NAME.lightshow.json`. Any renderer of the format can run them.
//!
//! The ones in `by_hand` were worked out on paper. The others were drawn by this crate, looked at, and frozen:
//! `FREEZE=1 cargo test --test conformance` writes them again, only for a deliberate change of the drawing rules.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use stick_show::*;

#[derive(Serialize, Deserialize)]
struct Expect {
    sticks: String,
    samples: Vec<Expected>,
}

/// 72 numbers a stick, linear light, by LED and then channel. Null where the stick does not exist.
#[derive(Serialize, Deserialize)]
struct Expected {
    t: f64,
    left: Option<Vec<f32>>,
    right: Option<Vec<f32>>,
}

const RED: &str = "#ff0000";
const BLUE: &str = "#0000ff";
const WHITE: &str = "#ffffff";

fn folder() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("conformance")
}

fn block(number: usize, id: &str, start: f64, end: f64) -> Block {
    block_of(preset(id).unwrap(), &format!("block{number:03}"), start, end)
}

fn colored(mut block: Block, color: &str) -> Block {
    block.look.colors =
        Colors { stops: Some(vec![Stop { at: 0.0, color: color.into() }]), by: ColorBy::Place, drift: 0.0 };
    block
}

fn set(mut block: Block, controls: &[(&str, Value)]) -> Block {
    block.look.controls.extend(controls.iter().map(|(id, value)| (id.to_string(), value.clone())));
    block
}

fn number(v: f64) -> Value {
    Value::Number(v)
}

fn word(v: &str) -> Value {
    Value::Text(v.into())
}

fn show_of(title: &str, length: f64, tracks: Vec<Vec<Block>>) -> Show {
    let mut show = empty_show(length);
    show.title = title.into();
    show.tracks = tracks
        .into_iter()
        .enumerate()
        .map(|(i, blocks)| Track {
            id: format!("track{i:03}"),
            name: format!("Layer {}", i + 1),
            muted: false,
            solo: false,
            blocks,
        })
        .collect();
    show
}

fn stick(light: impl Fn(usize) -> [f32; 3]) -> Vec<f32> {
    (0..24).flat_map(light).collect()
}

struct Case {
    name: &'static str,
    show: Show,
    sticks: &'static str,
    samples: Vec<Expected>,
}

fn by_hand() -> Vec<Case> {
    let both = |t: f64, left: Vec<f32>, right: Vec<f32>| Expected { t, left: Some(left), right: Some(right) };
    let all = |t: f64, rgb: [f32; 3]| both(t, stick(|_| rgb), stick(|_| rgb));
    let mut cases = Vec::new();

    let green = colored(block(0, "solid", 0.0, 4.0), "#55e600");
    cases.push(Case {
        name: "solid",
        show: show_of("Solid", 4.0, vec![vec![green]]),
        sticks: "both",
        samples: vec![all(0.0, [0.09084, 0.79130, 0.0]), all(3.9, [0.09084, 0.79130, 0.0]), all(4.0, [0.0; 3])],
    });

    let mut fade = colored(block(0, "solid", 0.0, 4.0), WHITE);
    fade.fade_in = 2.0;
    // Smooth step: 0.5 at half, 0.15625 at a quarter.
    let grey = |t, v| all(t, [v; 3]);
    cases.push(Case {
        name: "fade",
        show: show_of("Fade", 4.0, vec![vec![fade]]),
        sticks: "both",
        samples: vec![grey(0.0, 0.0), grey(0.5, 0.15625), grey(1.0, 0.5), grey(2.0, 1.0)],
    });

    let add = |number, color| {
        let mut block = colored(block(number, "solid", 0.0, 4.0), color);
        block.blend = Blend::Add;
        block
    };
    let half_green = set(add(2, "#00ff00"), &[("brightness", number(0.5))]);
    cases.push(Case {
        name: "sum",
        show: show_of("Red twice and half a green", 4.0, vec![vec![add(0, RED)], vec![add(1, RED)], vec![half_green]]),
        sticks: "both",
        samples: vec![all(1.0, [1.0, 0.25, 0.0])],
    });

    let mut painted = set(block(0, "my-picture", 0.0, 4.0), &[("blend", number(0.0))]);
    let mut picture = vec![None; 24];
    picture[4] = Some(RED.to_string());
    picture[8] = Some(BLUE.to_string());
    painted.look.paint = Some(vec![picture]);
    painted.link = Some(Link::Mirror);
    let two = |red: usize, blue: usize| {
        stick(|led| {
            if led == red {
                [1.0, 0.0, 0.0]
            } else if led == blue {
                [0.0, 0.0, 1.0]
            } else {
                [0.0; 3]
            }
        })
    };
    cases.push(Case {
        name: "mirror",
        show: show_of("Mirror", 4.0, vec![vec![painted]]),
        sticks: "both",
        samples: vec![both(1.0, two(4, 8), two(7, 20))],
    });

    let mut left_only = colored(block(0, "solid", 0.0, 4.0), RED);
    left_only.on = On::Left;
    cases.push(Case {
        name: "one-stick",
        show: show_of("Only one stick", 4.0, vec![vec![left_only.clone()]]),
        sticks: "right",
        samples: vec![Expected { t: 1.0, left: None, right: Some(stick(|_| [1.0, 0.0, 0.0])) }],
    });
    cases.push(Case {
        name: "left-of-two",
        show: show_of("Left of two sticks", 4.0, vec![vec![left_only]]),
        sticks: "both",
        samples: vec![both(1.0, stick(|_| [1.0, 0.0, 0.0]), stick(|_| [0.0; 3]))],
    });
    cases
}

fn comet() -> Block {
    let mut comet = colored(block(0, "comet", 0.0, 8.0), WHITE);
    comet.look.controls.clear();
    comet.target = Target::Parts { parts: vec![Part::Ring], each: false };
    comet.look.rate = Rate { per: Per::Beats, n: 4.0 };
    set(comet, &[("trail", number(0.0)), ("path", word("around"))])
}

/// Blocks of `each` seconds, one after the other, and a few times in every one.
fn row(title: &str, each: f64, blocks: Vec<Block>) -> (Show, Vec<f64>) {
    let count = blocks.len();
    let blocks = blocks
        .into_iter()
        .enumerate()
        .map(|(i, block)| Block {
            id: format!("block{i:03}"),
            start: i as f64 * each,
            end: (i + 1) as f64 * each,
            ..block
        })
        .collect();
    let times =
        (0..count).flat_map(|i| [0.13, 0.51, 0.83].map(|share| ((i as f64 + share) * each * 1000.0).round() / 1000.0));
    (show_of(title, count as f64 * each, vec![blocks]), times.collect())
}

fn music() -> Music {
    let curve = |f: &dyn Fn(usize) -> f64| {
        const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let bytes: Vec<u8> = (0..600).map(|i| (f(i) * 255.0) as u8).collect();
        let mut text = String::new();
        for three in bytes.chunks(3) {
            let word = (three[0] as usize) << 16 | (three[1] as usize) << 8 | three[2] as usize;
            text.extend([18, 12, 6, 0].map(|shift| DIGITS[word >> shift & 63] as char));
        }
        text
    };
    let saw = |i: usize, every: usize| 1.0 - (i % every) as f64 / every as f64;
    Music {
        file: MusicFile { name: "test.wav".into(), sha256: "0".repeat(64), duration: 12.0, bundled: false },
        offset_ms: 120.0,
        sections: vec![],
        envelopes: Envelopes {
            rate: 50,
            level: curve(&|i| 0.3 + 0.5 * saw(i, 25)),
            bass: curve(&|i| saw(i, 25)),
            mid: curve(&|i| 0.5 * saw(i, 50)),
            treble: curve(&|i| 0.7 * saw(i, 12)),
        },
        hits: Hits {
            bass: (0..24).flat_map(|i| [i as f64 * 500.0, 100.0 - (i % 4) as f64 * 15.0]).collect(),
            mid: (0..12).flat_map(|i| [500.0 + i as f64 * 1000.0, 80.0]).collect(),
            treble: (0..48).flat_map(|i| [i as f64 * 250.0, 60.0]).collect(),
        },
        confidence: Confidence { tempo: 1.0, downbeat: 1.0, sections: 1.0 },
    }
}

/// Shows whose pictures were drawn by the crate.
fn frozen() -> Vec<(&'static str, Show, &'static str, Vec<f64>)> {
    let mut shows = Vec::new();
    let mut push = |name, sticks, (show, times): (Show, Vec<f64>)| shows.push((name, show, sticks, times));

    push(
        "presets",
        "left",
        row("Every preset", 4.0, catalog().presets.iter().map(|p| block(0, &p.id, 0.0, 1.0)).collect()),
    );

    let mut linked = Vec::new();
    for id in ["comet", "rainbow", "kick", "lighthouse"] {
        for link in [Link::Match, Link::Mirror, Link::Opposite, Link::Separate, Link::Travel] {
            let mut block = block(0, id, 0.0, 1.0);
            block.link = Some(link);
            if link == Link::Separate {
                block.look_right = Some(preset("solid").unwrap().look.clone());
            }
            linked.push(block);
        }
    }
    push("links", "both", row("Two sticks", 2.0, linked));

    let mut placed = Vec::new();
    let parts = |parts: &[Part], each| Target::Parts { parts: parts.to_vec(), each };
    let targets = [
        Target::All,
        parts(&[Part::Grip], false),
        parts(&[Part::LeftKeys, Part::RightKeys], false),
        parts(&[Part::LeftHalf, Part::RightHalf], true),
        Target::Leds { leds: vec![0, 1, 7, 12, 13, 22] },
    ];
    for target in targets {
        for path in ["around", "across", "away", "up", "out"] {
            for symmetry in ["off", "mirror"] {
                let mut block = block(0, "comet", 0.0, 1.0);
                block.target = target.clone();
                placed.push(set(block, &[("path", word(path)), ("symmetry", word(symmetry))]));
            }
        }
    }
    push("paths", "left", row("Paths and targets", 2.0, placed));

    let below = |i| Block { blend: Blend::Over, ..block(i, "rainbow", 0.0, 8.0) };
    let above = [Blend::Over, Blend::Add, Blend::Max, Blend::Shade].into_iter().enumerate();
    let mut above: Vec<Block> = above
        .map(|(i, blend)| Block {
            blend,
            fade_in: 0.5,
            fade_out: 0.5,
            ..block(i + 1, "comet", i as f64 * 2.0, i as f64 * 2.0 + 2.0)
        })
        .collect();
    above[1].start = 1.5;
    above[3] = set(above[3].clone(), &[("hide", Value::Toggle(true))]);
    let times = (0..16).map(|i| i as f64 * 0.5 + 0.21).collect();
    push("blends", "left", (show_of("Layers", 8.0, vec![vec![below(0)], above]), times));

    let shape = |shape, every| Move::Shape { shape, from: 0.1, to: 0.9, points: None, every };
    let shapes = [Shape::Up, Shape::Down, Shape::Swell, Shape::Dip, Shape::Steps];
    let mut moved: Vec<Block> = shapes
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let mut block = block(0, "ocean-swell", 0.0, 1.0);
            block.look.moves.insert("brightness".into(), shape(*s, (i % 2 == 1).then_some(4.0)));
            block
        })
        .collect();
    let mut own = block(0, "solid", 0.0, 1.0);
    let points = [(0.0, 0.0), (0.2, 1.0), (1.0, 0.3)].map(|(at, value)| Point { at, value }).to_vec();
    let own_shape = Move::Shape { shape: Shape::Own, from: 0.0, to: 1.0, points: Some(points), every: None };
    own.look.moves.insert("brightness".into(), own_shape);
    moved.push(own);
    let mut faster = block(0, "comet", 0.0, 1.0);
    let speed = Move::Shape { shape: Shape::Up, from: 1.0, to: 4.0, points: None, every: None };
    faster.look.moves.insert("rate".into(), speed);
    moved.push(faster);
    push("moves", "left", row("Movement", 4.0, moved));

    let strobe = |rhythm: &str| {
        let mut show = show_of(
            "Strobe",
            6.0,
            vec![vec![set(colored(block(0, "strobe", 0.0, 6.0), WHITE), &[("rhythm", word(rhythm))])]],
        );
        show.flash_guard = true;
        show
    };
    let raster = |from: f64| (0..25).map(|i| from + (i as f64 * 0.04 * 1000.0).round() / 1000.0).collect::<Vec<_>>();
    push("guard", "left", (strobe("x.x.x.x.x.x.x.x."), raster(2.0)));

    let mut heard = Vec::new();
    for id in ["equaliser", "loudness-column", "applause", "storm", "kick-rings"] {
        heard.push(block(0, id, 0.0, 1.0));
    }
    let on_bass = &[("starts", word("bass"))];
    heard.push(set(block(0, "kick", 0.0, 1.0), on_bass));
    let (silent, times) = row("Without music", 2.0, heard);
    let mut loud = silent.clone();
    loud.title = "With music".into();
    loud.music = Some(music());
    push("music", "left", (loud, times.clone()));
    push("no-music", "left", (silent, times));
    shows
}

fn sticks_of(name: &str) -> Sticks {
    match name {
        "left" => Sticks::Left,
        "right" => Sticks::Right,
        _ => Sticks::Both,
    }
}

fn draw(show: &Show, sticks: &str, times: &[f64]) -> Vec<Expected> {
    let mut player = Player::new(show, sticks_of(sticks), Guard::AsShow);
    let mut draw = |t: f64| {
        let frame = player.frame(t);
        let light = |stick: &StickFrame| stick.iter().flatten().map(|v| (v * 1e6).round() / 1e6).collect();
        Expected {
            t,
            left: (sticks != "right").then(|| light(&frame.left)),
            right: (sticks != "left").then(|| light(&frame.right)),
        }
    };
    times.iter().map(|t| draw(*t)).collect()
}

fn write(name: &str, show: &Show, sticks: &str, samples: Vec<Expected>) {
    fs::write(folder().join(format!("{name}.lightshow.json")), write_show(show)).unwrap();
    let expect = Expect { sticks: sticks.into(), samples };
    let text = serde_json::to_string(&expect).unwrap().replace("{\"t\"", "\n{\"t\"");
    fs::write(folder().join(format!("{name}.expect.json")), text + "\n").unwrap();
}

#[test]
fn pictures_are_as_expected() {
    if std::env::var_os("FREEZE").is_some() {
        for case in by_hand() {
            write(case.name, &case.show, case.sticks, case.samples);
        }
        for (name, show, sticks, times) in frozen() {
            let samples = draw(&show, sticks, &times);
            write(name, &show, sticks, samples);
        }
    }
    let mut seen = 0;
    for file in fs::read_dir(folder()).unwrap() {
        let path = file.unwrap().path();
        let Some(name) = path.file_name().unwrap().to_str().unwrap().strip_suffix(".expect.json") else { continue };
        let expect: Expect = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        let text = fs::read_to_string(folder().join(format!("{name}.lightshow.json"))).unwrap();
        let read = read_show(&text).unwrap();
        assert_eq!(read.notes, vec![], "{name}");
        assert_eq!(write_show(&read.show), text, "{name} does not come back as the same text");
        let mut player = Player::new(&read.show, sticks_of(&expect.sticks), Guard::AsShow);
        for sample in expect.samples {
            let frame = player.frame(sample.t);
            for (stick, drawn, expected) in [("left", frame.left, sample.left), ("right", frame.right, sample.right)] {
                for (i, light) in expected.iter().flatten().enumerate() {
                    let got = drawn[i / 3][i % 3];
                    let t = sample.t;
                    assert!((got - light).abs() < 1e-5, "{name} at {t} s, {stick} LED {}: {got}, not {light}", i / 3);
                }
            }
        }
        seen += 1;
    }
    assert_eq!(seen, by_hand().len() + frozen().len());
}

#[derive(Deserialize)]
struct Levels {
    greys: Vec<u8>,
    colors: BTreeMap<String, [u8; 3]>,
}

#[test]
fn colours_have_the_levels_of_the_host_tool() {
    let rule: Levels = serde_json::from_str(&fs::read_to_string(folder().join("levels.json")).unwrap()).unwrap();
    assert_eq!(rule.greys.len(), 256);
    let greys =
        rule.greys.iter().enumerate().map(|(byte, level)| (format!("#{byte:02x}{byte:02x}{byte:02x}"), [*level; 3]));
    for (color, levels) in greys.chain(rule.colors) {
        let mut solid = colored(block(0, "solid", 0.0, 4.0), &color);
        solid.look.controls.insert("brightness".into(), number(1.0));
        let frame = Player::new(&show_of("Levels", 4.0, vec![vec![solid]]), Sticks::Left, Guard::AsShow).frame(1.0);
        assert_eq!(frame.left[0].map(light_to_level), levels, "{color}");
    }
}

/// 0.5 turns a second, no trail: at 0 s the head is between LEDs 12 and 13, half a turn later between 16 and 17.
#[test]
fn a_comet_is_where_it_should_be() {
    let mut player = Player::new(&show_of("Turn", 8.0, vec![vec![comet()]]), Sticks::Left, Guard::AsShow);
    for (t, a, b) in [(0.0, 12, 13), (1.0, 16, 17), (2.0, 12, 13), (3.0, 16, 17), (0.5, 14, 15), (1.5, 18, 19)] {
        let frame = player.frame(t).left;
        assert!((frame[a][0] - frame[b][0]).abs() < 1e-4, "at {t}");
        assert!(frame[a][0] > 0.2, "at {t}");
        let total: f32 = frame.iter().map(|rgb| rgb[0]).sum();
        assert!((total - frame[a][0] - frame[b][0]).abs() < 0.2 * total, "at {t}");
    }
}

/// The light of a moving head stays the same between two LEDs, or it would flicker on its way.
#[test]
fn a_head_moves_without_flicker() {
    let mut player = Player::new(&show_of("Turn", 8.0, vec![vec![comet()]]), Sticks::Left, Guard::AsShow);
    let totals: Vec<f32> =
        (0..200).map(|i| player.frame(i as f64 * 0.01).left.iter().map(|rgb| rgb[0]).sum()).collect();
    let (low, high) = totals.iter().fold((f32::MAX, 0f32), |(low, high), v| (low.min(*v), high.max(*v)));
    assert!(high / low < 1.05, "{low} to {high}");
}

#[test]
fn beats_follow_the_anchors() {
    let anchors = [(0.0, 0.0), (10.0, 20.0), (20.0, 50.0)].map(|(at, beat)| Anchor { at, beat }).to_vec();
    let grid = Grid { anchors, bpm: 150.0, beats_per_bar: 4 };
    for (at, beat) in [(5.0, 10.0), (15.0, 35.0), (21.0, 53.0), (-1.0, -2.0)] {
        assert!((grid.beat_at(at) - beat).abs() < 1e-9);
        assert!((grid.time_of_beat(beat) - at).abs() < 1e-9);
    }
    assert_eq!(grid.beat_in_bar(6.5), 2);
}

/// Damaged on purpose. The notes are for the user, so their text is part of the test.
#[test]
fn small_damage_is_put_right() {
    let text = fs::read_to_string(folder().join("repair.lightshow.json")).unwrap();
    let read = read_show(&text).unwrap();
    let notes: BTreeMap<_, _> = read.notes.iter().map(|n| (n.path.as_str(), n.text.as_str())).collect();
    let expected = BTreeMap::from([
        ("brightness", "3 was out of range and is now 1"),
        ("posterAt", "was missing"),
        ("sparkles", "is not known and was left out"),
        ("theme", "was out of order"),
        ("tracks[0].blocks[0].look.colors.stops[0].color", "\"green\" is not a colour like #55e600, so it is white"),
        ("tracks[0].blocks[0].look.controls.shine", "is not known and was left out"),
        ("tracks[0].blocks[0].look.controls.softness", "7 was out of range and is now 1"),
        ("tracks[0].blocks[0].target.leds", "held lights that do not exist or twice the same"),
        ("tracks[0].blocks[1].id", "was used twice or not valid, and is new"),
        ("tracks[0].blocks[1].look.kind", "\"hologram\" is from a newer version and stays dark"),
        ("tracks[0].blocks[1].blend", "\"multiply\" is not known"),
    ]);
    assert_eq!(notes, expected);
    assert_eq!(read.notes.len(), expected.len());
    let again = read_show(&write_show(&read.show)).unwrap();
    assert_eq!(again.show, read.show);
    let left: Vec<_> = again.notes.iter().map(|n| n.path.as_str()).collect();
    assert_eq!(left, ["tracks[0].blocks[1].look.kind"]);
}
