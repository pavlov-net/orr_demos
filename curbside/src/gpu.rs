use crate::platform::Platform;
use anyhow::Result;
#[cfg(dlss)]
use orr::output::dlss::{DlssError, DlssSdk, Uuid};
use orr::{
    Renderer,
    gpu::{self, Device, DeviceDesc, QueueRequest},
    output::{Display, DisplayRequest},
    scene::{RendererDesc, ViewHistoryId},
};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use std::{fs, path::Path, sync::mpsc, thread, time::Duration};

#[cfg(dlss)]
const PROJECT: Uuid = Uuid::from_u128(0x0a631ccf_27be_484b_b503_7f563f32b529);

/// The platform's ray reconstruction and frame generation backend.
#[cfg(dlss)]
type Backend = DlssSdk;
#[cfg(all(reconstruction, not(dlss)))]
type Backend = orr::output::MetalFx;

pub(crate) struct Engine {
    pub renderer: Renderer,
    pub history: ViewHistoryId,
    pub frames: u32,
    pub device: Device,
    #[cfg(reconstruction)]
    backend: Option<Backend>,
    workers: Vec<thread::JoinHandle<()>>,
    stopped: mpsc::Receiver<()>,
}

impl Engine {
    pub(crate) fn new(root: &Path, headless: bool) -> Result<Self> {
        let pipelines = root.join("pipelines");
        fs::create_dir_all(&pipelines)?;
        gpu::set_kernel_store(&root.join("kernels"));
        let cache = pipelines.join("curbside.cache");
        #[cfg(dlss)]
        let hooks = DlssSdk::device_hooks(PROJECT);
        let device = Device::new(&DeviceDesc {
            name: "Curbside",
            queues: QueueRequest {
                render_compute: true,
                async_compute: true,
                copy: true,
                present: !headless,
            },
            pipeline_cache: Some(&cache),
            pipeline_store: Some(&pipelines),
            #[cfg(dlss)]
            hooks: Some(&hooks),
            ..Default::default()
        })?;
        let desc = RendererDesc {
            kernels: &linked::KERNELS,
            ..Default::default()
        };
        let frames = desc.frames_in_flight;
        let mut renderer = Renderer::new(&device, desc)?;
        // The renderer makes no backend of its own. A view's default request,
        // `Reconstruction::Upscale(Auto)`, renders below the output and the backend's ray
        // reconstruction denoises and upscales it.
        #[cfg(dlss)]
        let backend = match DlssSdk::new(&device, PROJECT) {
            Ok(sdk) => Some(sdk),
            Err(DlssError::NoSdk) => None,
            Err(err) => return Err(err.into()),
        };
        #[cfg(all(reconstruction, not(dlss)))]
        let backend = Some(orr::output::MetalFx::new(&device));
        #[cfg(reconstruction)]
        if let Some(backend) = &backend {
            renderer.set_reconstruction(backend.clone());
        }
        if renderer.reconstruction_support().is_none() {
            log::warn!("Ray reconstruction unavailable. Real-time frames will be noisy.");
        }
        let history = renderer.create_view_history()?;
        let count = thread::available_parallelism()?
            .get()
            .saturating_sub(1)
            .max(2);
        let (running, stopped) = mpsc::channel();
        let mut engine = Self {
            renderer,
            history,
            frames,
            device,
            #[cfg(reconstruction)]
            backend,
            workers: Vec::with_capacity(count),
            stopped,
        };
        for i in 0..count {
            let queue = engine.renderer.loading();
            let running = running.clone();
            let worker = thread::Builder::new()
                .name(format!("orr loader {i}"))
                .spawn(move || {
                    queue.run_worker();
                    drop(running);
                })?;
            engine.workers.push(worker);
        }
        Ok(engine)
    }

    pub(crate) fn display(&self, platform: &Platform) -> Result<Display> {
        let mut display = Display::new(
            &self.device,
            platform.window.window_handle()?.as_raw(),
            platform.window.display_handle()?.as_raw(),
            &DisplayRequest::default(),
            self.frames,
        )?;
        display.set_low_latency(true, false);
        #[cfg(reconstruction)]
        if let Some(backend) = &self.backend {
            use orr::output::{FrameGenerationBackend, FrameGenerationMode};
            let result = backend
                .max_generated(&self.device, display.latency().is_some())
                .map(FrameGenerationMode::recommended)
                .and_then(|mode| display.set_frame_generation(backend.clone(), mode));
            if let Err(err) = result {
                log::warn!("Frame generation unavailable: {err}");
            }
        }
        Ok(display)
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.renderer.loading().stop_workers();
        // The last worker disconnects the channel. A driver compiling a pipeline
        // cannot be interrupted, so let it finish on its own after the grace period.
        let all_stopped = matches!(
            self.stopped.recv_timeout(Duration::from_millis(100)),
            Err(mpsc::RecvTimeoutError::Disconnected)
        );
        for worker in self.workers.drain(..) {
            if (all_stopped || worker.is_finished())
                && let Err(panic) = worker.join()
                && !thread::panicking()
            {
                std::panic::resume_unwind(panic);
            }
        }
    }
}

#[allow(
    unreachable_pub,
    reason = "The shader linker emits a public kernel set"
)]
mod linked {
    include!(concat!(env!("OUT_DIR"), "/orr_kernels.rs"));
}
