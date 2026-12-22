//! The crate as plain WebAssembly exports, without a binding generator. src/shows/engine/wasm.ts is the other side.
//!
//! Text goes in as pointer and length from `alloc`. Text and bytes come out through `out_ptr` and `out_len`, valid
//! until the next call. Functions that can fail return a negative number and leave a message for the user there.

use std::cell::RefCell;
use std::collections::BTreeMap;

use stick_show::*;

#[derive(Default)]
struct State {
    out: Vec<u8>,
    frame: Vec<f32>,
    players: BTreeMap<i32, Player>,
    looks: BTreeMap<i32, (Look, Target)>,
    next: i32,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

fn with<T>(use_state: impl FnOnce(&mut State) -> T) -> T {
    STATE.with_borrow_mut(use_state)
}

fn answer(result: Result<Vec<u8>, ReadError>) -> i32 {
    let (out, status) = match result {
        Ok(out) => (out, 0),
        Err(error) => (error.0.into_bytes(), -1),
    };
    with(|state| state.out = out);
    status
}

/// # Safety
/// `pointer` and `length` come from `alloc`, filled with UTF-8.
unsafe fn text<'a>(pointer: *const u8, length: usize) -> &'a str {
    std::str::from_utf8(unsafe { std::slice::from_raw_parts(pointer, length) }).unwrap_or("")
}

fn sticks(code: i32) -> Sticks {
    match code {
        1 => Sticks::Left,
        2 => Sticks::Right,
        _ => Sticks::Both,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn alloc(length: usize) -> *mut u8 {
    Box::leak(vec![0u8; length].into_boxed_slice()).as_mut_ptr()
}

/// # Safety
/// `pointer` and `length` come from `alloc`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dealloc(pointer: *mut u8, length: usize) {
    drop(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(pointer, length)) });
}

#[unsafe(no_mangle)]
pub extern "C" fn out_ptr() -> *const u8 {
    with(|state| state.out.as_ptr())
}

#[unsafe(no_mangle)]
pub extern "C" fn out_len() -> usize {
    with(|state| state.out.len())
}

#[unsafe(no_mangle)]
pub extern "C" fn catalog() {
    answer(Ok(json::compact(stick_show::catalog()).into_bytes()));
}

#[unsafe(no_mangle)]
pub extern "C" fn layout() {
    answer(Ok(json::compact(stick_show::layout()).into_bytes()));
}

/// The table of big displays.
#[unsafe(no_mangle)]
pub extern "C" fn displays() {
    answer(Ok(json::compact(stick_show::displays()).into_bytes()));
}

fn with_notes(name: &str, value: String, notes: &[Note]) -> Vec<u8> {
    format!("{{\"{name}\": {value}, \"notes\": {}}}", json::compact(notes)).into_bytes()
}

/// # Safety
/// See `text`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn read_show(pointer: *const u8, length: usize) -> i32 {
    let text = unsafe { text(pointer, length) };
    answer(stick_show::read_show(text).map(|read| with_notes("show", json::compact(&read.show), &read.notes)))
}

/// # Safety
/// See `text`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn write_show(pointer: *const u8, length: usize) -> i32 {
    let text = unsafe { text(pointer, length) };
    answer(stick_show::read_show(text).map(|read| stick_show::write_show(&read.show).into_bytes()))
}

/// # Safety
/// See `text`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn read_pattern(pointer: *const u8, length: usize) -> i32 {
    let text = unsafe { text(pointer, length) };
    answer(stick_show::read_pattern(text).map(|read| with_notes("pattern", json::compact(&read.pattern), &read.notes)))
}

/// # Safety
/// See `text`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn write_pattern(pointer: *const u8, length: usize) -> i32 {
    let text = unsafe { text(pointer, length) };
    answer(stick_show::read_pattern(text).map(|read| stick_show::write_pattern(&read.pattern).into_bytes()))
}

/// # Safety
/// See `text`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn read_manifest(pointer: *const u8, length: usize) -> i32 {
    let text = unsafe { text(pointer, length) };
    answer(
        stick_show::read_manifest(text).map(|read| with_notes("manifest", json::compact(&read.manifest), &read.notes)),
    )
}

/// # Safety
/// See `text`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn write_manifest(pointer: *const u8, length: usize) -> i32 {
    let text = unsafe { text(pointer, length) };
    answer(stick_show::read_manifest(text).map(|read| stick_show::write_manifest(&read.manifest).into_bytes()))
}

/// # Safety
/// See `text`. `locked` is a JSON list of control ids.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn vary(
    pointer: *const u8,
    length: usize,
    locked: *const u8,
    locked_length: usize,
    amount: f32,
    seed: u32,
) -> i32 {
    let (look, locked) = unsafe { (text(pointer, length), text(locked, locked_length)) };
    let locked: Vec<&str> = locked.split('"').skip(1).step_by(2).collect();
    answer(read_look(look).map(|look| json::compact(&stick_show::vary(&look, amount, seed, &locked)).into_bytes()))
}

/// # Safety
/// See `text`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bake(pointer: *const u8, length: usize, fps: u32, which: i32) -> i32 {
    let text = unsafe { text(pointer, length) };
    let fps = fps.clamp(1, 255) as u8;
    answer(stick_show::read_show(text).map(|read| stick_show::bake(&read.show, fps, sticks(which))))
}

/// # Safety
/// See `text`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn keyframes(pointer: *const u8, length: usize, which: i32) -> i32 {
    let text = unsafe { text(pointer, length) };
    let made = |read: ReadShow| json::compact(&stick_show::keyframes(&read.show, sticks(which))).into_bytes();
    answer(stick_show::read_show(text).map(made))
}

fn keep<T>(value: T, list: impl FnOnce(&mut State) -> &mut BTreeMap<i32, T>) -> i32 {
    with(|state| {
        state.next += 1;
        let id = state.next;
        list(state).insert(id, value);
        id
    })
}

/// # Safety
/// See `text`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn player_new(pointer: *const u8, length: usize, which: i32, guard: i32) -> i32 {
    match stick_show::read_show(unsafe { text(pointer, length) }) {
        Err(error) => answer(Err(error)),
        Ok(read) => {
            let guard = if guard == 1 { Guard::On } else { Guard::AsShow };
            keep(Player::new(&read.show, sticks(which), guard), |state| &mut state.players)
        }
    }
}

fn change(player: i32, change: impl FnOnce(&mut Player)) {
    with(|state| state.players.get_mut(&player).map(change));
}

/// # Safety
/// See `text`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn player_update(player: i32, pointer: *const u8, length: usize) -> i32 {
    match stick_show::read_show(unsafe { text(pointer, length) }) {
        Err(error) => answer(Err(error)),
        Ok(read) => {
            change(player, |player| player.update(&read.show));
            0
        }
    }
}

/// # Safety
/// See `text`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn player_music(player: i32, pointer: *const u8, length: usize) -> i32 {
    match read_music(unsafe { text(pointer, length) }) {
        Err(error) => answer(Err(error)),
        Ok(music) => {
            change(player, |player| player.set_music(music.as_ref()));
            0
        }
    }
}

/// The base64 text of a packed clip in `screens.clips`. An empty text takes its pictures away.
///
/// # Safety
/// See `text`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn player_clip(
    player: i32,
    id: *const u8,
    id_length: usize,
    data: *const u8,
    data_length: usize,
) -> i32 {
    let (id, data) = unsafe { (text(id, id_length), text(data, data_length)) };
    let clip = if data.is_empty() { Ok(None) } else { Clip::from_base64(data).map(Some) };
    let (clip, answer) = match clip {
        Ok(clip) => (clip, 0),
        Err(error) => (None, answer(Err(ReadError(error.0)))),
    };
    change(player, |player| player.set_clip(id, clip));
    answer
}

/// 144 floats, valid until the next call.
#[unsafe(no_mangle)]
pub extern "C" fn player_frame(player: i32, seconds: f64) -> *const f32 {
    with(|state| {
        let frame = state.players.get_mut(&player).map_or(Frame::BLACK, |player| player.frame(seconds));
        state.frame.clear();
        state.frame.extend(frame.left.iter().chain(&frame.right).flatten());
        state.frame.as_ptr()
    })
}

/// Returns 1 for the left screen plus 2 for the right one. Out come 1024 bytes for each of these, left first.
#[unsafe(no_mangle)]
pub extern "C" fn player_screens(player: i32, seconds: f64) -> i32 {
    with(|state| {
        let screens = state.players.get_mut(&player).map(|player| player.screens(seconds)).unwrap_or_default();
        state.out.clear();
        state.out.extend(screens.left.iter().chain(&screens.right).flatten());
        screens.left.is_some() as i32 + 2 * screens.right.is_some() as i32
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn player_displays(player: i32, seconds: f64) {
    let cues = with(|state| state.players.get(&player).map(|player| player.displays(seconds))).unwrap_or_default();
    answer(Ok(json::compact(&cues).into_bytes()));
}

/// # Safety
/// See `text`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn player_phase(player: i32, pointer: *const u8, length: usize, seconds: f64) -> f64 {
    let block = unsafe { text(pointer, length) };
    with(|state| state.players.get(&player).and_then(|player| player.phase(block, seconds)).unwrap_or(f64::NAN))
}

#[unsafe(no_mangle)]
pub extern "C" fn player_guarded(player: i32, from: f64, to: f64) {
    const STEP: f64 = 0.1;
    let mut spans: Vec<(f64, f64)> = Vec::new();
    change(player, |player| {
        let steps = ((to.min(player.length()) - from.max(0.0)) / STEP).ceil().max(0.0) as usize;
        for i in 0..steps {
            let at = from.max(0.0) + i as f64 * STEP;
            if !player.is_guarded(at) {
                continue;
            }
            match spans.last_mut() {
                Some(span) if at - span.1 < STEP * 0.5 => span.1 = at + STEP,
                _ => spans.push((at, at + STEP)),
            }
        }
    });
    let list: Vec<String> =
        spans.iter().map(|(start, end)| format!("{{\"start\": {start:.3}, \"end\": {end:.3}}}")).collect();
    answer(Ok(format!("[{}]", list.join(", ")).into_bytes()));
}

/// Rows from top to bottom: over the grip, down its sides, the ring from far to near, the keys from far to near.
const ROWS: [usize; 24] = [6, 5, 7, 4, 0, 3, 1, 2, 13, 12, 14, 19, 15, 18, 16, 17, 20, 8, 21, 9, 22, 10, 23, 11];

#[unsafe(no_mangle)]
pub extern "C" fn player_strip(player: i32, look: i32, from: f64, to: f64, columns: u32, start: f64, end: f64) {
    let columns = columns as usize;
    let mut out = vec![255u8; columns * ROWS.len() * 4];
    with(|state| {
        let (Some(player), Some((look, target))) = (state.players.get(&player), state.looks.get(&look)) else { return };
        let sketch = player.sketch(look, target, start, end);
        for column in 0..columns {
            let stick = player.look_at(&sketch, from + (to - from) * column as f64 / columns as f64);
            for (row, led) in ROWS.iter().enumerate() {
                let at = (row * columns + column) * 4;
                for channel in 0..3 {
                    out[at + channel] = (encode_srgb(stick[*led][channel]) * 255.0).round() as u8;
                }
            }
        }
        state.out = out;
    });
}

#[unsafe(no_mangle)]
pub extern "C" fn player_free(player: i32) {
    with(|state| state.players.remove(&player));
}

/// # Safety
/// See `text`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn look_new(pointer: *const u8, length: usize, target: *const u8, target_length: usize) -> i32 {
    let (look, target) = unsafe { (text(pointer, length), text(target, target_length)) };
    match read_look(look).and_then(|look| Ok((look, read_target(target)?))) {
        Err(error) => answer(Err(error)),
        Ok(pair) => keep(pair, |state| &mut state.looks),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn look_free(look: i32) {
    with(|state| state.looks.remove(&look));
}
