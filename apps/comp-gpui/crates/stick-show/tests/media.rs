//! Screens, displays, files and packages: reading, writing, moving up from version 1.

use std::fs;
use std::path::PathBuf;

use stick_show::*;

fn conformance(name: &str) -> String {
    fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("conformance").join(name)).unwrap()
}

fn media_show() -> serde_json::Value {
    serde_json::from_str(&conformance("media.lightshow.json")).unwrap()
}

fn notes_of(show: &serde_json::Value) -> Vec<(String, String)> {
    let read = read_show(&show.to_string()).unwrap();
    assert_eq!(read_show(&write_show(&read.show)).unwrap().show, read.show);
    read.notes.into_iter().map(|note| (note.path, note.text)).collect()
}

#[test]
fn a_show_with_everything_comes_back_as_the_same_text() {
    let text = conformance("media.lightshow.json");
    let read = read_show(&text).unwrap();
    assert_eq!(read.notes, vec![]);
    assert_eq!(write_show(&read.show), text);
    assert_eq!(read.show.screens.clips.len(), 2);
    assert_eq!(read.show.displays.len(), displays().len());
}

#[test]
fn version_1_moves_up_without_a_note() {
    let mut old = serde_json::to_value(sample_show()).unwrap();
    let file = old.as_object_mut().unwrap();
    for key in ["screens", "displays", "media"] {
        file.remove(key);
    }
    file["version"] = 1.into();
    let read = read_show(&old.to_string()).unwrap();
    assert_eq!(read.notes, vec![]);
    assert_eq!(read.show, sample_show());
}

#[test]
fn broken_references_stay_and_are_noted() {
    let mut show = media_show();
    show["screens"]["clips"].as_array_mut().unwrap().remove(1);
    show["media"].as_array_mut().unwrap().remove(1);
    let paths: Vec<_> = notes_of(&show).into_iter().map(|note| note.0).collect();
    assert_eq!(
        paths,
        [
            "screens.tracks[0].blocks[1].clipRight",
            "screens.tracks[1].blocks[0].clip",
            "displays[1].blocks[0].media",
            "displays[1].blocks[1].media",
        ]
    );
}

#[test]
fn small_damage_is_put_right() {
    let mut show = media_show();
    show["screens"]["clips"][0]["data"] = "AAAA".into();
    show["screens"]["images"][0]["height"] = 9.into();
    show["screens"]["tracks"][0]["blocks"][1]["start"] = 5.into();
    show["displays"][0]["blocks"][0]["volume"] = 4.into();
    show["displays"][2]["display"] = "touch_main".into();
    show["media"][0]["sha256"] = "no".into();
    let notes = notes_of(&show);
    let paths: Vec<_> = notes.iter().map(|note| note.0.as_str()).collect();
    assert_eq!(
        paths,
        [
            "media[0].sha256",
            "screens.images[0]",
            "screens.scenes[0].items[0].image",
            "screens.clips[0].data",
            "screens.tracks[0].blocks",
            "displays[0].blocks[0].volume",
            "displays[2].display",
        ]
    );
    let read = read_show(&show.to_string()).unwrap().show;
    assert_eq!(read.screens.tracks[0].blocks[0].end, 5.0);
    assert_eq!(read.screens.clips[0].data, "");
}

#[test]
fn two_blocks_at_the_same_time_become_one() {
    let mut show = media_show();
    show["displays"][1]["blocks"][1]["start"] = 0.into();
    let read = read_show(&show.to_string()).unwrap().show;
    assert_eq!(read.displays[1].blocks.len(), 1);
    assert_eq!(read.displays[1].blocks[0].id, "videob02");
}

#[test]
fn a_part_that_starts_at_the_limit_is_still_a_part() {
    let mut show = media_show();
    show["displays"][0]["blocks"][0]["from"] = 1e308.into();
    notes_of(&show);
    let read = read_show(&show.to_string()).unwrap().show;
    let block = &read.displays[0].blocks[0];
    assert!(block.to.unwrap() > block.from);
}

#[test]
fn a_path_never_gets_in() {
    let mut show = media_show();
    show["media"][0]["name"] = "../Tunnel.mp4".into();
    let error = read_show(&show.to_string()).unwrap_err();
    assert_eq!(error.0, "media[0].name should be a file name without folders");

    for path in ["show.json", "videos/Rain (2).mp4", "audio/M\u{e9}lodie d\u{2019}\u{e9}t\u{e9}.mp3", "a..b/c"] {
        assert!(is_safe_path(path), "{path}");
    }
    for path in ["", "/etc/passwd", "../a", "a/../b", "a//b", "a/", "C:/a", "a\\b", "a/b.", "a\nb", "a/ "] {
        assert!(!is_safe_path(path), "{path}");
    }
}

#[test]
fn a_manifest_leaves_out_what_is_not_safe() {
    let file = |path: &str| {
        let sha256 = "a".repeat(64);
        serde_json::json!({ "path": path, "role": "video", "media": "mediavid", "size": 5e9, "sha256": sha256, "video": null })
    };
    let manifest = |files: Vec<serde_json::Value>| {
        serde_json::json!({ "format": "flightstick-package", "version": 1, "files": files }).to_string()
    };
    let read = read_manifest(&manifest(vec![file("videos/A.mp4"), file("../A.mp4"), file("videos/a.MP4")])).unwrap();
    assert_eq!(read.notes.len(), 2);
    assert_eq!(read.manifest.files.len(), 1);
    assert_eq!(read.manifest.files[0].size, 5_000_000_000);
    assert_eq!(read_manifest(&write_manifest(&read.manifest)).unwrap().manifest, read.manifest);
}

#[test]
fn the_display_table_is_complete() {
    let sizes: Vec<_> = displays().iter().map(|d| (d.id.as_str(), d.width, d.height)).collect();
    assert_eq!(sizes, [("touch_main", 1920, 1080), ("touch_side", 720, 1920), ("laptop", 1920, 1200)]);
}
