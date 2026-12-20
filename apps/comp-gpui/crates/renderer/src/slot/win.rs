use std::collections::VecDeque;
use std::os::windows::io::{FromRawHandle, OwnedHandle};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};

use anyhow::{Context as _, Result};
use bevy::render::renderer::{RenderDevice, RenderQueue};
use wgpu::hal;
use windows::Win32::Foundation::GENERIC_ALL;
use windows::Win32::Graphics::Direct3D12::{
    D3D12_HEAP_FLAG_SHARED, D3D12_HEAP_PROPERTIES, D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_DESC,
    D3D12_RESOURCE_DIMENSION_TEXTURE2D, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
    D3D12_RESOURCE_FLAG_ALLOW_SIMULTANEOUS_ACCESS, D3D12_RESOURCE_STATE_COMMON,
    D3D12_TEXTURE_LAYOUT_UNKNOWN, ID3D12Device, ID3D12Resource,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::core::HSTRING;

use super::{FORMAT, Slot};
use crate::d3d12::FenceWaiter;

const NOT_D3D12: &str = "the host can only open Direct3D 12 textures, and the renderer is not \
                         running on Direct3D 12 (unset WGPU_BACKEND)";

/// Closed handles kept open a little longer: two rings.
const RETIRED_HANDLES: usize = 8;

/// The named handle the host opens the texture by.
pub struct Share(Option<OwnedHandle>);

impl Drop for Share {
    // A name dies with its last handle. The host may only now be opening a slot of a ring that a
    // resize just replaced, and it shows a hole until the next frame if that fails.
    fn drop(&mut self) {
        static RETIRED: Mutex<VecDeque<OwnedHandle>> = Mutex::new(VecDeque::new());
        let mut retired = RETIRED.lock().unwrap();
        retired.extend(self.0.take());
        while retired.len() > RETIRED_HANDLES {
            retired.pop_front();
        }
    }
}

pub fn create(
    device: &RenderDevice,
    view: u32,
    generation: u32,
    width: u32,
    height: u32,
) -> Result<Slot> {
    // The host puts the id into the slot's name. Never repeating one keeps a view that is closed
    // and opened again, whose generations restart, off the names the host still has open.
    static NEXT_ID: AtomicU32 = AtomicU32::new(0);
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let name =
        protocol::shared_texture::windows_slot_name(std::process::id(), view, generation, id);

    let device = device.wgpu_device();
    let raw_device = unsafe { device.as_hal::<hal::api::Dx12>() }
        .context(NOT_D3D12)?
        .raw_device()
        .clone();
    let resource = create_resource(&raw_device, width, height)
        .with_context(|| format!("creating the {width}x{height} shared texture {name}"))?;
    let handle = unsafe {
        raw_device.CreateSharedHandle(&resource, None, GENERIC_ALL.0, &HSTRING::from(&name))
    }
    .with_context(|| format!("sharing the {width}x{height} texture as {name}"))?;
    let share = Share(Some(unsafe { OwnedHandle::from_raw_handle(handle.0) }));

    let size = wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    };
    let texture = unsafe {
        device.create_texture_from_hal::<hal::api::Dx12>(
            hal::dx12::Device::texture_from_raw(
                resource,
                FORMAT,
                wgpu::TextureDimension::D2,
                size,
                1,
                1,
            ),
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
            // COMMON to wgpu's Direct3D 12 backend, which is the state the resource starts in.
            wgpu::TextureUses::UNINITIALIZED,
        )
    };
    Ok(Slot {
        texture: texture.into(),
        id,
        _share: share,
    })
}

fn create_resource(
    device: &ID3D12Device,
    width: u32,
    height: u32,
) -> windows::core::Result<ID3D12Resource> {
    let mut resource = None;
    unsafe {
        device.CreateCommittedResource(
            &D3D12_HEAP_PROPERTIES {
                Type: D3D12_HEAP_TYPE_DEFAULT,
                ..Default::default()
            },
            D3D12_HEAP_FLAG_SHARED,
            &D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                Width: width.into(),
                Height: height,
                DepthOrArraySize: 1,
                MipLevels: 1,
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
                // Nothing here renders to it: Direct3D 11 only opens textures that allow it.
                Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET
                    | D3D12_RESOURCE_FLAG_ALLOW_SIMULTANEOUS_ACCESS,
                ..Default::default()
            },
            D3D12_RESOURCE_STATE_COMMON,
            None,
            &mut resource,
        )?;
    }
    resource.ok_or_else(windows::core::Error::empty)
}

/// Ends the copy into a slot by putting it back into COMMON.
///
/// A simultaneous-access texture falls back to COMMON by itself after every submission, which
/// wgpu's state tracking knows nothing about: left alone it would go on believing in COPY_DEST,
/// and stay right only because COMMON is promoted to that again. With the transition recorded,
/// wgpu's idea and Direct3D's agree at both ends of every submission, and so does the state the
/// host's Direct3D 11 device expects. PRESENT is wgpu's other name for COMMON.
pub fn release_to_host(encoder: &mut wgpu::CommandEncoder, slot: &wgpu::Texture) {
    encoder.transition_resources(
        std::iter::empty(),
        std::iter::once(wgpu::wgt::TextureTransition {
            texture: slot,
            selector: None,
            state: wgpu::TextureUses::PRESENT,
        }),
    );
}

pub fn notify_when_drawn(
    queue: &RenderQueue,
    _slots: &[&Slot],
    on_done: impl Fn() + Send + Sync + 'static,
) -> Result<()> {
    static WAITER: OnceLock<Mutex<FenceWaiter>> = OnceLock::new();
    let queue = unsafe { queue.as_hal::<hal::api::Dx12>() }.context(NOT_D3D12)?;
    let queue = queue.as_raw();
    let waiter = match WAITER.get() {
        Some(waiter) => waiter,
        None => {
            let waiter = FenceWaiter::new(queue)?;
            WAITER.get_or_init(|| Mutex::new(waiter))
        }
    };
    waiter.lock().unwrap().notify(queue, Box::new(on_done))
}
