use alloc::string::{String, ToString};
use alloc::vec::Vec;

use crate::catalog::{ControlInfo, ControlInput, catalog};
use crate::color::{from_oklab, parse_hex, to_hex, to_oklab};
use crate::math::{mix, random, round_to};
use crate::model::*;

/// What stays as it is: where the light goes and how it is mixed is the user's choice, and a random brightness only
/// looks like a fault.
const LEFT_ALONE: &[&str] =
    &["brightness", "smallest", "hide", "symmetry", "startAt", "once", "way", "shows", "starts"];
const RHYTHMS: &[&str] = &[
    "x...x...x...x...",
    "x...x.x.x...x.x.",
    "x..x..x...x.x...",
    "x..x..x.x..x..x.",
    "x.....x.x.......",
    "x...x...x..x.x..",
    "..x...x...x...x.",
    "x.x.x...x.x.x...",
];

struct Dice {
    seed: u32,
    rolls: i64,
}

impl Dice {
    fn roll(&mut self) -> f32 {
        self.rolls += 1;
        random(self.seed, self.rolls, 0x5e_ed)
    }

    fn pick<'a, T>(&mut self, list: &'a [T]) -> Option<&'a T> {
        let index = (self.roll() * list.len() as f32) as usize;
        list.get(index.min(list.len().saturating_sub(1)))
    }
}

/// A variation of a look for "Surprise me". `amount` 0..1 is how far it may go. `locked` holds control ids, `colors`
/// and `rate`. The same arguments give the same look.
pub fn vary(look: &Look, amount: f32, seed: u32, locked: &[&str]) -> Look {
    let amount = amount.clamp(0.0, 1.0);
    let mut dice = Dice { seed, rolls: 0 };
    let mut out = look.clone();
    let free = |id: &str| !locked.contains(&id);
    if amount == 0.0 {
        return out;
    }
    let Some(info) = catalog().kinds.iter().find(|k| k.kind == look.kind) else { return out };
    out.seed = (dice.roll() * 1e6) as u32;

    let main = look.preset.as_deref().and_then(|id| catalog().presets.iter().find(|p| p.id == id)).map(|p| &p.main);
    let mut open: Vec<&ControlInfo> = info
        .controls
        .iter()
        .filter(|c| free(&c.id) && !LEFT_ALONE.contains(&c.id.as_str()) && !look.moves.contains_key(&c.id))
        .filter(|c| c.id != "path" || look.kind == "wave" || look.kind == "flow")
        .filter(|c| main.is_none_or(|main| main.contains(&c.id)) || matches!(c.input, ControlInput::Range { .. }))
        .collect();
    let changes = libm::roundf(mix(1.0, 4.0, amount)) as usize;
    for _ in 0..changes.min(open.len()) {
        let index = (dice.roll() * open.len() as f32) as usize;
        let control = open.swap_remove(index.min(open.len() - 1));
        let value = match &control.input {
            ControlInput::Range { step, default, pretty, .. } => {
                let now = if let Some(Value::Number(v)) = look.controls.get(&control.id) { *v } else { *default };
                let wanted = mix(pretty[0] as f32, pretty[1] as f32, dice.roll()) as f64;
                let value = now + (wanted - now) * (0.5 + 0.5 * amount as f64);
                Value::Number(round_to(libm::round(value / step) * step, 1e-4))
            }
            ControlInput::Choice { options, .. } => match dice.pick(options) {
                Some(option) => Value::Text(option.id.clone()),
                None => continue,
            },
            ControlInput::Toggle { .. } => Value::Toggle(dice.roll() < 0.5),
            ControlInput::Rhythm { .. } => Value::Text(dice.pick(RHYTHMS).map_or(String::new(), |r| r.to_string())),
        };
        out.controls.insert(control.id.clone(), value);
    }

    if free("rate") && dice.roll() < 0.45 * amount {
        let (low, high): (f64, f64) = if out.rate.per == Per::Beats { (1.0, 16.0) } else { (0.5, 12.0) };
        let factor = if dice.roll() < 0.5 { 0.5 } else { 2.0 };
        out.rate.n = (out.rate.n * factor).clamp(low.min(out.rate.n), high.max(out.rate.n));
    }
    if free("colors") {
        out.colors.stops = Some(if dice.roll() < 0.7 {
            // Enough colours for a pattern that counts them.
            let needed = if look.colors.by == ColorBy::Turn { 2 } else { 1 };
            let fitting: Vec<_> = catalog().palettes.iter().filter(|p| p.stops.len() >= needed).collect();
            dice.pick(&fitting).map_or_else(Vec::new, |p| p.stops.clone())
        } else {
            let now = look.colors.stops.clone().unwrap_or_else(|| catalog().palettes[0].stops.clone());
            let angle = (dice.roll() * 5.0 + 0.6) * amount;
            now.iter().map(|stop| Stop { at: stop.at, color: turned(&stop.color, angle) }).collect()
        });
    }
    out
}

fn turned(color: &str, angle: f32) -> Hex {
    let Some(rgb) = parse_hex(color) else { return color.to_string() };
    let [l, a, b] = to_oklab(rgb);
    let (sin, cos) = (libm::sinf(angle), libm::cosf(angle));
    let turned = from_oklab([l, a * cos - b * sin, a * sin + b * cos]);
    to_hex(turned)
}
