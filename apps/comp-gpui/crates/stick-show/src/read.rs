//! Reads show and pattern files: migrates, checks, and puts small things right.

use alloc::borrow::ToOwned;
use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::fmt;

use serde::de::DeserializeOwned;
use serde_json::{Map, Value as Json};

use crate::catalog::{ControlInfo, ControlInput, catalog};
use crate::color::parse_hex;
use crate::json;
use crate::layout::{LEDS, layout};
use crate::math::{hash, round_to};
use crate::media::Screens;
use crate::model::*;
use crate::sound::decode_base64;

mod media;
pub use media::{ReadManifest, is_safe_path, read_manifest, write_manifest};

const SHOW: &str = "flightstick-show";
const PATTERN: &str = "flightstick-pattern";
const SHOW_VERSION: u32 = 2;
const PATTERN_VERSION: u32 = 1;
const MAX_TEXT: usize = 32 * 1024 * 1024;
const MAX_TRACKS: usize = 8;
const MAX_BLOCKS: usize = 2000;
const MAX_NAME: usize = 80;
const MILLISECOND: f64 = 0.001;
const SHORTEST_BLOCK: f64 = 0.05;
/// Beats a second between two anchors.
const FASTEST_TEMPO: f64 = 20.0;

/// Something small that was put right.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Note {
    pub path: String,
    pub text: String,
}

/// The text is for the user.
#[derive(Clone, Debug, PartialEq)]
pub struct ReadError(pub String);

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl core::error::Error for ReadError {}

#[derive(Clone, Debug)]
pub struct ReadShow {
    pub show: Show,
    pub notes: Vec<Note>,
}

#[derive(Clone, Debug)]
pub struct ReadPattern {
    pub pattern: Pattern,
    pub notes: Vec<Note>,
}

type Read<T> = Result<T, ReadError>;

/// Takes a file from one version to the next.
type Migration = fn(&mut Map<String, Json>);
/// The first one is from version 1 to 2.
const SHOW_MIGRATIONS: &[Migration] = &[media::add_media];

fn open(text: &str, format: &str, what: &str, newest: u32, migrations: &[Migration]) -> Read<Json> {
    let wrong = || ReadError(format!("This is not a {what} file"));
    if text.len() > MAX_TEXT {
        return Err(ReadError(format!("This {what} is too large: 32 MB is the most")));
    }
    let mut json: Json = serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|_| wrong())?;
    let file = json.as_object_mut().ok_or_else(wrong)?;
    if file.get("format").and_then(Json::as_str) != Some(format) {
        return Err(wrong());
    }
    let version = file.get("version").and_then(Json::as_u64).filter(|v| *v > 0).ok_or_else(wrong)?;
    if version > newest as u64 {
        return Err(ReadError(format!("This {what} was made with a newer version of the light studio")));
    }
    for step in &migrations[version as usize - 1..] {
        step(file);
    }
    Ok(json)
}

pub fn read_show(text: &str) -> Read<ReadShow> {
    let json = open(text, SHOW, "light show", SHOW_VERSION, SHOW_MIGRATIONS)?;
    let mut notes = Notes::default();
    let show = show(&json, &mut notes)?;
    Ok(ReadShow { show, notes: notes.0 })
}

pub fn read_pattern(text: &str) -> Read<ReadPattern> {
    let json = open(text, PATTERN, "light pattern", PATTERN_VERSION, &[])?;
    let mut notes = Notes::default();
    let mut at = Object::new(&json, String::new())?;
    at.skip(&["format", "version"]);
    let pattern = Pattern {
        format: PATTERN.to_owned(),
        version: PATTERN_VERSION,
        look: look(at.need("look")?, "look".to_owned(), &mut notes)?,
        look_right: match at.optional("lookRight") {
            Some(json) => Some(look(json, "lookRight".to_owned(), &mut notes)?),
            None => None,
        },
        target: target(&mut at, &mut notes)?,
        link: at.optional_choice("link", &mut notes)?,
        blend: at.choice("blend", Blend::Over, &mut notes)?,
    };
    at.finish(&mut notes);
    Ok(ReadPattern { pattern, notes: notes.0 })
}

/// The text of a `.lightshow.json`. The same show always gives the same text.
pub fn write_show(show: &Show) -> String {
    json::pretty(show)
}

pub fn write_pattern(pattern: &Pattern) -> String {
    json::pretty(pattern)
}

#[derive(Default)]
struct Notes(Vec<Note>);

impl Notes {
    fn add(&mut self, path: impl Into<String>, text: impl Into<String>) {
        self.0.push(Note { path: path.into(), text: text.into() });
    }
}

struct Object<'a> {
    map: &'a Map<String, Json>,
    path: String,
    known: Vec<&'static str>,
}

fn join(path: &str, key: &str) -> String {
    if path.is_empty() { key.to_owned() } else { format!("{path}.{key}") }
}

fn should_be<T>(path: &str, what: &str) -> Read<T> {
    Err(ReadError(format!("{} should be {what}", if path.is_empty() { "The file" } else { path })))
}

impl<'a> Object<'a> {
    fn new(json: &'a Json, path: String) -> Read<Object<'a>> {
        match json.as_object() {
            Some(map) => Ok(Object { map, path, known: Vec::new() }),
            None => should_be(&path, "an object"),
        }
    }

    fn at(&self, key: &str) -> String {
        join(&self.path, key)
    }

    fn skip(&mut self, keys: &[&'static str]) {
        self.known.extend(keys);
    }

    fn get(&mut self, key: &'static str) -> Option<&'a Json> {
        self.known.push(key);
        self.map.get(key)
    }

    fn need(&mut self, key: &'static str) -> Read<&'a Json> {
        self.get(key).ok_or_else(|| ReadError(format!("{} is missing", self.at(key))))
    }

    fn optional(&mut self, key: &'static str) -> Option<&'a Json> {
        self.get(key).filter(|v| !v.is_null())
    }

    fn missing(&self, key: &str, notes: &mut Notes) {
        notes.add(self.at(key), "was missing");
    }

    fn need_number(&mut self, key: &'static str) -> Read<f64> {
        match self.need(key)?.as_f64() {
            Some(v) => Ok(v),
            None => should_be(&self.at(key), "a number"),
        }
    }

    fn number(&mut self, key: &'static str, default: f64, low: f64, high: f64, notes: &mut Notes) -> Read<f64> {
        if self.get(key).is_none() {
            self.missing(key, notes);
            return Ok(default);
        }
        let v = self.need_number(key)?;
        Ok(limited(v, low, high, || self.at(key), notes))
    }

    /// Null and missing are the same.
    fn optional_number(&mut self, key: &'static str, low: f64, high: f64, notes: &mut Notes) -> Read<Option<f64>> {
        match self.optional(key) {
            None => Ok(None),
            Some(_) => self.number(key, low, low, high, notes).map(Some),
        }
    }

    fn seconds(&mut self, key: &'static str, default: f64, low: f64, high: f64, notes: &mut Notes) -> Read<f64> {
        Ok(round_to(self.number(key, default, low, high, notes)?, MILLISECOND))
    }

    fn toggle(&mut self, key: &'static str, default: bool, notes: &mut Notes) -> Read<bool> {
        match self.get(key) {
            None => {
                self.missing(key, notes);
                Ok(default)
            }
            Some(Json::Bool(v)) => Ok(*v),
            Some(_) => should_be(&self.at(key), "true or false"),
        }
    }

    fn text(&mut self, key: &'static str, default: &str, notes: &mut Notes) -> Read<String> {
        match self.get(key) {
            None => {
                self.missing(key, notes);
                Ok(default.to_owned())
            }
            Some(Json::String(v)) if v.chars().count() > MAX_NAME => {
                notes.add(self.at(key), "was shortened to 80 characters");
                Ok(v.chars().take(MAX_NAME).collect())
            }
            Some(Json::String(v)) => Ok(v.clone()),
            Some(_) => should_be(&self.at(key), "text"),
        }
    }

    fn list(&mut self, key: &'static str) -> Read<&'a Vec<Json>> {
        match self.need(key)?.as_array() {
            Some(list) => Ok(list),
            None => should_be(&self.at(key), "a list"),
        }
    }

    fn optional_choice<T: DeserializeOwned>(&mut self, key: &'static str, notes: &mut Notes) -> Read<Option<T>> {
        let Some(json) = self.optional(key) else { return Ok(None) };
        if !json.is_string() {
            return should_be(&self.at(key), "text");
        }
        let value = T::deserialize(json).ok();
        if value.is_none() {
            notes.add(self.at(key), format!("{json} is not known"));
        }
        Ok(value)
    }

    fn choice<T: DeserializeOwned>(&mut self, key: &'static str, default: T, notes: &mut Notes) -> Read<T> {
        if self.optional(key).is_none() {
            self.missing(key, notes);
        }
        Ok(self.optional_choice(key, notes)?.unwrap_or(default))
    }

    fn finish(self, notes: &mut Notes) {
        for key in self.map.keys().filter(|key| !self.known.contains(&key.as_str())) {
            notes.add(self.at(key), "is not known and was left out");
        }
    }
}

fn limited(v: f64, low: f64, high: f64, path: impl FnOnce() -> String, notes: &mut Notes) -> f64 {
    if (low..=high).contains(&v) {
        return v;
    }
    let fixed = v.clamp(low, high);
    notes.add(path(), format!("{v} was out of range and is now {fixed}"));
    fixed
}

fn show(json: &Json, notes: &mut Notes) -> Read<Show> {
    let mut at = Object::new(json, String::new())?;
    at.skip(&["format", "version"]);
    let id = at.text("id", "", notes)?;
    let title = at.text("title", "Untitled show", notes)?;
    let length = at.need_number("length")?;
    let length = round_to(limited(length, 1.0, 1800.0, || "length".to_owned(), notes), MILLISECOND);
    if at.text("layout", &layout().id, notes)? != layout().id {
        notes.add("layout", "is for another light layout, so patterns may look different");
    }
    let mut result = Show {
        format: SHOW.to_owned(),
        version: SHOW_VERSION,
        id,
        title,
        length,
        layout: layout().id.clone(),
        brightness: at.number("brightness", 1.0, 0.0, 1.0, notes)?,
        flash_guard: at.toggle("flashGuard", true, notes)?,
        link: at.choice("link", Link::Match, notes)?,
        theme: match at.optional("theme") {
            Some(json) => stops(json, "theme", notes)?,
            None => {
                at.missing("theme", notes);
                Vec::new()
            }
        },
        grid: grid(at.need("grid")?, notes)?,
        music: match at.optional("music") {
            Some(json) => Some(music(json, notes)?),
            None => None,
        },
        tracks: Vec::new(),
        screens: Screens::default(),
        displays: Vec::new(),
        media: Vec::new(),
        poster_at: at.seconds("posterAt", 0.0, 0.0, length, notes)?,
    };
    if result.theme.is_empty() {
        result.theme = catalog().palettes.first().map(|p| p.stops.clone()).unwrap_or_default();
    }

    // Files, images and clips come before the blocks that point to them, and so keep their ids if one is there twice.
    let mut ids = Ids::default();
    let mut room = MAX_BLOCKS;
    result.media = media::media(&mut at, &mut ids, notes)?;
    result.screens = media::screens(&mut at, &result.media, &mut room, &mut ids, notes)?;
    result.displays = media::display_tracks(&mut at, &result.media, &mut room, &mut ids, notes)?;
    let tracks = at.list("tracks")?;
    at.finish(notes);
    if tracks.len() > MAX_TRACKS {
        notes.add("tracks", format!("{MAX_TRACKS} is the most, the others were left out"));
    }
    for (i, json) in tracks.iter().take(MAX_TRACKS).enumerate() {
        result.tracks.push(track(json, format!("tracks[{i}]"), &mut room, &mut ids, notes)?);
    }
    if result.tracks.is_empty() {
        let id = ids.unique("", 0);
        result.tracks.push(Track { id, name: "Base".to_owned(), muted: false, solo: false, blocks: Vec::new() });
    }
    Ok(result)
}

#[derive(Default)]
struct Ids(BTreeMap<String, ()>);

impl Ids {
    fn unique(&mut self, wanted: &str, salt: u32) -> String {
        let valid = wanted.len() == 8 && wanted.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
        let mut id = wanted.to_owned();
        let mut attempt = 0;
        while !valid && attempt == 0 || self.0.contains_key(&id) {
            const DIGITS: &[u8; 36] = b"abcdefghijklmnopqrstuvwxyz0123456789";
            let mut left = (hash(salt, attempt, 1) as u64) << 32 | hash(salt, attempt, 2) as u64;
            id = (0..8)
                .map(|_| {
                    let digit = DIGITS[(left % 36) as usize] as char;
                    left /= 36;
                    digit
                })
                .collect();
            attempt += 1;
        }
        self.0.insert(id.clone(), ());
        id
    }

    fn read(&mut self, at: &mut Object, notes: &mut Notes) -> Read<String> {
        let wanted = at.text("id", "", notes)?;
        let id = self.unique(&wanted, self.0.len() as u32 + 1);
        if id != wanted && !wanted.is_empty() {
            notes.add(at.at("id"), "was used twice or not valid, and is new");
        }
        Ok(id)
    }
}

fn track(json: &Json, path: String, room: &mut usize, ids: &mut Ids, notes: &mut Notes) -> Read<Track> {
    let mut at = Object::new(json, path)?;
    let mut track = Track {
        id: ids.read(&mut at, notes)?,
        name: at.text("name", "Track", notes)?,
        muted: at.toggle("muted", false, notes)?,
        solo: at.toggle("solo", false, notes)?,
        blocks: Vec::new(),
    };
    let blocks = at.list("blocks")?;
    let path = at.at("blocks");
    at.finish(notes);
    if blocks.len() > *room {
        notes.add(path.as_str(), format!("a show holds {MAX_BLOCKS} blocks, the others were left out"));
    }
    for (i, json) in blocks.iter().take(*room).enumerate() {
        track.blocks.push(block(json, format!("{path}[{i}]"), ids, notes)?);
    }
    *room -= track.blocks.len();
    track.blocks.sort_by(|a, b| a.start.total_cmp(&b.start));
    for i in 2..track.blocks.len() {
        let start = track.blocks[i].start;
        // Only two blocks can cross over. The one that ends first makes room for the third.
        let mut open: Vec<usize> = (0..i).filter(|j| track.blocks[*j].end > start).collect();
        open.sort_by(|a, b| track.blocks[*a].end.total_cmp(&track.blocks[*b].end));
        for j in open.iter().take(open.len().saturating_sub(1)) {
            let earlier = &mut track.blocks[*j];
            earlier.end = start.max(round_to(earlier.start + SHORTEST_BLOCK, MILLISECOND));
            notes.add(path.as_str(), format!("three blocks overlapped at {start} s, so the first ends there"));
        }
    }
    Ok(track)
}

fn block(json: &Json, path: String, ids: &mut Ids, notes: &mut Notes) -> Read<Block> {
    let mut at = Object::new(json, path)?;
    let id = ids.read(&mut at, notes)?;
    let (start, end) = span(&mut at, notes)?;
    let longest = end - start;
    let path = |key: &str| join(&at.path, key);
    let (look_path, right_path) = (path("look"), path("lookRight"));
    let block = Block {
        id,
        start,
        end,
        look: look(at.need("look")?, look_path, notes)?,
        look_right: match at.optional("lookRight") {
            Some(json) => Some(look(json, right_path, notes)?),
            None => None,
        },
        on: at.choice("on", On::Both, notes)?,
        link: at.optional_choice("link", notes)?,
        target: target(&mut at, notes)?,
        blend: at.choice("blend", Blend::Over, notes)?,
        fade_in: at.seconds("fadeIn", 0.0, 0.0, longest + MILLISECOND, notes)?,
        fade_out: at.seconds("fadeOut", 0.0, 0.0, longest + MILLISECOND, notes)?,
        snapped: at.toggle("snapped", true, notes)?,
        auto: at.toggle("auto", false, notes)?,
    };
    at.finish(notes);
    Ok(block)
}

fn span(at: &mut Object, notes: &mut Notes) -> Read<(f64, f64)> {
    let start = at.need_number("start")?;
    let end = at.need_number("end")?;
    let start = round_to(limited(start, 0.0, 1800.0, || at.at("start"), notes), MILLISECOND);
    let end = round_to(end, MILLISECOND);
    let end = limited(end, round_to(start + SHORTEST_BLOCK, MILLISECOND), 3600.0, || at.at("end"), notes);
    Ok((start, end))
}

fn target(at: &mut Object, notes: &mut Notes) -> Read<Target> {
    let Some(json) = at.optional("target") else {
        at.missing("target", notes);
        return Ok(Target::All);
    };
    let mut at = Object::new(json, at.at("target"))?;
    let kind = at.text("kind", "all", notes)?;
    let target = match kind.as_str() {
        "parts" => {
            let each = at.toggle("each", false, notes)?;
            let mut parts: Vec<Part> = Vec::new();
            for json in at.list("parts")? {
                match serde::Deserialize::deserialize(json) {
                    Ok(part) if !parts.contains(&part) => parts.push(part),
                    Ok(_) => {}
                    Err(_) => notes.add(at.at("parts"), format!("{json} is not known")),
                }
            }
            if parts.is_empty() { Target::All } else { Target::Parts { parts, each } }
        }
        "leds" => {
            let list = at.list("leds")?;
            let mut leds: Vec<u8> = list.iter().filter_map(Json::as_u64).filter(|v| *v < 24).map(|v| v as u8).collect();
            leds.sort_unstable();
            leds.dedup();
            if leds.len() != list.len() {
                notes.add(at.at("leds"), "held lights that do not exist or twice the same");
            }
            Target::Leds { leds }
        }
        "all" => Target::All,
        other => {
            notes.add(at.at("kind"), format!("\"{other}\" is not known, so it is the whole stick"));
            Target::All
        }
    };
    at.finish(notes);
    Ok(target)
}

fn stops(json: &Json, path: &str, notes: &mut Notes) -> Read<Vec<Stop>> {
    let Some(list) = json.as_array() else { return should_be(path, "a list") };
    let mut stops = Vec::new();
    for (i, json) in list.iter().enumerate().take(6) {
        let mut at = Object::new(json, format!("{path}[{i}]"))?;
        let place = at.number("at", 0.0, 0.0, 1.0, notes)?;
        let color = color(at.need("color")?, || at.at("color"), notes)?;
        at.finish(notes);
        stops.push(Stop { at: place, color });
    }
    if list.len() > 6 {
        notes.add(path, "6 colours are the most, the others were left out");
    }
    if stops.windows(2).any(|pair| pair[0].at > pair[1].at) {
        notes.add(path, "was out of order");
        stops.sort_by(|a, b| a.at.total_cmp(&b.at));
    }
    Ok(stops)
}

fn color(json: &Json, path: impl Fn() -> String, notes: &mut Notes) -> Read<Hex> {
    let Some(text) = json.as_str() else { return should_be(&path(), "a colour like #55e600") };
    if parse_hex(text).is_none() {
        notes.add(path(), format!("{json} is not a colour like #55e600, so it is white"));
        return Ok("#ffffff".to_owned());
    }
    Ok(text.to_ascii_lowercase())
}

fn grid(json: &Json, notes: &mut Notes) -> Read<Grid> {
    let mut at = Object::new(json, "grid".to_owned())?;
    let bpm = at.number("bpm", 120.0, 20.0, 400.0, notes)?;
    let beats_per_bar = at.number("beatsPerBar", 4.0, 2.0, 7.0, notes)? as u32;
    let mut anchors: Vec<Anchor> = Vec::new();
    for (i, json) in at.list("anchors")?.iter().enumerate() {
        let mut item = Object::new(json, format!("grid.anchors[{i}]"))?;
        // Tenths of milliseconds: a tempo held over ten minutes must not drift.
        let anchor = Anchor {
            at: round_to(
                limited(item.need_number("at")?, -3600.0, 36_000.0, || item.at("at"), notes),
                MILLISECOND * 0.1,
            ),
            beat: round_to(limited(item.need_number("beat")?, -1e5, 1e6, || item.at("beat"), notes), 0.0001),
        };
        item.finish(notes);
        let follows = |last: &Anchor| {
            let (seconds, beats) = (anchor.at - last.at, anchor.beat - last.beat);
            seconds > 1e-3 && beats > 0.0 && beats / seconds <= FASTEST_TEMPO
        };
        if !anchors.last().is_none_or(follows) {
            notes.add(format!("grid.anchors[{i}]"), "did not come after the one before and was left out");
        } else {
            anchors.push(anchor);
        }
    }
    at.finish(notes);
    if anchors.is_empty() {
        anchors.push(Anchor { at: 0.0, beat: 0.0 });
    }
    Ok(Grid { anchors, bpm, beats_per_bar })
}

fn find_control<'a>(controls: &'a [ControlInfo], id: &str) -> Option<&'a ControlInfo> {
    controls.iter().find(|control| control.id == id)
}

fn look(json: &Json, path: String, notes: &mut Notes) -> Read<Look> {
    let mut at = Object::new(json, path)?;
    let Some(kind) = at.need("kind")?.as_str().map(str::to_owned) else {
        return should_be(&at.at("kind"), "text");
    };
    let info = catalog().kinds.iter().find(|k| k.kind == kind);
    if info.is_none() {
        notes.add(at.at("kind"), format!("\"{kind}\" is from a newer version and stays dark"));
    }
    let rev = at.number("rev", 1.0, 1.0, 1e6, notes)? as u32;
    if info.is_some_and(|info| rev > info.rev) {
        notes.add(at.at("rev"), "is from a newer version, so it may look different");
    }
    let mut preset = at.optional("preset").and_then(Json::as_str).map(str::to_owned);
    if let Some(id) = preset.take_if(|id| !catalog().presets.iter().any(|p| p.id == *id)) {
        notes.add(at.at("preset"), format!("\"{id}\" is not in the library"));
    }
    let name = at.text("name", info.map_or("Pattern", |info| &info.label), notes)?;

    let rate = {
        let mut rate = Object::new(at.need("rate")?, at.at("rate"))?;
        let per = rate.choice("per", Per::Beats, notes)?;
        let (low, high) = if per == Per::Beats { (0.0625, 1024.0) } else { (0.05, 600.0) };
        let n = rate.number("n", 4.0, low, high, notes)?;
        rate.finish(notes);
        Rate { per, n }
    };
    let colors = {
        let mut colors = Object::new(at.need("colors")?, at.at("colors"))?;
        let path = colors.at("stops");
        let list = match colors.optional("stops") {
            Some(json) => Some(stops(json, &path, notes)?).filter(|list| !list.is_empty()),
            None => None,
        };
        let by = colors.choice("by", ColorBy::Place, notes)?;
        let drift = colors.number("drift", 0.0, -1.0, 1.0, notes)?;
        colors.finish(notes);
        Colors { stops: list, by, drift }
    };

    let mut controls = BTreeMap::new();
    if let Some(json) = at.optional("controls") {
        let object = Object::new(json, at.at("controls"))?;
        for (id, json) in object.map {
            let Ok(value) = serde::Deserialize::deserialize(json) else {
                return should_be(&object.at(id), "a number, a text, or true or false");
            };
            match info {
                None => _ = controls.insert(id.clone(), value),
                Some(info) => {
                    let control = find_control(&info.controls, id);
                    if let Some(value) = control_value(control, value, || object.at(id), notes) {
                        controls.insert(id.clone(), value);
                    }
                }
            }
        }
    }
    let mut moves = BTreeMap::new();
    if let Some(json) = at.optional("moves") {
        let object = Object::new(json, at.at("moves"))?;
        for (id, json) in object.map {
            let control = info.and_then(|info| find_control(&info.controls, id));
            let limits = match control.map(|c| &c.input) {
                _ if id == "rate" => Some((0.05, 16.0)),
                Some(ControlInput::Range { min, max, moves: true, .. }) => Some((*min, *max)),
                _ if info.is_none() => Some((f64::MIN, f64::MAX)),
                _ => None,
            };
            match limits {
                None => notes.add(object.at(id), "cannot move and was left out"),
                Some(limits) => {
                    if let Some(drive) = drive(json, object.at(id), limits, notes)? {
                        if id == "rate" && matches!(drive, Move::Music { .. }) {
                            notes.add(object.at(id), "speed cannot follow the music");
                        } else {
                            moves.insert(id.clone(), drive);
                        }
                    }
                }
            }
        }
    }
    let path = at.at("paint");
    let paint = match at.optional("paint") {
        Some(json) => Some(paint(json, &path, notes)?),
        None => None,
    };
    let seed = at.number("seed", 1.0, 0.0, u32::MAX as f64, notes)? as u32;
    at.finish(notes);
    Ok(Look { kind, rev, name, preset, rate, colors, controls, moves, paint, seed })
}

fn control_value(
    control: Option<&ControlInfo>,
    value: Value,
    path: impl Fn() -> String,
    notes: &mut Notes,
) -> Option<Value> {
    let Some(control) = control else {
        notes.add(path(), "is not known and was left out");
        return None;
    };
    let fits = match (&control.input, &value) {
        (ControlInput::Range { min, max, .. }, Value::Number(v)) => {
            return Some(Value::Number(limited(*v, *min, *max, path, notes)));
        }
        (ControlInput::Choice { options, .. }, Value::Text(v)) => options.iter().any(|o| o.id == *v),
        (ControlInput::Toggle { .. }, Value::Toggle(_)) => true,
        (ControlInput::Rhythm { .. }, Value::Text(v)) => v.len() == 16 && v.bytes().all(|b| matches!(b, b'x' | b'.')),
        _ => false,
    };
    if !fits {
        notes.add(path(), "had a value it cannot have and is back to normal");
    }
    fits.then_some(value)
}

fn drive(json: &Json, path: String, (low, high): (f64, f64), notes: &mut Notes) -> Read<Option<Move>> {
    let mut at = Object::new(json, path)?;
    let by = at.text("by", "", notes)?;
    let from = at.number("from", low, low, high, notes)?;
    let to = at.number("to", high, low, high, notes)?;
    let drive = match by.as_str() {
        "shape" => {
            let shape = at.choice("shape", Shape::Up, notes)?;
            let every = match at.optional("every") {
                Some(_) => Some(at.number("every", 4.0, 0.25, 1024.0, notes)?),
                None => None,
            };
            let mut points: Vec<Point> = Vec::new();
            if at.optional("points").is_some() {
                for (i, json) in at.list("points")?.iter().enumerate().take(8) {
                    let mut item = Object::new(json, format!("{}[{i}]", at.at("points")))?;
                    points.push(Point {
                        at: item.number("at", 0.0, 0.0, 1.0, notes)?,
                        value: item.number("value", 0.0, 0.0, 1.0, notes)?,
                    });
                    item.finish(notes);
                }
                points.sort_by(|a, b| a.at.total_cmp(&b.at));
            }
            Move::Shape { shape, from, to, points: (!points.is_empty()).then_some(points), every }
        }
        "music" => {
            let band = at.choice("band", Band::Level, notes)?;
            Move::Music { band, from, to, smooth: at.number("smooth", 0.0, 0.0, 2.0, notes)? }
        }
        _ => {
            notes.add(at.at("by"), "is not known, so the control stands still");
            return Ok(None);
        }
    };
    at.finish(notes);
    Ok(Some(drive))
}

fn paint(json: &Json, path: &str, notes: &mut Notes) -> Read<Vec<Vec<Option<Hex>>>> {
    let Some(list) = json.as_array() else { return should_be(path, "a list") };
    if list.len() > 32 {
        notes.add(path, "32 pictures are the most, the others were left out");
    }
    let mut frames = Vec::new();
    for (i, json) in list.iter().take(32).enumerate() {
        let path = format!("{path}[{i}]");
        let Some(lights) = json.as_array() else { return should_be(&path, "a list") };
        if lights.len() != LEDS {
            notes.add(path.as_str(), "did not have 24 lights");
        }
        let mut frame = Vec::with_capacity(LEDS);
        for led in 0..LEDS {
            frame.push(match lights.get(led) {
                None | Some(Json::Null) => None,
                Some(json) => Some(color(json, || format!("{path}[{led}]"), notes)?),
            });
        }
        frames.push(frame);
    }
    Ok(frames)
}

fn file_name(at: &mut Object, key: &'static str) -> Read<String> {
    match at.need(key)?.as_str() {
        Some(name) if name.contains(['/', '\\']) => should_be(&at.at(key), "a file name without folders"),
        Some(name) => Ok(name.to_owned()),
        None => should_be(&at.at(key), "text"),
    }
}

fn music(json: &Json, notes: &mut Notes) -> Read<Music> {
    let mut at = Object::new(json, "music".to_owned())?;
    let file = {
        let mut file = Object::new(at.need("file")?, "music.file".to_owned())?;
        let name = file_name(&mut file, "name")?;
        let sha256 = file.text("sha256", "", notes)?.to_ascii_lowercase();
        let info = MusicFile {
            name,
            sha256,
            duration: file.seconds("duration", 0.0, 0.0, 36_000.0, notes)?,
            bundled: file.toggle("bundled", false, notes)?,
        };
        file.finish(notes);
        info
    };
    let mut sections = Vec::new();
    if at.optional("sections").is_some() {
        for (i, json) in at.list("sections")?.iter().enumerate() {
            let mut item = Object::new(json, format!("music.sections[{i}]"))?;
            sections.push(Section {
                start: round_to(item.need_number("start")?, MILLISECOND),
                kind: item.choice("kind", SectionKind::Verse, notes)?,
                name: item.text("name", "", notes)?,
                letter: item.text("letter", "a", notes)?,
                energy: item.number("energy", 0.5, 0.0, 1.0, notes)?,
            });
            item.finish(notes);
        }
        sections.sort_by(|a, b| a.start.total_cmp(&b.start));
    }
    let envelopes = {
        let mut item = Object::new(at.need("envelopes")?, "music.envelopes".to_owned())?;
        if item.need_number("rate")? != 50.0 {
            return should_be("music.envelopes.rate", "50");
        }
        let mut curve = |key: &'static str| -> Read<String> {
            let text = match item.need(key)?.as_str() {
                Some(text) => text,
                None => return should_be(&item.at(key), "text"),
            };
            if decode_base64(text).is_none() {
                notes.add(item.at(key), "could not be read and is silent");
                return Ok(String::new());
            }
            Ok(text.to_string())
        };
        let envelopes = Envelopes {
            rate: 50,
            level: curve("level")?,
            bass: curve("bass")?,
            mid: curve("mid")?,
            treble: curve("treble")?,
        };
        item.finish(notes);
        envelopes
    };
    let hits = {
        let mut item = Object::new(at.need("hits")?, "music.hits".to_owned())?;
        let mut band = |key: &'static str| -> Read<Vec<f64>> {
            let mut pairs: Vec<[f64; 2]> = Vec::new();
            for pair in item.list(key)?.as_chunks::<2>().0 {
                match (pair[0].as_f64(), pair[1].as_f64()) {
                    (Some(at), Some(strength)) => pairs.push([libm::round(at), strength.clamp(0.0, 100.0)]),
                    _ => return should_be(&item.at(key), "a list of numbers"),
                }
            }
            pairs.sort_by(|a, b| a[0].total_cmp(&b[0]));
            Ok(pairs.concat())
        };
        let hits = Hits { bass: band("bass")?, mid: band("mid")?, treble: band("treble")? };
        item.finish(notes);
        hits
    };
    let confidence = match at.optional("confidence") {
        None => Confidence { tempo: 0.0, downbeat: 0.0, sections: 0.0 },
        Some(json) => {
            let mut item = Object::new(json, "music.confidence".to_owned())?;
            let confidence = Confidence {
                tempo: item.number("tempo", 0.0, 0.0, 1.0, notes)?,
                downbeat: item.number("downbeat", 0.0, 0.0, 1.0, notes)?,
                sections: item.number("sections", 0.0, 0.0, 1.0, notes)?,
            };
            item.finish(notes);
            confidence
        }
    };
    let music = Music {
        file,
        offset_ms: at.number("offset_ms", 0.0, -3.6e6, 3.6e6, notes)?,
        sections,
        envelopes,
        hits,
        confidence,
    };
    at.finish(notes);
    Ok(music)
}

/// A look on its own, from an editor.
pub fn read_look(text: &str) -> Read<Look> {
    look(&parse(text)?, "look".to_owned(), &mut Notes::default())
}

/// A target on its own, from an editor.
pub fn read_target(text: &str) -> Read<Target> {
    let wrapped = Json::Object(Map::from_iter([("target".to_owned(), parse(text)?)]));
    target(&mut Object::new(&wrapped, String::new())?, &mut Notes::default())
}

/// The music part of a show on its own, from an editor. `null` is no music.
pub fn read_music(text: &str) -> Read<Option<Music>> {
    let json = parse(text)?;
    if json.is_null() { Ok(None) } else { music(&json, &mut Notes::default()).map(Some) }
}

fn parse(text: &str) -> Read<Json> {
    serde_json::from_str(text).map_err(|_| ReadError("This is not JSON".to_owned()))
}
