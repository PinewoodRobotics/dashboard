//! Picks the GPU, shader compiler and debug layer for Direct3D 12, and waits for its GPU work.

use std::collections::HashSet;
use std::ffi::c_void;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock, mpsc};

use anyhow::{Context as _, Result, bail};
use bevy::app::App;
use bevy::ecs::system::Local;
use bevy::render::render_resource::{
    LoadOp, Operations, RenderPassColorAttachment, RenderPassDescriptor, TextureId,
};
use bevy::render::renderer::{RenderContext, RenderDevice, ViewQuery};
use bevy::render::settings::{Backends, Dx12Compiler, InstanceFlags, WgpuFeatures, WgpuSettings};
use bevy::render::view::ViewTarget;
use wgpu::hal;
use windows::Win32::Foundation::{CloseHandle, LUID};
use windows::Win32::Graphics::Direct3D12::{
    D3D12_FENCE_FLAG_NONE, D3D12_MESSAGE_CALLBACK_FLAG_NONE, D3D12_MESSAGE_CATEGORY,
    D3D12_MESSAGE_ID, D3D12_MESSAGE_SEVERITY, D3D12_MESSAGE_SEVERITY_CORRUPTION,
    D3D12_MESSAGE_SEVERITY_ERROR, D3D12_MESSAGE_SEVERITY_MESSAGE, D3D12_MESSAGE_SEVERITY_WARNING,
    ID3D12CommandQueue, ID3D12Device, ID3D12Fence, ID3D12InfoQueue1,
};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};
use windows::Win32::Media::timeBeginPeriod;
use windows::Win32::System::LibraryLoader::LoadLibraryW;
use windows::Win32::System::Threading::{
    CreateEventW, GetCurrentProcess, GetCurrentThread, INFINITE,
    PROCESS_POWER_THROTTLING_CURRENT_VERSION, PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
    PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION, PROCESS_POWER_THROTTLING_STATE,
    ProcessPowerThrottling, SetProcessInformation, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL,
    WaitForSingleObject,
};
use windows::core::{HSTRING, Interface, PCSTR, s};

use crate::debug_log::{DebugLog, Severity};

const SUMMARY_EVERY: u64 = 500;
/// Vendor and device. DXGI does not set its software flag when this is the only adapter.
const BASIC_RENDER_DRIVER: (u32, u32) = (0x1414, 0x8c);

static DEBUG_LAYER: AtomicBool = AtomicBool::new(false);
static DEBUG_LOG: OnceLock<Mutex<DebugLog>> = OnceLock::new();
static CALLBACK_WORKS: AtomicBool = AtomicBool::new(false);

/// Call before the engine starts; the layer cannot be turned on for a device that exists.
pub fn enable_debug_layer() {
    DEBUG_LAYER.store(true, Ordering::Relaxed);
}

pub fn settings() -> WgpuSettings {
    let mut settings = WgpuSettings {
        dx12_shader_compiler: shader_compiler(),
        // On a PC with two GPUs, textures only open on the one that made them.
        adapter_name: host_adapter().map(|host| host.name),
        // Bevy's standard material asks for more samplers than Direct3D 12 allows to be bindless,
        // but an extension without samplers stays bindless, and their bindings no longer match.
        disabled_features: Some(WgpuFeatures::TEXTURE_BINDING_ARRAY),
        ..WgpuSettings::default()
    };
    if Backends::from_env().is_none() {
        settings.backends = Some(Backends::DX12);
    }
    if DEBUG_LAYER.load(Ordering::Relaxed) {
        settings.instance_flags |= InstanceFlags::VALIDATION | InstanceFlags::DEBUG;
    }
    settings
}

/// Bevy looks for the compiler in the current folder and takes the much slower FXC without a word
/// when it is not there.
fn shader_compiler() -> Dx12Compiler {
    match Dx12Compiler::from_env() {
        None | Some(Dx12Compiler::Auto | Dx12Compiler::DynamicDxc { .. }) => {}
        Some(chosen) => {
            eprintln!("renderer: shader compiler {chosen:?}, from WGPU_DX12_COMPILER");
            return chosen;
        }
    }
    let path = std::env::current_exe()
        .unwrap_or_default()
        .with_file_name("dxcompiler.dll");
    match load_compiler(&path) {
        Ok(()) => {
            eprintln!("renderer: shader compiler DXC, {}", path.display());
            Dx12Compiler::DynamicDxc {
                dxc_path: path.to_string_lossy().into_owned(),
            }
        }
        Err(error) => {
            eprintln!("renderer: shader compiler FXC, which starts slower: {error:#}");
            Dx12Compiler::Fxc
        }
    }
}

// wgpu reports a compiler that does not load as having found no GPU.
fn load_compiler(path: &Path) -> Result<()> {
    if !path.exists() {
        bail!("there is no {}", path.display());
    }
    unsafe { LoadLibraryW(&HSTRING::from(path)) }.with_context(|| {
        format!(
            "{} does not load; it must be the {} build",
            path.display(),
            std::env::consts::ARCH
        )
    })?;
    Ok(())
}

struct HostAdapter {
    name: String,
    luid: LUID,
    is_software: bool,
}

/// The adapter GPUI draws on: the first one.
fn host_adapter() -> Option<HostAdapter> {
    let desc = unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
        factory.EnumAdapters1(0).ok()?.GetDesc1().ok()?
    };
    Some(HostAdapter {
        name: String::from_utf16_lossy(&desc.Description)
            .trim_end_matches('\0')
            .to_string(),
        luid: desc.AdapterLuid,
        is_software: (desc.VendorId, desc.DeviceId) == BASIC_RENDER_DRIVER,
    })
}

/// Checks that the engine got what [`settings`] asked for.
pub fn check(app: &App) -> Result<()> {
    let device = app.world().resource::<RenderDevice>().wgpu_device();
    let Some(device) = (unsafe { device.as_hal::<hal::api::Dx12>() }) else {
        // Slots report it when a view opens; without one the engine works.
        return Ok(());
    };
    let device = device.raw_device();
    let luid = unsafe { device.GetAdapterLuid() };
    // The software GPU gets a new id from every factory, and shares all the same.
    if let Some(host) = host_adapter()
        && !host.is_software
        && host.luid != luid
    {
        eprintln!(
            "renderer: drawing on another GPU than the host, which uses {}; \
             the host will fail to open the frames",
            host.name
        );
    }
    if DEBUG_LAYER.load(Ordering::Relaxed) {
        watch_debug_layer(device)?;
    }
    Ok(())
}

fn watch_debug_layer(device: &ID3D12Device) -> Result<()> {
    let queue: ID3D12InfoQueue1 = device.cast().context(
        "--debug-layer: the Direct3D 12 debug layer is not running; it needs Windows 11 and, as \
         administrator, `Add-WindowsCapability -Online -Name Tools.Graphics.DirectX~~~~0.0.1.0`",
    )?;
    DEBUG_LOG.get_or_init(Mutex::default);
    let mut cookie = 0;
    unsafe {
        queue.RegisterMessageCallback(
            Some(on_debug_message),
            D3D12_MESSAGE_CALLBACK_FLAG_NONE,
            std::ptr::null_mut(),
            &mut cookie,
        )?;
        queue.AddApplicationMessage(D3D12_MESSAGE_SEVERITY_MESSAGE, s!("comp-renderer"))?;
    }
    // Otherwise a silent log could mean that nothing listens.
    if cookie == 0 || !CALLBACK_WORKS.load(Ordering::Relaxed) {
        bail!("--debug-layer: the Direct3D 12 debug layer does not deliver its messages");
    }
    eprintln!("renderer: d3d12 debug layer on, a test message came through");
    Ok(())
}

unsafe extern "system" fn on_debug_message(
    _category: D3D12_MESSAGE_CATEGORY,
    severity: D3D12_MESSAGE_SEVERITY,
    id: D3D12_MESSAGE_ID,
    text: PCSTR,
    _context: *mut c_void,
) {
    CALLBACK_WORKS.store(true, Ordering::Relaxed);
    let severity = match severity {
        D3D12_MESSAGE_SEVERITY_CORRUPTION | D3D12_MESSAGE_SEVERITY_ERROR => Severity::Error,
        D3D12_MESSAGE_SEVERITY_WARNING => Severity::Warning,
        _ => Severity::Other,
    };
    let text = if text.is_null() {
        Default::default()
    } else {
        String::from_utf8_lossy(unsafe { text.as_bytes() })
    };
    if let Some(log) = DEBUG_LOG.get()
        && let Some(line) = log.lock().unwrap().record(severity, id.0, &text)
    {
        eprintln!("renderer: {line}");
    }
}

/// The multisampled pass resolves into the main texture before anything else is written there.
/// Direct3D wants new memory cleared before that (error 1422), and wgpu does not do it.
pub fn clear_new_main_textures(
    view: ViewQuery<&ViewTarget>,
    mut cleared: Local<HashSet<TextureId>>,
    mut context: RenderContext,
) {
    let target = view.into_inner();
    for (texture, view) in [
        (target.main_texture(), target.main_texture_view()),
        (
            target.main_texture_other(),
            target.main_texture_other_view(),
        ),
    ] {
        if cleared.insert(texture.id()) {
            context
                .command_encoder()
                .begin_render_pass(&RenderPassDescriptor {
                    label: Some("clear_new_main_texture"),
                    color_attachments: &[Some(RenderPassColorAttachment {
                        view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: Operations {
                            load: LoadOp::Clear(Default::default()),
                            ..Default::default()
                        },
                    })],
                    ..Default::default()
                });
        }
    }
}

/// Windows slows down processes without a visible window and wakes their timers only every
/// 15.6 ms, which a 60 fps view cannot be paced with.
pub fn keep_full_speed() {
    let throttling = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED
            | PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION,
        StateMask: 0,
    };
    unsafe {
        timeBeginPeriod(1);
        let _ = SetProcessInformation(
            GetCurrentProcess(),
            ProcessPowerThrottling,
            (&raw const throttling).cast(),
            size_of_val(&throttling) as u32,
        );
    }
}

/// Above the normal threads of other processes, which Windows would otherwise give the same
/// turns.
pub fn favor_this_thread() {
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
    }
}

type Job = Box<dyn Fn() + Send>;

/// Runs jobs, in order, once the GPU has finished what was submitted before them.
pub struct FenceWaiter {
    fence: ID3D12Fence,
    value: u64,
    jobs: mpsc::Sender<(u64, Job)>,
}

impl FenceWaiter {
    pub fn new(queue: &ID3D12CommandQueue) -> Result<Self> {
        let mut device: Option<ID3D12Device> = None;
        unsafe { queue.GetDevice(&mut device) }.context("the queue has no device")?;
        let device = device.context("the queue has no device")?;
        let fence: ID3D12Fence =
            unsafe { device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.context("CreateFence")?;
        let (jobs, pending) = mpsc::channel::<(u64, Job)>();
        let waiting_on = fence.clone();
        std::thread::Builder::new()
            .name("slot-fence".into())
            .spawn(move || {
                favor_this_thread();
                if let Err(error) = wait_for_jobs(&device, &waiting_on, pending) {
                    // The supervisor in the host starts a new process.
                    eprintln!("renderer: exiting, {error:#}");
                    std::process::exit(1);
                }
            })?;
        Ok(Self {
            fence,
            value: 0,
            jobs,
        })
    }

    pub fn notify(&mut self, queue: &ID3D12CommandQueue, job: Job) -> Result<()> {
        self.value += 1;
        unsafe { queue.Signal(&self.fence, self.value) }
            .context("signaling the end of a frame on the GPU queue")?;
        self.jobs
            .send((self.value, job))
            .ok()
            .context("the fence thread is gone")
    }
}

fn wait_for_jobs(
    device: &ID3D12Device,
    fence: &ID3D12Fence,
    pending: mpsc::Receiver<(u64, Job)>,
) -> Result<()> {
    let event = unsafe { CreateEventW(None, false, false, None) }.context("CreateEvent")?;
    for (value, job) in pending {
        unsafe {
            if fence.GetCompletedValue() < value {
                fence
                    .SetEventOnCompletion(value, event)
                    .context("waiting for the GPU")?;
                WaitForSingleObject(event, INFINITE);
            }
            // A lost device completes every fence with this value.
            if fence.GetCompletedValue() == u64::MAX {
                device
                    .GetDeviceRemovedReason()
                    .context("the GPU driver dropped the Direct3D 12 device")?;
                bail!("the Direct3D 12 device is gone");
            }
        }
        job();
        if let Some(log) = DEBUG_LOG.get()
            && value % SUMMARY_EVERY == 0
        {
            eprintln!("renderer: {}", log.lock().unwrap().summary(value));
        }
    }
    unsafe { CloseHandle(event) }?;
    Ok(())
}
