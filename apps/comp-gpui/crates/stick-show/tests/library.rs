use stick_show::*;

fn show_of(id: &str, seconds: f64) -> Show {
    let mut show = empty_show(seconds);
    show.tracks[0].blocks = vec![block_of(preset(id).unwrap(), "aaaaaaaa", 0.0, seconds)];
    show
}

fn brightest(frame: &Frame) -> f32 {
    frame.left.iter().chain(&frame.right).flatten().fold(0.0, |top, v| top.max(*v))
}

/// The library is what a user meets first: every preset has to read back clean and be worth looking at.
#[test]
fn every_preset_is_valid_and_lit() {
    assert_eq!(catalog().presets.len(), 63);
    for preset in &catalog().presets {
        let read = read_show(&write_show(&show_of(&preset.id, 16.0))).unwrap();
        assert_eq!(read.notes, vec![], "{}", preset.id);
        assert!(preset.main.len() <= 6, "{}", preset.id);
        let kind = catalog().kinds.iter().find(|k| k.kind == preset.look.kind).unwrap();
        for id in preset.main.iter().filter(|id| !["colors", "rate"].contains(&id.as_str())) {
            assert!(kind.controls.iter().any(|c| c.id == *id), "{} has no control {id}", preset.id);
        }
        if preset.id == "my-picture" {
            continue;
        }
        let mut player = Player::new(&read.show, Sticks::Both, Guard::On);
        let mut dark: f64 = 0.0;
        let until = if preset.pad == PadMode::Hit { preset.length * 0.5 } else { 16.0 };
        let mut at = 0.0;
        while at < until {
            let frame = player.frame(at);
            assert!(frame.left.iter().chain(&frame.right).flatten().all(|v| (0.0..=1.0).contains(v)), "{}", preset.id);
            dark = if brightest(&frame) < 0.02 { dark + 0.02 } else { 0.0 };
            assert!(dark <= 1.0, "{} is dark at {at}", preset.id);
            at += 0.02;
        }
    }
}

#[test]
fn moments_read_back_clean() {
    for moment in &catalog().moments {
        let mut show = empty_show(20.0);
        for (i, block) in moment.blocks.iter().enumerate() {
            assert!(block.to <= moment.length);
            let mut made = block_of(&catalog().presets[0], &format!("moment{i:02}"), block.from / 2.0, block.to / 2.0);
            made.look = block.look.clone();
            made.fade_out = block.fade_out / 2.0;
            show.tracks[0].blocks = vec![made];
            assert_eq!(read_show(&write_show(&show)).unwrap().notes, vec![], "{}", moment.id);
        }
    }
}

/// How far apart two presets look, at their best alignment over a few cycles.
#[test]
fn presets_differ_from_each_other() {
    let films: Vec<_> = catalog()
        .presets
        .iter()
        .filter(|p| p.id != "my-picture")
        .map(|p| {
            let mut player = Player::new(&show_of(&p.id, 16.0), Sticks::Both, Guard::On);
            let frames: Vec<Frame> = (0..160).map(|i| player.frame(i as f64 * 0.05)).collect();
            (p.id.clone(), frames)
        })
        .collect();
    let distance = |a: &Frame, b: &Frame| -> f32 {
        let pairs = a.left.iter().flatten().zip(b.left.iter().flatten());
        pairs.map(|(a, b)| (a.sqrt() - b.sqrt()).powi(2)).sum::<f32>() / 72.0
    };
    let mut close = Vec::new();
    for (i, (a, film)) in films.iter().enumerate() {
        for (b, other) in &films[i + 1..] {
            let best = (0..40)
                .map(|shift| {
                    let pairs = film.iter().zip(&other[shift..]);
                    let n = 160 - shift;
                    pairs.map(|(a, b)| distance(a, b)).sum::<f32>() / n as f32
                })
                .fold(f32::MAX, f32::min);
            close.push((best.sqrt(), a.clone(), b.clone()));
        }
    }
    close.sort_by(|a, b| a.0.total_cmp(&b.0));
    println!("closest: {:#?}", &close[..12]);
    assert!(close[0].0 > 0.06, "{:?}", close[0]);
}

/// At 120 beats a minute the library runs as designed: only the strobe needs softening.
#[test]
fn the_guard_leaves_the_library_alone() {
    let softened = |preset: &&PresetInfo| {
        let mut player = Player::new(&show_of(&preset.id, 16.0), Sticks::Both, Guard::On);
        (0..160).any(|i| player.is_guarded(i as f64 * 0.1))
    };
    let softened: Vec<_> = catalog().presets.iter().filter(softened).map(|p| p.id.as_str()).collect();
    assert_eq!(softened, ["strobe"]);
}
