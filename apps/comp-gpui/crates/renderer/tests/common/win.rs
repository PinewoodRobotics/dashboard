use protocol::shared_texture::windows_slot_name;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_0};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ,
    D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
    D3D11CreateDevice, ID3D11Device, ID3D11Device1, ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_SHARED_RESOURCE_READ, IDXGIAdapter, IDXGIFactory1,
};
use windows::core::{HSTRING, Interface};

use super::{Image, Ring};

thread_local! {
    static GPU: (ID3D11Device, ID3D11DeviceContext) = open_gpu();
}

/// The adapter GPUI draws on.
fn open_gpu() -> (ID3D11Device, ID3D11DeviceContext) {
    let (mut device, mut context) = (None, None);
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().unwrap();
        let adapter: IDXGIAdapter = factory.EnumAdapters(0).unwrap();
        D3D11CreateDevice(
            &adapter,
            D3D_DRIVER_TYPE_UNKNOWN,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            Some(&[D3D_FEATURE_LEVEL_11_0]),
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )
        .unwrap();
    }
    (device.unwrap(), context.unwrap())
}

pub fn read(ring: &Ring, slot: u32) -> Image {
    let id = ring.ids[slot as usize];
    let name = windows_slot_name(ring.producer_pid, ring.view, ring.generation, id);
    GPU.with(|(device, context)| unsafe {
        let shared: ID3D11Texture2D = device
            .cast::<ID3D11Device1>()
            .unwrap()
            .OpenSharedResourceByName(&HSTRING::from(&name), DXGI_SHARED_RESOURCE_READ.0)
            .unwrap_or_else(|error| panic!("opening {name}: {error}"));
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        shared.GetDesc(&mut desc);
        let (width, height) = (desc.Width, desc.Height);
        let mut staging = None;
        device
            .CreateTexture2D(
                &D3D11_TEXTURE2D_DESC {
                    Usage: D3D11_USAGE_STAGING,
                    BindFlags: 0,
                    CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                    MiscFlags: 0,
                    ..desc
                },
                None,
                Some(&mut staging),
            )
            .unwrap();
        let staging = staging.unwrap();
        context.CopyResource(&staging, &shared);
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        context
            .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .unwrap();
        let mut rgba = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height {
            let row = mapped
                .pData
                .cast::<u8>()
                .add((y * mapped.RowPitch) as usize);
            rgba.extend_from_slice(std::slice::from_raw_parts(row, width as usize * 4));
        }
        context.Unmap(&staging, 0);
        Image {
            width,
            height,
            rgba,
        }
    })
}
