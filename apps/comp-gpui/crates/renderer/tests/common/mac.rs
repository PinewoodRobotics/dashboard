use std::ptr;

use objc2_io_surface::{IOSurfaceLockOptions, IOSurfaceRef};

use super::{Image, Ring};

pub fn read(ring: &Ring, slot: u32) -> Image {
    let surface =
        IOSurfaceRef::lookup(ring.ids[slot as usize]).expect("the slot's IOSurface is not global");
    let (width, height) = (surface.width(), surface.height());
    let mut rgba = Vec::with_capacity(width * height * 4);
    unsafe {
        surface.lock(IOSurfaceLockOptions::ReadOnly, ptr::null_mut());
        let base = surface.base_address().as_ptr().cast::<u8>();
        for y in 0..height {
            let row = base.add(y * surface.bytes_per_row());
            rgba.extend_from_slice(std::slice::from_raw_parts(row, width * 4));
        }
        surface.unlock(IOSurfaceLockOptions::ReadOnly, ptr::null_mut());
    }
    Image {
        width: width as u32,
        height: height as u32,
        rgba,
    }
}
