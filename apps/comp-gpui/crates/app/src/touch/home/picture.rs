//! The picture of the field, kept only at the size it is drawn. The full one takes 25 MB, half of it
//! on the GPU.

use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;

use gpui_kit::RenderImage;
use image::{RgbImage, RgbaImage};

const FULL: (u32, u32) = (1280, 2476);

static DECODING: Mutex<Option<JoinHandle<Option<RgbImage>>>> = Mutex::new(None);
static DRAWN: Mutex<Option<Arc<RenderImage>>> = Mutex::new(None);

fn locked<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn decode() -> Option<RgbImage> {
    let bytes = include_bytes!("../../../assets/field/top.png");
    Some(image::load_from_memory(bytes).ok()?.into_rgb8())
}

pub fn prepare() {
    if locked(&DRAWN).is_none() {
        locked(&DECODING).get_or_insert_with(|| std::thread::spawn(decode));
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
fn scaled(full: &RgbImage, (width, height): (u32, u32)) -> RgbaImage {
    let cols = blends(full.width(), width);
    let row_bytes = full.width() as usize * 3;
    let mut pixels = Vec::with_capacity(width as usize * height as usize * 4);
    for (row, down) in blends(full.height(), height) {
        let (above, below) = full.as_raw()[row * row_bytes..][..2 * row_bytes].split_at(row_bytes);
        for &(col, right) in &cols {
            let channel = |c: usize| {
                let at = col * 3 + c;
                let across = |line: &[u8]| u32::from(line[at]) * (256 - right) + u32::from(line[at + 3]) * right;
                let sum = across(above) * (256 - down) + across(below) * down;
                ((sum + (1 << 15)) >> 16) as u8
            };
            pixels.extend_from_slice(&[channel(2), channel(1), channel(0), 255]);
        }
    }
    RgbaImage::from_raw(width, height, pixels).unwrap_or_default()
}

fn at_size(full: RgbImage, size: (u32, u32)) -> Arc<RenderImage> {
    let picture = scaled(&full, size);
    drop(full);
    release_free_memory();
    Arc::new(RenderImage::new(vec![image::Frame::new(picture)]))
}

/// macOS keeps large freed blocks for the process, here the full picture's 9 MB.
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

pub fn size_of(picture: &RenderImage) -> (u32, u32) {
    let size = picture.size(0).map(|v| i32::from(v) as u32);
    (size.width, size.height)
}

/// The picture at this size, or at the size of before until [`resize`] is done.
pub fn drawn(size: (u32, u32)) -> Option<Arc<RenderImage>> {
    let mut drawn = locked(&DRAWN);
    if drawn.is_none() {
        let decoding = locked(&DECODING).take();
        let full = decoding.and_then(|d| d.join().ok()).unwrap_or_else(decode)?;
        *drawn = Some(at_size(full, size));
    }
    drawn.clone()
}

/// Slow: for a background thread.
pub fn resize(size: (u32, u32)) {
    if let Some(full) = decode() {
        let picture = at_size(full, size);
        *locked(&DRAWN) = Some(picture);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_the_size_is_the_mean_of_four_pixels() {
        let full = RgbImage::from_fn(8, 6, |x, y| image::Rgb([(x * 30) as u8, (y * 40) as u8, 7]));
        let half = scaled(&full, (4, 3));
        assert_eq!(half.dimensions(), (4, 3));
        assert_eq!(half.get_pixel(1, 2).0, [7, 180, 75, 255]);
        for (x, y, pixel) in scaled(&full, (8, 6)).enumerate_pixels() {
            let [r, g, b] = full.get_pixel(x, y).0;
            assert_eq!(pixel.0, [b, g, r, 255]);
        }
    }

    #[test]
    fn the_embedded_picture_is_the_size_it_is_said_to_be() {
        assert_eq!(decode().map(|p| p.dimensions()), Some(FULL));
    }
}
