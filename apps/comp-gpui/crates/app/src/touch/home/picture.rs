//! The picture of the field, kept only at the size and the way up it is drawn. A full one takes 25 MB,
//! half of it on the GPU.

use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;

use dash_core::playback::Alliance;
use gpui_kit::{Bounds, RenderImage, point, size};
use image::RgbaImage;

const FULL: (u32, u32) = (1280, 2476);

static DECODING: Mutex<Option<(Alliance, JoinHandle<Option<RgbaImage>>)>> = Mutex::new(None);
static DRAWN: Mutex<Option<(Alliance, FieldPicture)>> = Mutex::new(None);

#[derive(Clone)]
pub struct FieldPicture {
    pub field: Arc<RenderImage>,
    /// The hubs, towers and trenches once more, to draw over what lies on the carpet.
    pub tall: Vec<Piece>,
}

#[derive(Clone)]
pub struct Piece {
    /// In shares of the whole picture.
    pub area: Bounds<f32>,
    pub image: Arc<RenderImage>,
}

fn locked<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The two are lit from the same side of the screen, so neither is the other turned around.
/// Alpha is how much of a pixel something tall covers, from `tools/field-top/tall.py`.
fn decode(bottom: Alliance) -> Option<RgbaImage> {
    let bytes: &[u8] = match bottom {
        Alliance::Red => include_bytes!("../../../assets/field/red-bottom.png"),
        Alliance::Blue => include_bytes!("../../../assets/field/blue-bottom.png"),
    };
    let mut picture = image::load_from_memory(bytes).ok()?.into_rgba8();
    let tall = include_bytes!("../../../assets/field/tall.png");
    let mut tall = image::load_from_memory(tall).ok()?.into_luma8().into_raw();
    if !bottom.is_red() {
        tall.reverse();
    }
    for (pixel, tall) in picture.pixels_mut().zip(tall) {
        pixel.0[3] = tall;
    }
    Some(picture)
}

fn drawn(bottom: Alliance) -> Option<FieldPicture> {
    locked(&DRAWN).as_ref().filter(|(way_up, _)| *way_up == bottom).map(|(_, picture)| picture.clone())
}

pub fn prepare(bottom: Alliance) {
    let mut decoding = locked(&DECODING);
    if drawn(bottom).is_none() && decoding.as_ref().is_none_or(|(way_up, _)| *way_up != bottom) {
        *decoding = Some((bottom, std::thread::spawn(move || decode(bottom))));
    }
}

/// For each pixel, the first of the two source pixels it blends and how much of the second.
fn blends(from: u32, to: u32) -> Vec<(usize, u32)> {
    let step = from as f32 / to as f32;
    let blend = |i: u32| {
        let at = ((i as f32 + 0.5) * step - 0.5).clamp(0.0, from as f32 - 1.001);
        (at as usize, (at.fract() * 256.0).round() as u32)
    };
    (0..to).map(blend).collect()
}

/// What the GPU's bilinear sampling of the full picture would show at this size, in BGRA.
fn scaled(full: &RgbaImage, (width, height): (u32, u32)) -> RgbaImage {
    let cols = blends(full.width(), width);
    let row_bytes = full.width() as usize * 4;
    let mut pixels = Vec::with_capacity(width as usize * height as usize * 4);
    for (row, down) in blends(full.height(), height) {
        let (above, below) = full.as_raw()[row * row_bytes..][..2 * row_bytes].split_at(row_bytes);
        for &(col, right) in &cols {
            let channel = |c: usize| {
                let at = col * 4 + c;
                let across = |line: &[u8]| u32::from(line[at]) * (256 - right) + u32::from(line[at + 4]) * right;
                let sum = across(above) * (256 - down) + across(below) * down;
                ((sum + (1 << 15)) >> 16) as u8
            };
            pixels.extend_from_slice(&[channel(2), channel(1), channel(0), channel(3)]);
        }
    }
    RgbaImage::from_raw(width, height, pixels).unwrap_or_default()
}

fn render_image(pixels: RgbaImage) -> Arc<RenderImage> {
    Arc::new(RenderImage::new(vec![image::Frame::new(pixels)]))
}

/// One piece for each stretch of rows with something tall in it.
fn cut(picture: &RgbaImage) -> Vec<Piece> {
    let (width, height) = picture.dimensions();
    let tall_cols: Vec<Option<(u32, u32)>> = picture
        .rows()
        .map(|row| {
            let mut tall = row.enumerate().filter(|(_, pixel)| pixel.0[3] > 0).map(|(col, _)| col as u32);
            let first = tall.next()?;
            Some((first, tall.next_back().unwrap_or(first)))
        })
        .collect();
    let mut top = 0;
    let mut pieces = Vec::new();
    for rows in tall_cols.chunk_by(|a, b| a.is_some() == b.is_some()) {
        let cols = rows.iter().flatten().copied().reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)));
        if let Some((left, right)) = cols {
            let (wide, tall) = (right - left + 1, rows.len() as u32);
            let share = |x: u32, y: u32| (x as f32 / width as f32, y as f32 / height as f32);
            let ((x, y), (w, h)) = (share(left, top), share(wide, tall));
            let image = image::imageops::crop_imm(picture, left, top, wide, tall).to_image();
            pieces.push(Piece { area: Bounds::new(point(x, y), size(w, h)), image: render_image(image) });
        }
        top += rows.len() as u32;
    }
    pieces
}

fn at_size(full: RgbaImage, size: (u32, u32)) -> FieldPicture {
    let mut picture = scaled(&full, size);
    drop(full);
    release_free_memory();
    let tall = cut(&picture);
    for pixel in picture.pixels_mut() {
        pixel.0[3] = 255;
    }
    FieldPicture { field: render_image(picture), tall }
}

/// macOS keeps large freed blocks for the process, here the full picture's 13 MB.
fn release_free_memory() {
    #[cfg(target_os = "macos")]
    {
        unsafe extern "C" {
            fn malloc_zone_pressure_relief(zone: *mut std::ffi::c_void, goal: usize) -> usize;
        }
        // SAFETY: a null zone means every zone, and a goal of zero as much as possible.
        unsafe { malloc_zone_pressure_relief(std::ptr::null_mut(), 0) };
    }
}

/// The size to keep for drawing at this many pixels. The GPU does any enlarging.
pub fn size_for(width: u32, height: u32) -> (u32, u32) {
    if width >= FULL.0 || height >= FULL.1 { FULL } else { (width.max(1), height.max(1)) }
}

pub fn size_of(picture: &FieldPicture) -> (u32, u32) {
    let size = picture.field.size(0).map(|v| i32::from(v) as u32);
    (size.width, size.height)
}

/// The picture as it was last drawn, or else at this size.
pub fn first(bottom: Alliance, size: (u32, u32)) -> Option<FieldPicture> {
    drawn(bottom).or_else(|| load(bottom, size))
}

/// Slow: for a background thread, except for the first picture.
pub fn load(bottom: Alliance, size: (u32, u32)) -> Option<FieldPicture> {
    if let Some(picture) = drawn(bottom).filter(|picture| size_of(picture) == size) {
        return Some(picture);
    }
    let prepared = locked(&DECODING).take_if(|(way_up, _)| *way_up == bottom);
    let full = prepared.and_then(|(_, decoding)| decoding.join().ok()).unwrap_or_else(|| decode(bottom))?;
    let picture = at_size(full, size);
    *locked(&DRAWN) = Some((bottom, picture.clone()));
    Some(picture)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_the_size_is_the_mean_of_four_pixels() {
        let full = RgbaImage::from_fn(8, 6, |x, y| image::Rgba([(x * 30) as u8, (y * 40) as u8, 7, (x * 20) as u8]));
        let half = scaled(&full, (4, 3));
        assert_eq!(half.dimensions(), (4, 3));
        assert_eq!(half.get_pixel(1, 2).0, [7, 180, 75, 50]);
        for (x, y, pixel) in scaled(&full, (8, 6)).enumerate_pixels() {
            let [r, g, b, a] = full.get_pixel(x, y).0;
            assert_eq!(pixel.0, [b, g, r, a]);
        }
    }

    #[test]
    fn the_embedded_pictures_are_the_size_they_are_said_to_be() {
        for bottom in Alliance::BOTH {
            assert_eq!(decode(bottom).map(|p| p.dimensions()), Some(FULL));
        }
    }
}
