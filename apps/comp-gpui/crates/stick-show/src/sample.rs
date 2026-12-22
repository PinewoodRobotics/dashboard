use alloc::borrow::ToOwned;
use alloc::format;
use alloc::vec::Vec;

use crate::catalog::{PresetInfo, catalog};
use crate::layout::layout;
use crate::media::Screens;
use crate::model::*;

/// An empty show at 120 beats a minute: a start for an editor, and for tests.
pub fn empty_show(length: Seconds) -> Show {
    Show {
        format: "flightstick-show".to_owned(),
        version: 2,
        id: "00000000-0000-4000-8000-000000000000".to_owned(),
        title: "Untitled show".to_owned(),
        length,
        layout: layout().id.clone(),
        brightness: 1.0,
        flash_guard: true,
        link: Link::Match,
        theme: catalog().palettes[0].stops.clone(),
        grid: Grid { anchors: alloc::vec![Anchor { at: 0.0, beat: 0.0 }], bpm: 120.0, beats_per_bar: 4 },
        music: None,
        tracks: alloc::vec![Track {
            id: "base0000".to_owned(),
            name: "Base".to_owned(),
            muted: false,
            solo: false,
            blocks: Vec::new(),
        }],
        screens: Screens::default(),
        displays: Vec::new(),
        media: Vec::new(),
        poster_at: 0.0,
    }
}

pub fn preset(id: &str) -> Option<&'static PresetInfo> {
    catalog().presets.iter().find(|p| p.id == id)
}

/// A preset as a block.
pub fn block_of(preset: &PresetInfo, id: &str, start: Seconds, end: Seconds) -> Block {
    Block {
        id: id.to_owned(),
        start,
        end,
        look: preset.look.clone(),
        look_right: None,
        on: On::Both,
        link: preset.link,
        target: preset.target.clone(),
        blend: preset.blend,
        fade_in: 0.0,
        fade_out: 0.0,
        snapped: true,
        auto: false,
    }
}

/// Eight seconds with the first two presets, one after the other.
pub fn sample_show() -> Show {
    let mut show = empty_show(8.0);
    for (i, preset) in catalog().presets.iter().take(2).enumerate() {
        let start = i as f64 * 4.0;
        show.tracks[0].blocks.push(block_of(preset, &format!("sample0{i}"), start, start + 4.0));
    }
    show
}
