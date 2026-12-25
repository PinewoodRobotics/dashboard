use std::ptr::NonNull;

use anyhow::{Context as _, Result};
use bevy::render::renderer::{RenderDevice, RenderQueue};
use block2::RcBlock;
use objc2::runtime::ProtocolObject;
use objc2_core_foundation::{CFBoolean, CFDictionary, CFNumber, CFRetained, CFString, CFType};
use objc2_io_surface::{
    IOSurfaceRef, kIOSurfaceBytesPerElement, kIOSurfaceHeight, kIOSurfacePixelFormat,
    kIOSurfaceWidth,
};
use objc2_metal::{
    MTLBlitCommandEncoder, MTLCommandBuffer, MTLCommandEncoder, MTLCommandQueue, MTLDevice,
    MTLOrigin, MTLPixelFormat, MTLResourceOptions, MTLSize, MTLStorageMode, MTLTextureDescriptor,
    MTLTextureType, MTLTextureUsage,
};
use wgpu::hal;

use super::{FORMAT, Slot};

const FOURCC_BGRA: u32 = u32::from_be_bytes(*b"BGRA");

// CoreVideo refuses 'RGBA' IOSurfaces, so the surface is tagged 'BGRA' and the host marks its
// CVPixelBuffer as holding RGBA bytes. kIOSurfaceIsGlobal is deprecated, yet it is what lets the
// host resolve the id with IOSurfaceLookup.
#[allow(deprecated)]
fn create_surface(width: u32, height: u32) -> Result<CFRetained<IOSurfaceRef>> {
    let w = CFNumber::new_i32(width as i32);
    let h = CFNumber::new_i32(height as i32);
    let bytes_per_element = CFNumber::new_i32(4);
    let format = CFNumber::new_i32(FOURCC_BGRA as i32);
    let keys: [&CFString; 5] = unsafe {
        [
            kIOSurfaceWidth,
            kIOSurfaceHeight,
            kIOSurfaceBytesPerElement,
            kIOSurfacePixelFormat,
            objc2_io_surface::kIOSurfaceIsGlobal,
        ]
    };
    let values: [&CFType; 5] = [&w, &h, &bytes_per_element, &format, CFBoolean::new(true)];
    let properties = CFDictionary::from_slices(&keys, &values);
    unsafe { IOSurfaceRef::new(properties.as_opaque()) }.context("IOSurfaceCreate failed")
}

pub fn create(
    device: &RenderDevice,
    _view: u32,
    _generation: u32,
    width: u32,
    height: u32,
) -> Result<Slot> {
    let surface = create_surface(width, height)?;
    let descriptor = MTLTextureDescriptor::new();
    unsafe {
        descriptor.setWidth(width as usize);
        descriptor.setHeight(height as usize);
    }
    descriptor.setPixelFormat(MTLPixelFormat::RGBA8Unorm);
    descriptor.setStorageMode(MTLStorageMode::Shared);
    // wgpu copies an sRGB source through an sRGB view of the destination.
    descriptor.setUsage(MTLTextureUsage::ShaderRead | MTLTextureUsage::PixelFormatView);

    let device = device.wgpu_device();
    let raw = unsafe { device.as_hal::<hal::api::Metal>() }
        .context("the renderer is not running on Metal")?
        .raw_device()
        .newTextureWithDescriptor_iosurface_plane(&descriptor, &surface, 0)
        .context("no Metal texture over the IOSurface")?;
    let size = wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    };
    let texture = unsafe {
        let texture = hal::metal::Device::texture_from_raw(
            raw,
            FORMAT,
            MTLTextureType::Type2D,
            1,
            1,
            hal::CopyExtent {
                width,
                height,
                depth: 1,
            },
            None,
        );
        device.create_texture_from_hal::<hal::api::Metal>(
            texture,
            &wgpu::TextureDescriptor {
                label: Some("shared_slot"),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: FORMAT,
                usage: wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            },
            wgpu::TextureUses::UNINITIALIZED,
        )
    };
    Ok(Slot {
        texture: texture.into(),
        id: surface.id(),
    })
}

pub fn notify_when_drawn(
    queue: &RenderQueue,
    slots: &[&Slot],
    on_done: impl Fn() + Send + Sync + 'static,
) -> Result<()> {
    let queue = unsafe { queue.as_hal::<hal::api::Metal>() }
        .context("the renderer is not running on Metal")?;
    let command_buffer = queue
        .as_raw()
        .commandBuffer()
        .context("no Metal command buffer")?;
    // Metal may overlap command buffers that share no resources, so an empty one could complete
    // early. Reading one pixel of each slot makes this one wait for the copies into them.
    let pixels = command_buffer
        .device()
        .newBufferWithLength_options(
            PIXEL_STRIDE * slots.len().max(1),
            MTLResourceOptions::StorageModePrivate,
        )
        .context("no Metal buffer")?;
    let blit = command_buffer
        .blitCommandEncoder()
        .context("no Metal blit encoder")?;
    for (index, slot) in slots.iter().enumerate() {
        let texture = unsafe { slot.texture.as_hal::<hal::api::Metal>() }
            .context("the slot is not a Metal texture")?;
        unsafe {
            blit.copyFromTexture_sourceSlice_sourceLevel_sourceOrigin_sourceSize_toBuffer_destinationOffset_destinationBytesPerRow_destinationBytesPerImage(
                texture.raw_handle(),
                0,
                0,
                MTLOrigin { x: 0, y: 0, z: 0 },
                MTLSize { width: 1, height: 1, depth: 1 },
                &pixels,
                PIXEL_STRIDE * index,
                PIXEL_STRIDE,
                PIXEL_STRIDE,
            );
        }
    }
    blit.endEncoding();
    let block = RcBlock::new(move |_: NonNull<ProtocolObject<dyn MTLCommandBuffer>>| on_done());
    unsafe { command_buffer.addCompletedHandler(RcBlock::as_ptr(&block)) };
    command_buffer.commit();
    Ok(())
}

const PIXEL_STRIDE: usize = 256;
