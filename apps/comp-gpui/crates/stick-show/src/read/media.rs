//! Reads the screens, the displays and the files of a show, and the manifest of a package.

use super::*;
use crate::clip::Clip;
use crate::media::*;

const PACKAGE: &str = "flightstick-package";
const PACKAGE_VERSION: u32 = 1;
const MAX_SCREEN_TRACKS: usize = 4;
const MAX_CLIPS: usize = 256;
const MAX_SCENES: usize = 128;
const MAX_IMAGES: usize = 256;
const MAX_MEDIA: usize = 512;
const MAX_ITEMS: usize = 32;
const MAX_MOTIONS: usize = 4;
const MAX_CONTROLS: usize = 64;
const MAX_PATH: usize = 240;
const LONGEST_SOURCE: f64 = 18_000_000.0;
/// The largest whole number that JavaScript holds exactly.
const MAX_SIZE: f64 = 9_007_199_254_740_991.0;

/// Version 1 knew only lights.
pub(super) fn add_media(file: &mut Map<String, Json>) {
    file.insert(
        "screens".to_owned(),
        serde_json::json!({ "fpsCap": null, "tracks": [], "clips": [], "scenes": [], "images": [] }),
    );
    file.insert("displays".to_owned(), Json::Array(Vec::new()));
    file.insert("media".to_owned(), Json::Array(Vec::new()));
}

/// Reads each entry of a list. A list that is not there is empty, one that is too long is cut.
fn each<'a, T>(
    at: &mut Object<'a>,
    key: &'static str,
    most: usize,
    notes: &mut Notes,
    mut read: impl FnMut(Object<'a>, &mut Notes) -> Read<Option<T>>,
) -> Read<Vec<T>> {
    if at.get(key).is_none() {
        at.missing(key, notes);
        return Ok(Vec::new());
    }
    let list = at.list(key)?;
    let path = at.at(key);
    if list.len() > most {
        notes.add(path.as_str(), format!("{most} is the most, the others were left out"));
    }
    let mut out = Vec::new();
    for (i, json) in list.iter().take(most).enumerate() {
        out.extend(read(Object::new(json, format!("{path}[{i}]"))?, notes)?);
    }
    Ok(out)
}

pub(super) fn media(at: &mut Object, ids: &mut Ids, notes: &mut Notes) -> Read<Vec<MediaFile>> {
    each(at, "media", MAX_MEDIA, notes, |mut at, notes| {
        let id = ids.read(&mut at, notes)?;
        let Some(kind) = at.optional_choice("kind", notes)? else {
            notes.add(at.path, "is of no known kind and was left out");
            return Ok(None);
        };
        let file = MediaFile {
            id,
            kind,
            name: file_name(&mut at, "name")?,
            size: at.number("size", 0.0, 0.0, MAX_SIZE, notes)? as u64,
            sha256: sha256(&mut at, notes)?,
            video: video_info(&mut at, notes)?,
        };
        at.finish(notes);
        Ok(Some(file))
    })
}

pub(super) fn screens(
    at: &mut Object,
    media: &[MediaFile],
    room: &mut usize,
    ids: &mut Ids,
    notes: &mut Notes,
) -> Read<Screens> {
    let Some(json) = at.optional("screens") else {
        at.missing("screens", notes);
        return Ok(Screens::default());
    };
    let mut at = Object::new(json, at.at("screens"))?;
    let fps_cap = at.optional_number("fpsCap", 1.0, 60.0, notes)?;
    let images = each(&mut at, "images", MAX_IMAGES, notes, |at, notes| image(at, media, ids, notes))?;
    let scenes = each(&mut at, "scenes", MAX_SCENES, notes, |at, notes| scene(at, &images, ids, notes).map(Some))?;
    let clips = each(&mut at, "clips", MAX_CLIPS, notes, |at, notes| clip(at, media, ids, notes).map(Some))?;
    let tracks = each(&mut at, "tracks", MAX_SCREEN_TRACKS, notes, |mut at, notes| {
        let id = ids.read(&mut at, notes)?;
        let name = at.text("name", "Screens", notes)?;
        let muted = at.toggle("muted", false, notes)?;
        let path = at.at("blocks");
        let mut blocks =
            each(&mut at, "blocks", *room, notes, |at, notes| screen_block(at, &clips, ids, notes).map(Some))?;
        *room -= blocks.len();
        one_at_a_time(&mut blocks, |block| (&mut block.start, &mut block.end), &path, notes);
        at.finish(notes);
        Ok(Some(ScreenTrack { id, name, muted, blocks }))
    })?;
    at.finish(notes);
    Ok(Screens { fps_cap, tracks, clips, scenes, images })
}

pub(super) fn display_tracks(
    at: &mut Object,
    media: &[MediaFile],
    room: &mut usize,
    ids: &mut Ids,
    notes: &mut Notes,
) -> Read<Vec<DisplayTrack>> {
    let mut seen: Vec<String> = Vec::new();
    each(at, "displays", MAX_MEDIA, notes, |mut at, notes| {
        let display = at.text("display", "", notes)?;
        if !displays().iter().any(|d| d.id == display) || seen.contains(&display) {
            notes.add(at.at("display"), format!("\"{display}\" is not known or there twice, and was left out"));
            return Ok(None);
        }
        seen.push(display.clone());
        let muted = at.toggle("muted", false, notes)?;
        let path = at.at("blocks");
        let mut blocks =
            each(&mut at, "blocks", *room, notes, |at, notes| video_block(at, media, ids, notes).map(Some))?;
        *room -= blocks.len();
        one_at_a_time(&mut blocks, |block| (&mut block.start, &mut block.end), &path, notes);
        at.finish(notes);
        Ok(Some(DisplayTrack { display, muted, blocks }))
    })
}

/// Sorts blocks by time. Where two overlap, the earlier one ends when the later one starts.
fn one_at_a_time<T>(
    blocks: &mut Vec<T>,
    mut span: impl FnMut(&mut T) -> (&mut f64, &mut f64),
    path: &str,
    notes: &mut Notes,
) {
    let mut sorted: Vec<(f64, T)> = blocks.drain(..).map(|mut block| (*span(&mut block).0, block)).collect();
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (start, block) in sorted {
        if let Some(before) = blocks.last_mut() {
            let (began, end) = span(before);
            if *end > start {
                notes.add(path, format!("two blocks overlapped at {start} s, so the first ends there"));
                *end = start;
                if start - *began < SHORTEST_BLOCK - 1e-9 {
                    blocks.pop();
                }
            }
        }
        blocks.push(block);
    }
}

fn screen_block(mut at: Object, clips: &[ScreenClip], ids: &mut Ids, notes: &mut Notes) -> Read<ScreenBlock> {
    let known = |id: &str| clips.iter().any(|clip| clip.id == id);
    let id = ids.read(&mut at, notes)?;
    let (start, end) = span(&mut at, notes)?;
    let (from, to) = part(&mut at, notes)?;
    let block = ScreenBlock {
        id,
        start,
        end,
        on: at.choice("on", On::Both, notes)?,
        clip: reference(&mut at, "clip", known, notes)?.unwrap_or_default(),
        clip_right: reference(&mut at, "clipRight", known, notes)?,
        from,
        to,
        after: at.choice("after", After::Loop, notes)?,
        from_right: at.optional_number("fromRight", 0.0, LONGEST_SOURCE, notes)?.map(|v| round_to(v, MILLISECOND)),
        after_right: at.optional_choice("afterRight", notes)?,
        snapped: at.toggle("snapped", true, notes)?,
        auto: at.toggle("auto", false, notes)?,
    };
    at.finish(notes);
    Ok(block)
}

fn video_block(mut at: Object, media: &[MediaFile], ids: &mut Ids, notes: &mut Notes) -> Read<VideoBlock> {
    let known = |id: &str| media.iter().any(|file| file.id == id && file.kind == MediaKind::Video);
    let id = ids.read(&mut at, notes)?;
    let (start, end) = span(&mut at, notes)?;
    let longest = end - start + MILLISECOND;
    let (from, to) = part(&mut at, notes)?;
    let focus = match at.optional("focus") {
        None => {
            at.missing("focus", notes);
            Focus { x: 0.5, y: 0.5 }
        }
        Some(json) => {
            let mut at = Object::new(json, at.at("focus"))?;
            let focus = Focus { x: at.number("x", 0.5, 0.0, 1.0, notes)?, y: at.number("y", 0.5, 0.0, 1.0, notes)? };
            at.finish(notes);
            focus
        }
    };
    let block = VideoBlock {
        id,
        start,
        end,
        media: reference(&mut at, "media", known, notes)?.unwrap_or_default(),
        from,
        to,
        after: at.choice("after", After::Stop, notes)?,
        volume: at.number("volume", 0.0, 0.0, 1.0, notes)?,
        fit: at.choice("fit", VideoFit::Whole, notes)?,
        focus,
        fade_in: at.seconds("fadeIn", 0.0, 0.0, longest, notes)?,
        fade_out: at.seconds("fadeOut", 0.0, 0.0, longest, notes)?,
        snapped: at.toggle("snapped", true, notes)?,
    };
    at.finish(notes);
    Ok(block)
}

/// The part of a clip or video that plays.
fn part(at: &mut Object, notes: &mut Notes) -> Read<(f64, Option<f64>)> {
    let from = at.seconds("from", 0.0, 0.0, LONGEST_SOURCE, notes)?;
    let to = at.optional_number("to", from + MILLISECOND, LONGEST_SOURCE + MILLISECOND, notes)?;
    Ok((from, to.map(|to| round_to(to, MILLISECOND))))
}

/// An id that points elsewhere in the show. One that points nowhere stays, so that nothing is lost on saving.
fn reference(at: &mut Object, key: &'static str, known: impl Fn(&str) -> bool, notes: &mut Notes) -> Read<Option<Id>> {
    match at.optional(key) {
        None => Ok(None),
        Some(Json::String(id)) => {
            if !known(id) {
                notes.add(at.at(key), "points to something that is not in this show");
            }
            Ok(Some(id.clone()))
        }
        Some(_) => should_be(&at.at(key), "text"),
    }
}

fn clip(mut at: Object, media: &[MediaFile], ids: &mut Ids, notes: &mut Notes) -> Read<ScreenClip> {
    let id = ids.read(&mut at, notes)?;
    let name = at.text("name", "Clip", notes)?;
    let mut data = base64_text(&mut at, "data")?;
    if Clip::from_base64(&data).is_err() {
        notes.add(at.at("data"), "could not be read, so the menu of the stick shows");
        data.clear();
    }
    let fps_cap = at.optional_number("fpsCap", 1.0, 60.0, notes)?;
    let made = match at.optional("made") {
        None => None,
        Some(json) => made(Object::new(json, at.at("made"))?, media, notes)?,
    };
    at.finish(notes);
    Ok(ScreenClip { id, name, data, fps_cap, made })
}

fn made(mut at: Object, media: &[MediaFile], notes: &mut Notes) -> Read<Option<Made>> {
    let open = |json: Option<&Json>| json.cloned().unwrap_or_default();
    let made = match at.text("by", "", notes)?.as_str() {
        "file" => Made::File {
            name: file_name(&mut at, "name")?,
            media: reference(&mut at, "media", |id| media.iter().any(|file| file.id == id), notes)?,
            from: at.seconds("from", 0.0, 0.0, LONGEST_SOURCE, notes)?,
            options: open(at.get("options")),
        },
        "built-in" => Made::BuiltIn {
            clip: open(at.get("clip")),
            fps: at.number("fps", 15.0, 0.001, 60.0, notes)?,
            looped: at.toggle("loop", true, notes)?,
        },
        "scene" => Made::Scene {
            scene: at.text("scene", "", notes)?,
            side: at.choice("side", SceneSide::Both, notes)?,
            at: at.seconds("at", 0.0, 0.0, 1800.0, notes)?,
            key: at.text("key", "", notes)?,
        },
        _ => {
            notes.add(at.at("by"), "is not known, so the clip plays but cannot be made again");
            return Ok(None);
        }
    };
    at.finish(notes);
    Ok(Some(made))
}

fn scene(mut at: Object, images: &[ScreenImage], ids: &mut Ids, notes: &mut Notes) -> Read<Scene> {
    let id = ids.read(&mut at, notes)?;
    let seconds = at.seconds("seconds", 4.0, 0.1, 300.0, notes)?;
    let mut items = Ids::default();
    let scene = Scene {
        id,
        name: at.text("name", "Scene", notes)?,
        seconds,
        fps: at.number("fps", 15.0, 1.0, 30.0, notes)?,
        stage: at.choice("stage", SceneStage::Same, notes)?,
        invert: at.toggle("invert", false, notes)?,
        items: each(&mut at, "items", MAX_ITEMS, notes, |at, notes| {
            item(at, images, seconds, &mut items, notes).map(Some)
        })?,
        seed: at.number("seed", 1.0, 0.0, u32::MAX as f64, notes)? as u32,
    };
    at.finish(notes);
    Ok(scene)
}

fn item(mut at: Object, images: &[ScreenImage], seconds: f64, ids: &mut Ids, notes: &mut Notes) -> Read<SceneItem> {
    let id = ids.read(&mut at, notes)?;
    let start = at.seconds("start", 0.0, 0.0, seconds, notes)?;
    let item = SceneItem {
        id,
        kind: at.text("kind", "image", notes)?,
        on: at.choice("on", On::Both, notes)?,
        image: reference(&mut at, "image", |id| images.iter().any(|image| image.id == id), notes)?,
        x: at.number("x", 64.0, -1024.0, 1024.0, notes)?,
        y: at.number("y", 32.0, -1024.0, 1024.0, notes)?,
        scale: at.number("scale", 1.0, 0.05, 32.0, notes)?,
        turn: at.number("turn", 0.0, -360.0, 360.0, notes)?,
        paint: at.choice("paint", ScenePaint::Cover, notes)?,
        start,
        end: at.optional_number("end", start, 300.0, notes)?.map(|end| round_to(end, MILLISECOND)),
        controls: controls(&mut at, notes)?,
        motions: each(&mut at, "motions", MAX_MOTIONS, notes, |mut at, notes| {
            let motion = Motion { kind: at.text("kind", "", notes)?, controls: controls(&mut at, notes)? };
            at.finish(notes);
            Ok(Some(motion))
        })?,
    };
    at.finish(notes);
    Ok(item)
}

/// Settings that only the editor knows. They are kept as they are.
fn controls(at: &mut Object, notes: &mut Notes) -> Read<BTreeMap<String, Value>> {
    let Some(json) = at.optional("controls") else {
        at.missing("controls", notes);
        return Ok(BTreeMap::new());
    };
    let object = Object::new(json, at.at("controls"))?;
    if object.map.len() > MAX_CONTROLS {
        notes.add(object.path.as_str(), format!("{MAX_CONTROLS} is the most, the others were left out"));
    }
    let mut controls = BTreeMap::new();
    for (id, json) in object.map.iter().take(MAX_CONTROLS) {
        match serde::Deserialize::deserialize(json) {
            Ok(value) => _ = controls.insert(id.clone(), value),
            Err(_) => return should_be(&object.at(id), "a number, a text, or true or false"),
        }
    }
    Ok(controls)
}

fn image(mut at: Object, media: &[MediaFile], ids: &mut Ids, notes: &mut Notes) -> Read<Option<ScreenImage>> {
    let id = ids.read(&mut at, notes)?;
    let known = |id: &str| media.iter().any(|file| file.id == id && file.kind == MediaKind::Image);
    let image = ScreenImage {
        id,
        name: at.text("name", "Image", notes)?,
        media: reference(&mut at, "media", known, notes)?,
        width: at.number("width", 1.0, 1.0, 256.0, notes)? as u32,
        height: at.number("height", 1.0, 1.0, 256.0, notes)? as u32,
        light: base64_text(&mut at, "light")?,
        cover: match at.optional("cover") {
            Some(_) => Some(base64_text(&mut at, "cover")?),
            None => None,
        },
        controls: controls(&mut at, notes)?,
    };
    let size = (image.width.div_ceil(8) * image.height) as usize;
    let fits = |text: &String| decode_base64(text).is_some_and(|bytes| bytes.len() == size);
    if !fits(&image.light) || !image.cover.as_ref().is_none_or(fits) {
        notes.add(at.path, "is damaged and was left out");
        return Ok(None);
    }
    at.finish(notes);
    Ok(Some(image))
}

fn base64_text(at: &mut Object, key: &'static str) -> Read<String> {
    match at.need(key)?.as_str() {
        Some(text) => Ok(text.to_owned()),
        None => should_be(&at.at(key), "text"),
    }
}

fn sha256(at: &mut Object, notes: &mut Notes) -> Read<String> {
    let text = at.text("sha256", "", notes)?.to_ascii_lowercase();
    if text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Ok(text);
    }
    notes.add(at.at("sha256"), "is not a SHA-256, so the file cannot be found or checked");
    Ok(String::new())
}

fn video_info(at: &mut Object, notes: &mut Notes) -> Read<Option<VideoInfo>> {
    let Some(json) = at.optional("video") else { return Ok(None) };
    let mut at = Object::new(json, at.at("video"))?;
    let words = |at: &mut Object, key: &'static str, notes: &mut Notes| -> Read<Option<String>> {
        if at.optional(key).is_none() { Ok(None) } else { at.text(key, "", notes).map(Some) }
    };
    let info = VideoInfo {
        codec: at.text("codec", "", notes)?.to_ascii_lowercase(),
        profile: words(&mut at, "profile", notes)?,
        width: at.number("width", 0.0, 0.0, 65_535.0, notes)? as u32,
        height: at.number("height", 0.0, 0.0, 65_535.0, notes)? as u32,
        fps: at.optional_number("fps", 0.0, 1000.0, notes)?,
        constant_fps: match at.optional("constantFps") {
            Some(_) => Some(at.toggle("constantFps", false, notes)?),
            None => None,
        },
        bit_depth: at.optional_number("bitDepth", 1.0, 32.0, notes)?.map(|depth| depth as u32),
        chroma: words(&mut at, "chroma", notes)?,
        bitrate: at.optional_number("bitrate", 0.0, 1e11, notes)?,
        duration: at.seconds("duration", 0.0, 0.0, LONGEST_SOURCE, notes)?,
        sound: at.toggle("sound", false, notes)?,
    };
    at.finish(notes);
    Ok(Some(info))
}

#[derive(Clone, Debug)]
pub struct ReadManifest {
    pub manifest: Manifest,
    pub notes: Vec<Note>,
}

/// `manifest.json` of a package. Files with a path that could leave the package are left out.
pub fn read_manifest(text: &str) -> Read<ReadManifest> {
    let json = open(text, PACKAGE, "light show package", PACKAGE_VERSION, &[])?;
    let mut notes = Notes::default();
    let mut at = Object::new(&json, String::new())?;
    at.skip(&["format", "version"]);
    let mut seen: BTreeMap<String, ()> = BTreeMap::new();
    let files = each(&mut at, "files", MAX_MEDIA + 2, &mut notes, |mut at, notes| {
        let path = match at.need("path")?.as_str() {
            Some(path) => path.to_owned(),
            None => return should_be(&at.at("path"), "text"),
        };
        if !is_safe_path(&path) || seen.insert(path.to_lowercase(), ()).is_some() {
            notes.add(at.at("path"), "is not allowed or there twice, so the file was left out");
            return Ok(None);
        }
        let Some(role) = at.optional_choice("role", notes)? else { return Ok(None) };
        let file = PackageFile {
            path,
            role,
            media: reference(&mut at, "media", |_| true, notes)?,
            size: at.number("size", 0.0, 0.0, MAX_SIZE, notes)? as u64,
            sha256: sha256(&mut at, notes)?,
            video: video_info(&mut at, notes)?,
        };
        at.finish(notes);
        Ok(Some(file))
    })?;
    at.finish(&mut notes);
    let manifest = Manifest { format: PACKAGE.to_owned(), version: PACKAGE_VERSION, files };
    Ok(ReadManifest { manifest, notes: notes.0 })
}

pub fn write_manifest(manifest: &Manifest) -> String {
    json::pretty(manifest)
}

/// Whether a path in a package stays inside it and works on every system.
pub fn is_safe_path(path: &str) -> bool {
    let is_plain = |c: char| !c.is_control() && !"<>:\"\\|?*".contains(c);
    path.len() <= MAX_PATH
        && path.chars().all(is_plain)
        && path.split('/').all(|part| !part.is_empty() && !part.ends_with(['.', ' ']))
}
