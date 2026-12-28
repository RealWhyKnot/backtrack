use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use parking_lot::Mutex;
use windows::Foundation::{TimeSpan, TypedEventHandler};
use windows::Graphics::Capture::{
    Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureAccess,
    GraphicsCaptureAccessKind, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct3D11::{D3D11_TEXTURE2D_DESC, ID3D11Texture2D};
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::Win32::System::WinRT::Direct3D11::IDirect3DDxgiInterfaceAccess;
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::core::{IInspectable, Interface};

use crate::hdr::CaptureFormat;

use crate::Target;
use crate::win::dxgi::monitor_of;
use crate::win::sys::Event;

const BUFFERS: i32 = 2;
const MIN_UPDATE_HNS: i64 = 10_000;
const PARKED_INTERVAL: TimeSpan = TimeSpan {
    duration: 10_000_000,
};
const ACCESS_WAIT: Duration = Duration::from_secs(5);

fn pixel_format(format: CaptureFormat) -> DirectXPixelFormat {
    match format {
        CaptureFormat::Bgra8Sdr => DirectXPixelFormat::B8G8R8A8UIntNormalized,
        CaptureFormat::Rgba16FloatHdr => DirectXPixelFormat::R16G16B16A16Float,
    }
}

pub(super) fn create_item(target: Target) -> windows::core::Result<GraphicsCaptureItem> {
    let interop = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
    match target {
        // SAFETY: CreateForWindow only reads the handle and fails for a window that is gone.
        Target::Window(hwnd) => unsafe {
            interop.CreateForWindow(HWND(std::ptr::without_provenance_mut(hwnd.cast_unsigned())))
        },
        Target::Monitor(_) | Target::PrimaryMonitor => {
            let monitor: HMONITOR = monitor_of(target);
            // SAFETY: `monitor` came from the monitor enumeration and CreateForMonitor fails if it is gone.
            unsafe { interop.CreateForMonitor(monitor) }
        }
    }
}

pub(super) fn item_size(item: &GraphicsCaptureItem) -> (u32, u32) {
    item.Size().map_or((0, 0), |size| {
        (
            size.Width.max(0).cast_unsigned(),
            size.Height.max(0).cast_unsigned(),
        )
    })
}

fn request_borderless_once() {
    static ASKED: OnceLock<()> = OnceLock::new();
    ASKED.get_or_init(|| {
        let Ok(op) =
            GraphicsCaptureAccess::RequestAccessAsync(GraphicsCaptureAccessKind::Borderless)
        else {
            return;
        };
        let Ok(done) = Event::manual().map(Arc::new) else {
            return;
        };
        let signal = Arc::clone(&done);
        if op.when(move |_| signal.set()).is_err() {
            return;
        }
        if !done.wait(ACCESS_WAIT) {
            tracing::warn!(
                "borderless capture request gave no answer in {} s",
                ACCESS_WAIT.as_secs()
            );
            let _ = op.Cancel();
        }
    });
}

struct AgileDevice(IDirect3DDevice);

// SAFETY: WinRT Direct3D devices are agile, so they can move between threads.
unsafe impl Send for AgileDevice {}
// SAFETY: WinRT Direct3D devices are agile, so calls from any thread are allowed.
unsafe impl Sync for AgileDevice {}

struct Sizing {
    pool: SizeInt32,
    refused: Option<SizeInt32>,
}

impl Sizing {
    fn should_recreate(&mut self, content: SizeInt32) -> bool {
        if content == self.pool {
            self.refused = None;
            return false;
        }
        content.Width > 0 && content.Height > 0 && self.refused != Some(content)
    }
}

struct Shared {
    latest: Mutex<Option<Direct3D11CaptureFrame>>,
    sizing: Mutex<Sizing>,
    device: Mutex<AgileDevice>,
    format: DirectXPixelFormat,
    parked: AtomicBool,
    closed: AtomicBool,
    arrived: AtomicU64,
    resized: AtomicU64,
}

pub(super) struct CapturedFrame {
    pub frame: Direct3D11CaptureFrame,
    pub texture: ID3D11Texture2D,
    pub content: (u32, u32),
}

impl CapturedFrame {
    pub(super) fn release(self) {
        drop(self);
    }
}

impl Drop for CapturedFrame {
    fn drop(&mut self) {
        let _ = self.frame.Close();
    }
}

pub(super) struct CaptureFeatures {
    pub border_off: bool,
    pub cursor_setting: bool,
    pub min_interval: bool,
}

struct Live {
    target: Target,
    format: CaptureFormat,
    item: GraphicsCaptureItem,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    shared: Arc<Shared>,
    frame_token: i64,
    closed_token: i64,
}

// SAFETY: the session and frame pool are WinRT agile objects, and the parked value is only touched under the mutex.
unsafe impl Send for Live {}

static PARKED: Mutex<Option<Live>> = Mutex::new(None);

fn interval() -> TimeSpan {
    TimeSpan {
        duration: MIN_UPDATE_HNS,
    }
}

fn pool_size_of(item: &GraphicsCaptureItem) -> windows::core::Result<SizeInt32> {
    let size = item.Size()?;
    Ok(SizeInt32 {
        Width: size.Width.max(1),
        Height: size.Height.max(1),
    })
}

impl Live {
    fn open(
        target: Target,
        item: GraphicsCaptureItem,
        device: &IDirect3DDevice,
        format: CaptureFormat,
    ) -> windows::core::Result<Live> {
        let pool_size = pool_size_of(&item)?;
        let dx_format = pixel_format(format);
        let pool =
            Direct3D11CaptureFramePool::CreateFreeThreaded(device, dx_format, BUFFERS, pool_size)?;
        let session = pool.CreateCaptureSession(&item)?;
        let shared = Arc::new(Shared {
            latest: Mutex::new(None),
            sizing: Mutex::new(Sizing {
                pool: pool_size,
                refused: None,
            }),
            device: Mutex::new(AgileDevice(device.clone())),
            format: dx_format,
            parked: AtomicBool::new(false),
            closed: AtomicBool::new(false),
            arrived: AtomicU64::new(0),
            resized: AtomicU64::new(0),
        });
        let handler_shared = Arc::clone(&shared);
        let frame_token = pool.FrameArrived(&TypedEventHandler::<
            Direct3D11CaptureFramePool,
            IInspectable,
        >::new(move |pool, _| {
            let Some(pool) = pool.as_ref() else {
                return Ok(());
            };
            bt_core::win::guard_callback("frame arrived", (), || on_frame(pool, &handler_shared));
            Ok(())
        }))?;
        let closed_shared = Arc::clone(&shared);
        let closed_token = item.Closed(
            &TypedEventHandler::<GraphicsCaptureItem, IInspectable>::new(move |_, _| {
                closed_shared.closed.store(true, Ordering::Release);
                Ok(())
            }),
        )?;
        Ok(Live {
            target,
            format,
            item,
            pool,
            session,
            shared,
            frame_token,
            closed_token,
        })
    }

    fn configure(&self, cursor: bool) -> CaptureFeatures {
        CaptureFeatures {
            border_off: self.session.SetIsBorderRequired(false).is_ok(),
            cursor_setting: self.session.SetIsCursorCaptureEnabled(cursor).is_ok(),
            min_interval: self.session.SetMinUpdateInterval(interval()).is_ok(),
        }
    }

    fn drop_latest(&self) {
        if let Some(frame) = self.shared.latest.lock().take() {
            let _ = frame.Close();
        }
    }

    fn drain(&self) {
        while let Ok(frame) = self.pool.TryGetNextFrame() {
            let _ = frame.Close();
        }
    }

    fn park(&self) -> windows::core::Result<()> {
        self.shared.parked.store(true, Ordering::Release);
        self.drop_latest();
        self.drain();
        self.session.SetMinUpdateInterval(PARKED_INTERVAL)
    }

    fn resume(&self) {
        self.drop_latest();
        self.drain();
        self.shared.parked.store(false, Ordering::Release);
    }

    fn closed(&self) -> bool {
        self.shared.closed.load(Ordering::Acquire)
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        let _ = self.pool.RemoveFrameArrived(self.frame_token);
        let _ = self.item.RemoveClosed(self.closed_token);
        self.drop_latest();
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

fn unpark(target: Target, device: &IDirect3DDevice, format: CaptureFormat) -> Option<Live> {
    let live = PARKED.lock().take()?;
    if live.target != target
        || live.format != format
        || live.closed()
        || live.shared.device.lock().0 != *device
    {
        return None;
    }
    live.resume();
    Some(live)
}

pub(super) struct Capture {
    live: Option<Live>,
    pub features: CaptureFeatures,
    pub format: CaptureFormat,
}

impl Capture {
    pub(super) fn start(
        target: Target,
        item: GraphicsCaptureItem,
        device: &IDirect3DDevice,
        cursor: bool,
        requested_format: CaptureFormat,
    ) -> windows::core::Result<Capture> {
        let live = if let Some(live) = unpark(target, device, requested_format) {
            live
        } else {
            request_borderless_once();
            match Live::open(target, item.clone(), device, requested_format)
                .and_then(|opened| opened.session.StartCapture().map(|()| opened))
            {
                Ok(opened) => opened,
                Err(error) if requested_format.is_hdr() => {
                    tracing::warn!(
                        "HDR FP16 capture start failed ({error}); falling back to BGRA8"
                    );
                    let opened = Live::open(target, item, device, CaptureFormat::Bgra8Sdr)?;
                    opened.session.StartCapture()?;
                    opened
                }
                Err(error) => return Err(error),
            }
        };
        let active_format = live.format;
        let features = live.configure(cursor);
        Ok(Capture {
            live: Some(live),
            features,
            format: active_format,
        })
    }

    fn shared(&self) -> Option<&Shared> {
        self.live.as_ref().map(|live| live.shared.as_ref())
    }

    pub(super) fn take_latest(&self) -> Option<CapturedFrame> {
        let frame = self.shared()?.latest.lock().take()?;
        let content = frame.ContentSize().map_or((1, 1), |size| {
            (
                size.Width.max(1).cast_unsigned(),
                size.Height.max(1).cast_unsigned(),
            )
        });
        let texture = frame
            .Surface()
            .and_then(|surface| surface.cast::<IDirect3DDxgiInterfaceAccess>())
            // SAFETY: the frame's surface is a Direct3D 11 texture, which GetInterface returns.
            .and_then(|access| unsafe { access.GetInterface::<ID3D11Texture2D>() })
            .ok()
            .filter(|texture| {
                let mut desc = D3D11_TEXTURE2D_DESC::default();
                // SAFETY: `desc` is a writable local.
                unsafe { texture.GetDesc(&raw mut desc) };
                desc.Width > 1 || desc.Height > 1
            });
        if let Some(texture) = texture {
            Some(CapturedFrame {
                frame,
                texture,
                content,
            })
        } else {
            let _ = frame.Close();
            None
        }
    }

    pub(super) fn closed(&self) -> bool {
        self.shared()
            .is_none_or(|shared| shared.closed.load(Ordering::Acquire))
    }

    pub(super) fn frames_arrived(&self) -> u64 {
        self.shared()
            .map_or(0, |shared| shared.arrived.load(Ordering::Relaxed))
    }

    pub(super) fn resizes(&self) -> u64 {
        self.shared()
            .map_or(0, |shared| shared.resized.load(Ordering::Relaxed))
    }
}

fn on_frame(pool: &Direct3D11CaptureFramePool, shared: &Shared) {
    let Ok(frame) = pool.TryGetNextFrame() else {
        return;
    };
    if shared.parked.load(Ordering::Acquire) {
        let _ = frame.Close();
        return;
    }
    shared.arrived.fetch_add(1, Ordering::Relaxed);
    if let Ok(content) = frame.ContentSize() {
        let mut sizing = shared.sizing.lock();
        if sizing.should_recreate(content) {
            let device = shared.device.lock().0.clone();
            match pool.Recreate(&device, shared.format, BUFFERS, content) {
                Ok(()) => {
                    sizing.pool = content;
                    sizing.refused = None;
                    shared.resized.fetch_add(1, Ordering::Relaxed);
                }
                Err(error) => {
                    tracing::warn!(
                        "capture pool resize to {}x{} failed: {error}",
                        content.Width,
                        content.Height
                    );
                    sizing.refused = Some(content);
                }
            }
        }
    }
    let previous = shared.latest.lock().replace(frame);
    if let Some(previous) = previous {
        let _ = previous.Close();
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        let Some(live) = self.live.take() else {
            return;
        };
        if live.closed() {
            return;
        }
        match live.park() {
            Ok(()) => {
                let previous = PARKED.lock().replace(live);
                drop(previous);
            }
            Err(error) => tracing::warn!("couldn't keep the capture for later: {error}"),
        }
    }
}

pub(super) fn supported() -> bool {
    GraphicsCaptureSession::IsSupported().unwrap_or(false)
}
