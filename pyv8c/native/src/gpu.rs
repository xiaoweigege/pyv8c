//! Shared Metal backend for GPU-backed 2D canvases.
//!
//! The process keeps one `MTLDevice`, one `MTLCommandQueue` and one Skia
//! `DirectContext`. Callers serialize access through the runtime mutex; GPU
//! command queues are thread-safe, but a Skia `DirectContext` is not.

use skia_safe::Surface;

#[cfg(target_os = "macos")]
mod platform {
    use std::ffi::{c_char, c_void};
    use std::sync::{Mutex, OnceLock};

    use skia_safe::{AlphaType, ColorType, ImageInfo, Surface, gpu};

    #[link(name = "Metal", kind = "framework")]
    unsafe extern "C" {
        fn MTLCreateSystemDefaultDevice() -> *mut c_void;
    }

    #[link(name = "objc")]
    unsafe extern "C" {
        fn sel_registerName(name: *const c_char) -> *const c_void;
        fn objc_release(object: *mut c_void);
        #[link_name = "objc_msgSend"]
        fn send_new_command_queue(object: *mut c_void, selector: *const c_void) -> *mut c_void;
    }

    struct MetalHandles {
        device: *mut c_void,
        queue: *mut c_void,
    }

    impl Drop for MetalHandles {
        fn drop(&mut self) {
            unsafe {
                objc_release(self.queue);
                objc_release(self.device);
            }
        }
    }

    // MTLDevice and MTLCommandQueue are thread-safe and stay alive for the
    // lifetime of the runtime; access is serialized by the runtime mutex.
    unsafe impl Send for MetalHandles {}

    pub struct GpuRuntime {
        context: gpu::DirectContext,
        _metal: MetalHandles,
    }

    // The runtime mutex serializes all uses of the DirectContext, and the
    // Metal handles above are thread-safe.
    unsafe impl Send for GpuRuntime {}

    static RUNTIME: OnceLock<Option<Mutex<GpuRuntime>>> = OnceLock::new();

    pub fn runtime() -> Option<&'static Mutex<GpuRuntime>> {
        RUNTIME
            .get_or_init(|| GpuRuntime::create().map(Mutex::new))
            .as_ref()
    }

    impl GpuRuntime {
        fn create() -> Option<Self> {
            let device = unsafe { MTLCreateSystemDefaultDevice() };
            if device.is_null() {
                return None;
            }
            let queue = unsafe {
                let selector = sel_registerName(c"newCommandQueue".as_ptr());
                send_new_command_queue(device, selector)
            };
            if queue.is_null() {
                unsafe { objc_release(device) };
                return None;
            }
            let metal = MetalHandles { device, queue };
            let backend = unsafe { gpu::mtl::BackendContext::new(metal.device, metal.queue) };
            let context = gpu::direct_contexts::make_metal(&backend, None)?;
            Some(Self {
                context,
                _metal: metal,
            })
        }

        pub fn create_surface(&mut self, width: i32, height: i32) -> Option<Surface> {
            let info = ImageInfo::new(
                (width, height),
                ColorType::RGBA8888,
                AlphaType::Premul,
                None,
            );
            gpu::surfaces::render_target(
                &mut self.context,
                gpu::Budgeted::Yes,
                &info,
                0,
                gpu::SurfaceOrigin::TopLeft,
                None,
                false,
                false,
            )
        }

        pub fn flush(&mut self) -> bool {
            self.context.flush_submit_and_sync_cpu().is_ok()
        }
    }
}

#[cfg(target_os = "macos")]
pub use platform::{GpuRuntime, runtime};

#[cfg(not(target_os = "macos"))]
pub struct GpuRuntime;

#[cfg(not(target_os = "macos"))]
impl GpuRuntime {
    pub fn create_surface(&mut self, _width: i32, _height: i32) -> Option<Surface> {
        None
    }

    pub fn flush(&mut self) -> bool {
        false
    }
}

#[cfg(not(target_os = "macos"))]
pub fn runtime() -> Option<&'static std::sync::Mutex<GpuRuntime>> {
    None
}

/// Creates a GPU render target, or `None` when Metal is unavailable.
pub fn create_surface(width: i32, height: i32) -> Option<Surface> {
    let runtime = runtime()?;
    let mut runtime = runtime.lock().ok()?;
    runtime.create_surface(width, height)
}
