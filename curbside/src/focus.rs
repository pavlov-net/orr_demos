use crate::{camera::Shot, gpu::Engine};
use anyhow::Result;
use orr::{
    gpu::{
        AddressMode, Allocation, ComputePipeline, Filter, MemoryKind, SamplerDesc, SamplerIndex,
        ShaderStage, SpecData,
    },
    output::HookPass,
    scene::Focus,
};

mod shaders {
    include!(concat!(env!("OUT_DIR"), "/camera/orr_shaders.rs"));
}
use shaders::macro_lens::{MODULE, Root};

// render_view leaves depth of field to the application. Defocus the
// reconstructed radiance before metering so highlights keep their energy.
pub(crate) struct MacroLens {
    kernel: ComputePipeline,
    sampler: SamplerIndex,
    roots: Allocation<Root>,
    frames: u64,
}

impl MacroLens {
    pub(crate) fn new(engine: &Engine) -> Result<Self> {
        let device = &engine.device;
        let frames = u64::from(engine.frames);
        let stage = ShaderStage::new(device, &MODULE, "main", SpecData::default())?;
        Ok(Self {
            kernel: device.create_compute_pipeline(&stage, "macro lens")?,
            sampler: device.sampler(&SamplerDesc {
                min: Filter::Linear,
                mag: Filter::Linear,
                address: [AddressMode::ClampToEdge; 3],
                ..Default::default()
            })?,
            roots: device.gpu_malloc(MemoryKind::Upload, frames, "macro lens")?,
            frames,
        })
    }

    pub(crate) fn draw(&mut self, pass: &mut HookPass<'_, '_>, frame: u64, shot: &Shot) {
        let Some(dof) = shot.lens.depth_of_field else {
            return;
        };
        let Focus::Manual { distance_m } = dof.focus else {
            return;
        };
        let [width, height] = pass.extent;
        let sensor = shot.lens.sensor_height_mm * 0.001;
        let focal = 0.5 * sensor / (0.5 * shot.projection.fov_y).tan();
        let radius = 0.5 * focal * focal / (dof.f_number * (distance_m - focal));
        let slot = frame % self.frames;
        self.roots.as_mut_slice().unwrap()[slot as usize] = Root {
            source: pass.source,
            depth: pass.depth,
            target: pass.image,
            linear_clamp: self.sampler,
            width,
            height,
            focus_over_near: distance_m / shot.projection.near,
            far_radius: radius * height as f32 / sensor,
            pad0: 0,
            pad1: 0,
            max_radius: 0.5 * dof.max_coc * width as f32,
        };
        pass.cmd.begin_pass("macro lens", false);
        pass.cmd.dispatch(
            &self.kernel,
            self.roots.gpu().offset(slot),
            [width.div_ceil(8), height.div_ceil(8), 1],
        );
        pass.cmd.end_pass();
    }
}
