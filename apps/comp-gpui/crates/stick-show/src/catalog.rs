use alloc::borrow::ToOwned;
use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;
use once_cell::race::OnceBox;
use serde::{Deserialize, Serialize};
#[cfg(feature = "ts")]
use ts_rs::TS;

use crate::model::*;

/// Everything an editor needs to offer the patterns.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(TS))]
pub struct Catalog {
    pub kinds: Vec<KindInfo>,
    pub presets: Vec<PresetInfo>,
    pub palettes: Vec<Palette>,
    pub moments: Vec<MomentInfo>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(TS))]
pub struct KindInfo {
    #[cfg_attr(feature = "ts", ts(type = "Kind"))]
    pub kind: String,
    pub rev: u32,
    pub label: String,
    /// The controls of this kind first, then the ones all kinds share.
    pub controls: Vec<ControlInfo>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(TS))]
pub struct ControlInfo {
    pub id: String,
    pub label: String,
    pub help: String,
    #[serde(flatten)]
    pub input: ControlInput,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(TS))]
pub enum ControlInput {
    Range {
        min: f64,
        max: f64,
        step: f64,
        default: f64,
        /// Where Surprise me picks from.
        pretty: [f64; 2],
        unit: Unit,
        /// Can take a Move.
        moves: bool,
    },
    Choice {
        options: Vec<ChoiceOption>,
        default: String,
    },
    Toggle {
        default: bool,
    },
    /// 16 characters, `x` or `.`.
    Rhythm {
        default: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(TS))]
pub enum Unit {
    Percent,
    Count,
    Seconds,
    Beats,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(TS))]
pub struct ChoiceOption {
    pub id: String,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(TS))]
pub struct PresetInfo {
    pub id: String,
    pub name: String,
    pub family: String,
    pub look: Look,
    pub target: Target,
    pub link: Option<Link>,
    pub blend: Blend,
    /// Up to six control ids, `colors`, `rate` and `brightness` included.
    pub main: Vec<String>,
    pub pad: PadMode,
    /// Beats, for hits and new blocks.
    pub length: f64,
    /// Shows the flash sign.
    pub flashes: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(TS))]
pub enum PadMode {
    Look,
    Hit,
    Hold,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(TS))]
pub struct Palette {
    pub id: String,
    pub name: String,
    pub stops: Vec<Stop>,
}

/// Several blocks placed in one go.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(TS))]
pub struct MomentInfo {
    pub id: String,
    pub name: String,
    pub help: String,
    /// Beats.
    pub length: f64,
    pub blocks: Vec<MomentBlock>,
}

/// All times in beats from where the moment is dropped.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(TS))]
pub struct MomentBlock {
    pub layer: Layer,
    pub from: f64,
    pub to: f64,
    pub look: Look,
    pub target: Target,
    pub on: On,
    pub link: Option<Link>,
    pub blend: Blend,
    pub fade_in: f64,
    pub fade_out: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(TS))]
pub enum Layer {
    Base,
    Rhythm,
    Accents,
}

/// How the data files spell a preset. Everything left out takes the usual value.
#[derive(Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct PresetData {
    id: String,
    name: String,
    family: String,
    kind: String,
    /// `"4b"`, or `"2s"` for seconds.
    rate: String,
    /// A palette id, or colours at even distances. Empty: the theme of the show.
    colors: Colours,
    by: ColorBy,
    drift: f64,
    controls: BTreeMap<String, Value>,
    moves: BTreeMap<String, Move>,
    paint: Option<Vec<Vec<Option<String>>>>,
    seed: u32,
    target: Vec<Part>,
    each: bool,
    link: Option<Link>,
    blend: Blend,
    main: Vec<String>,
    pad: PadMode,
    length: f64,
    flashes: bool,
}

impl Default for PresetData {
    fn default() -> Self {
        PresetData {
            id: String::new(),
            name: String::new(),
            family: String::new(),
            kind: String::new(),
            rate: "4b".to_owned(),
            colors: Colours::List(Vec::new()),
            by: ColorBy::Place,
            drift: 0.0,
            controls: BTreeMap::new(),
            moves: BTreeMap::new(),
            paint: None,
            seed: 1,
            target: Vec::new(),
            each: false,
            link: None,
            blend: Blend::Over,
            main: Vec::new(),
            pad: PadMode::Look,
            length: 16.0,
            flashes: false,
        }
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Colours {
    Palette(String),
    List(Vec<String>),
    Stops(Vec<Stop>),
}

#[derive(Deserialize)]
struct KindsData {
    shared: Vec<ControlInfo>,
    paths: Vec<ChoiceOption>,
    kinds: Vec<KindData>,
}

#[derive(Deserialize)]
struct KindData {
    kind: String,
    rev: u32,
    label: String,
    /// The path a pattern of this kind takes by default. Kinds without one have no place.
    path: Option<String>,
    controls: Vec<ControlInfo>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct MomentData {
    id: String,
    name: String,
    help: String,
    length: f64,
    blocks: Vec<MomentBlockData>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct MomentBlockData {
    layer: Layer,
    from: f64,
    to: f64,
    preset: String,
    #[serde(default)]
    controls: BTreeMap<String, Value>,
    #[serde(default)]
    moves: BTreeMap<String, Move>,
    colors: Option<Vec<String>>,
    rate: Option<String>,
    on: Option<On>,
    link: Option<Link>,
    blend: Option<Blend>,
    #[serde(default)]
    fade_in: f64,
    #[serde(default)]
    fade_out: f64,
}

fn rate(text: &str) -> Rate {
    let (n, unit) = text.split_at(text.len() - 1);
    Rate { per: if unit == "s" { Per::Seconds } else { Per::Beats }, n: n.parse().expect("a number") }
}

fn even_stops(list: &[String]) -> Vec<Stop> {
    let steps = (list.len() - 1).max(1) as f64;
    list.iter().enumerate().map(|(i, color)| Stop { at: i as f64 / steps, color: color.clone() }).collect()
}

/// The library. Built once from the data files, which the tests check.
pub fn catalog() -> &'static Catalog {
    static CATALOG: OnceBox<Catalog> = OnceBox::new();
    CATALOG.get_or_init(|| Box::new(load()))
}

fn load() -> Catalog {
    const CHECKED: &str = "the data files are checked by the tests";
    let kinds: KindsData = serde_json::from_str(include_str!("../data/kinds.json")).expect(CHECKED);
    let palettes: Vec<Palette> = serde_json::from_str(include_str!("../data/palettes.json")).expect(CHECKED);
    let presets: Vec<PresetData> = serde_json::from_str(include_str!("../data/presets.json")).expect(CHECKED);
    let moments: Vec<MomentData> = serde_json::from_str(include_str!("../data/moments.json")).expect(CHECKED);

    let kinds: Vec<KindInfo> = kinds
        .kinds
        .into_iter()
        .map(|data| {
            let mut controls = data.controls;
            if let Some(default) = data.path {
                controls.push(ControlInfo {
                    id: "path".to_owned(),
                    label: "Way".to_owned(),
                    help: "The way the pattern takes over the stick".to_owned(),
                    input: ControlInput::Choice { options: kinds.paths.clone(), default },
                });
            }
            for shared in &kinds.shared {
                if !controls.iter().any(|control| control.id == shared.id) {
                    controls.push(shared.clone());
                }
            }
            KindInfo { kind: data.kind, rev: data.rev, label: data.label, controls }
        })
        .collect();

    let presets: Vec<PresetInfo> = presets
        .into_iter()
        .map(|data| {
            let stops = match data.colors {
                Colours::Palette(id) => Some(palettes.iter().find(|p| p.id == id).expect(CHECKED).stops.clone()),
                Colours::List(list) if list.is_empty() => None,
                Colours::List(list) => Some(even_stops(&list)),
                Colours::Stops(stops) => Some(stops),
            };
            let look = Look {
                rev: kinds.iter().find(|k| k.kind == data.kind).expect(CHECKED).rev,
                kind: data.kind,
                name: data.name.clone(),
                preset: Some(data.id.clone()),
                rate: rate(&data.rate),
                colors: Colors { stops, by: data.by, drift: data.drift },
                controls: data.controls,
                moves: data.moves,
                paint: data.paint,
                seed: data.seed,
            };
            let all = data.target.is_empty();
            PresetInfo {
                id: data.id,
                name: data.name,
                family: data.family,
                look,
                target: if all { Target::All } else { Target::Parts { parts: data.target, each: data.each } },
                link: data.link,
                blend: data.blend,
                main: data.main,
                pad: data.pad,
                length: data.length,
                flashes: data.flashes,
            }
        })
        .collect();

    let moments = moments.into_iter().map(|data| MomentInfo {
        id: data.id,
        name: data.name,
        help: data.help,
        length: data.length,
        blocks: data
            .blocks
            .into_iter()
            .map(|block| {
                let preset = presets.iter().find(|p| p.id == block.preset).expect(CHECKED);
                let mut look = preset.look.clone();
                look.controls.extend(block.controls);
                look.moves.extend(block.moves);
                if let Some(list) = &block.colors {
                    look.colors.stops = if list.is_empty() { None } else { Some(even_stops(list)) };
                }
                if let Some(text) = &block.rate {
                    look.rate = rate(text);
                }
                MomentBlock {
                    layer: block.layer,
                    from: block.from,
                    to: block.to,
                    look,
                    target: preset.target.clone(),
                    on: block.on.unwrap_or(On::Both),
                    link: block.link.or(preset.link),
                    blend: block.blend.unwrap_or(preset.blend),
                    fade_in: block.fade_in,
                    fade_out: block.fade_out,
                }
            })
            .collect(),
    });
    let moments = moments.collect();
    Catalog { kinds, presets, palettes, moments }
}
