use anyhow::Result;
#[cfg(dlss)]
use orr::output::dlss::{DlssError, DlssSdk, Uuid};
use orr::{
    Renderer,
    gpu::{self, Device, DeviceDesc, QueueRequest},
    scene::{Loading, RendererDesc, ViewHistoryId},
};
use std::{fs, path::Path, sync::Arc, thread};

#[cfg(dlss)]
const PROJECT: Uuid = Uuid::from_u128(0x0a631ccf_27be_484b_b503_7f563f32b529);

pub(crate) struct Engine {
    pub renderer: Renderer,
    pub history: ViewHistoryId,
    pub frames: u32,
    pub device: Device,
    loading: Arc<Loading>,
    workers: Vec<thread::JoinHandle<()>>,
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
        #[cfg(dlss)]
        match DlssSdk::new(&device, PROJECT) {
            Ok(sdk) => {
                renderer.set_reconstruction(sdk);
            }
            Err(DlssError::NoSdk) => {}
            Err(err) => return Err(err.into()),
        }
        if renderer.reconstruction_support().is_none() {
            log::warn!("Ray reconstruction unavailable. Real-time frames will be noisy.");
        }
        let loading = renderer.loading();
        let workers = (0..thread::available_parallelism()?
            .get()
            .saturating_sub(1)
            .max(2))
            .map(|_| {
                let queue = Arc::clone(&loading);
                thread::spawn(move || queue.run_worker())
            })
            .collect();
        let history = renderer.create_view_history()?;
        Ok(Self {
            renderer,
            history,
            frames,
            device,
            loading,
            workers,
        })
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.loading.stop_workers();
        for job in self.workers.drain(..) {
            job.join().expect("renderer worker");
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
