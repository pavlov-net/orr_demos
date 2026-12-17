use crate::{
    camera::Shot,
    focus::MacroLens,
    gpu::Engine,
    hud::{self, Status},
    race::Race,
    world::World,
};
use anyhow::{Context, Result, ensure};
use orr::{
    LitView, ViewHooks, ViewTarget,
    gpu::{Format, QueueKind, Texture, TextureDesc, TextureMemory, TextureUsage, TimelinePoint},
    lighting::ViewLighting,
    output::{HookPass, LocalExposure, Reconstruction, ScreenshotRequest, UiPass, ViewOutput},
    scene::{TextureFilter, ViewHistoryId},
};
use std::{collections::VecDeque, fs::File, io::BufWriter, path::Path, thread, time::Duration};

pub(crate) struct Screen {
    history: ViewHistoryId,
    lens: MacroLens,
    ctx: egui::Context,
    painter: orr_egui::Painter,
    image: Option<Texture>,
    last: Option<(u64, TimelinePoint, orr::scene::SceneId)>,
    captures: VecDeque<thread::JoinHandle<Result<()>>>,
    output: ViewOutput,
}

pub(crate) struct Frame<'a> {
    pub dt: f32,
    pub race: &'a Race,
    pub shot: Shot,
    pub cut: bool,
    pub status: Status,
    pub hud: bool,
    pub capture: bool,
}

impl Screen {
    pub(crate) fn new(engine: &Engine, offscreen: Option<[u32; 2]>) -> Result<Self> {
        let image = offscreen
            .map(|[w, h]| {
                engine.device.create_texture(
                    &TextureDesc::d2(
                        Format::Rgba8Unorm,
                        w,
                        h,
                        TextureUsage::STORAGE | TextureUsage::SAMPLED,
                    ),
                    TextureMemory::Dedicated,
                    "photo",
                )
            })
            .transpose()?;
        let mut output = ViewOutput {
            local_exposure: Some(LocalExposure { strength: 0.14 }),
            ..Default::default()
        };
        output.grade.exposure_ev = -0.10;
        if offscreen.is_some()
            && engine
                .renderer
                .reconstruction_support()
                .is_some_and(|support| support.dlaa)
        {
            output.reconstruction = Reconstruction::Dlaa;
        }
        Ok(Self {
            history: engine.history,
            lens: MacroLens::new(engine)?,
            painter: orr_egui::Painter::new(&engine.device, engine.frames)?,
            ctx: egui::Context::default(),
            image,
            last: None,
            captures: VecDeque::new(),
            output,
        })
    }

    pub(crate) fn draw(
        &mut self,
        mut frame: orr::Frame<'_>,
        world: &mut World,
        mut fr: Frame<'_>,
    ) -> Result<bool> {
        let id = frame.id();
        let target = if let Some(t) = &self.image {
            ViewTarget::Texture(t)
        } else if frame.display().is_some() {
            ViewTarget::Display
        } else {
            self.last = Some((id, frame.end()?, world.id));
            return Ok(false);
        };
        world.update(frame.scene(world.id)?, fr.race, fr.cut)?;
        let view = LitView {
            scene: world.id,
            history: self.history,
            position: fr.shot.eye.as_dvec3(),
            rotation: fr.shot.rotation,
            projection: fr.shot.projection,
            lens: fr.shot.lens,
            camera_cut: fr.cut,
            not_rendering_scene: false,
            screenshot: fr
                .capture
                .then_some(ScreenshotRequest::Display { include_ui: fr.hud }),
            texture_filter: TextureFilter::Hardware,
            target,
        };
        let lighting = ViewLighting::default();
        frame.prepare_view(&view, &lighting, &self.output)?;
        frame.update_scenes(&mut |cx| world.sky.record(cx, &[]).expect("atmosphere passes"))?;
        fr.status.compiling = !frame.view_lit(&view, &lighting, false)?;
        let mut ui = |pass: &mut UiPass<'_, '_>| {
            let [w, h] = pass.layer.extent();
            let data = self.ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(w as f32, h as f32),
                    )),
                    time: Some(world.time.absolute),
                    predicted_dt: fr.dt,
                    ..Default::default()
                },
                |ui| hud::draw(ui, fr.race, &fr.status),
            );
            let tris = self.ctx.tessellate(data.shapes, data.pixels_per_point);
            self.painter
                .update_textures(pass.cmd, id, data.textures_delta)
                .expect("HUD textures");
            self.painter
                .paint(pass.cmd, id, &mut pass.layer, &tris, data.pixels_per_point)
                .expect("HUD draw");
        };
        let mut focus = |pass: &mut HookPass<'_, '_>| self.lens.draw(pass, id, &fr.shot);
        let mut hooks = ViewHooks::default();
        if !fr.status.density {
            hooks.scene_referred = Some(&mut focus);
        }
        if fr.hud || fr.status.compiling {
            hooks.ui = Some(&mut ui);
        }
        let result = frame.render_view(&view, &lighting, &self.output, &mut hooks)?;
        self.last = Some((id, frame.end()?, world.id));
        Ok(!result.compiling)
    }

    pub(crate) fn flush_captures(&mut self, keep: usize) -> Result<()> {
        while self.captures.len() > keep {
            self.captures
                .pop_front()
                .unwrap()
                .join()
                .unwrap_or_else(|e| std::panic::resume_unwind(e))?;
        }
        Ok(())
    }

    pub(crate) fn finish(&mut self, engine: &mut Engine, photo: Option<&Path>) -> Result<()> {
        if let Some((id, point, scene)) = self.last {
            engine
                .device
                .queue(QueueKind::Render)
                .context("missing render queue")?
                .wait(point, Duration::from_secs(30))?;
            if let Some(path) = photo {
                if let Some(stats) = engine.renderer.lighting_stats(scene, id) {
                    let c = stats.caustics;
                    log::info!(
                        "Scene caustics: {} photons, {} deposits, {} in recently visible cells, {} overflows, {} occupied, level {}",
                        c.started,
                        c.deposits,
                        c.seen,
                        c.overflows,
                        c.occupied,
                        c.finest
                    );
                }
                let shot = engine
                    .renderer
                    .screenshots(self.history, id)
                    .pop()
                    .context("no display capture")?;
                // Overlap color conversion and PNG compression with rendering,
                // limiting the number of full-resolution float buffers in flight.
                self.flush_captures(3)?;
                let path = path.to_owned();
                self.captures.push_back(thread::spawn(move || {
                    let pixels = shot
                        .pixels_in(orr_color::Primaries::Rec709)
                        .flat_map(|rgb| rgb.map(|v| orr_color::srgb8_encode(v as f32)))
                        .collect::<Vec<_>>();
                    let mut png = png::Encoder::new(
                        BufWriter::new(File::create(&path)?),
                        shot.size[0],
                        shot.size[1],
                    );
                    png.set_color(png::ColorType::Rgb);
                    png.set_compression(png::Compression::Fast);
                    png.set_depth(png::BitDepth::Eight);
                    png.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
                    let mut writer = png.write_header()?;
                    writer.write_image_data(&pixels)?;
                    writer.finish()?;
                    log::info!("Saved {}", path.display());
                    Ok(())
                }));
            }
        }
        ensure!(
            engine.device.validation_messages() == 0,
            "Vulkan validation reported {} messages",
            engine.device.validation_messages()
        );
        Ok(())
    }
}
