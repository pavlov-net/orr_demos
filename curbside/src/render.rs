use crate::{
    camera::Shot,
    course::Course,
    focus::MacroLens,
    gpu::Engine,
    hud::{self, Status},
    race::{CARS, Race},
    world::World,
};
use anyhow::{Context, Result, ensure};
use orr::{
    LitView, ViewHooks, ViewTarget,
    gpu::{Format, QueueKind, Texture, TextureDesc, TextureMemory, TextureUsage, TimelinePoint},
    lighting::ViewLighting,
    output::{HookPass, LocalExposure, Reconstruction, ScreenshotRequest, UiPass, ViewOutput},
    scene::{FrameTime, TextureFilter, ViewHistoryId},
};
use std::time::Duration;

pub(crate) struct Screen {
    history: ViewHistoryId,
    lens: MacroLens,
    overlay: Overlay,
    image: Option<Texture>,
    last: Option<(u64, TimelinePoint)>,
    output: ViewOutput,
}

pub(crate) struct Frame<'a> {
    pub race: &'a Race,
    pub shot: Shot,
    pub cut: bool,
    pub status: Status<'a>,
    pub hud: bool,
    pub teleported: [bool; CARS],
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
            overlay: Overlay {
                painter: orr_egui::Painter::new(&engine.device, engine.frames)?,
                ctx: hud::context(),
            },
            image,
            last: None,
            output,
        })
    }

    pub(crate) fn loading(
        &mut self,
        mut frame: orr::Frame<'_>,
        time: FrameTime,
        course: Course,
    ) -> Result<()> {
        let id = frame.id();
        frame.ui_only(&mut |pass| {
            self.overlay
                .paint(pass, id, time, |ui| hud::loading(ui, course));
        })?;
        self.submit(frame)
    }

    pub(crate) fn submit(&mut self, frame: orr::Frame<'_>) -> Result<()> {
        self.last = Some((frame.id(), frame.end()?));
        Ok(())
    }

    pub(crate) fn draw(
        &mut self,
        mut frame: orr::Frame<'_>,
        world: &mut World,
        mut fr: Frame<'_>,
        capture: bool,
    ) -> Result<Drawn> {
        let id = frame.id();
        let target = self
            .image
            .as_ref()
            .map_or(ViewTarget::Display, ViewTarget::Texture);
        let exposed = frame.exposure_telemetry(self.history).is_some_and(|t| {
            // Metering can initially see only sky while the course streams in.
            t.metered_ev100.is_some() && (t.adapted_ev100 - t.target_ev100).abs() < 0.1
        });
        world.update(frame.scene(world.id)?, fr.race, fr.teleported)?;
        let mut view = LitView {
            scene: world.id,
            history: self.history,
            position: fr.shot.eye.as_dvec3(),
            rotation: fr.shot.rotation,
            projection: fr.shot.projection,
            lens: fr.shot.lens,
            camera_cut: fr.cut,
            not_rendering_scene: false,
            screenshot: None,
            texture_filter: TextureFilter::Hardware,
            target,
        };
        let lighting = ViewLighting::default();
        frame.prepare_view(&view, &lighting, &self.output)?;
        frame.update_scenes(&mut |cx| world.sky.record(cx, &[]).expect("atmosphere passes"))?;
        fr.status.compiling = !frame.view_lit(&view, &lighting, false)?;
        if capture && !fr.status.compiling {
            view.screenshot = Some(ScreenshotRequest::Display { include_ui: fr.hud });
        }
        let mut ui = |pass: &mut UiPass<'_, '_>| {
            self.overlay.paint(pass, id, world.time, |ui| {
                hud::draw(ui, fr.race, &fr.status);
            });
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
        self.submit(frame)?;
        Ok(Drawn {
            lit: !result.compiling,
            exposed,
        })
    }

    pub(crate) fn finish(&mut self, engine: &Engine) -> Result<Option<u64>> {
        let Some((id, point)) = self.last.take() else {
            return Ok(None);
        };
        engine
            .device
            .queue(QueueKind::Render)
            .context("missing render queue")?
            .wait(point, Duration::from_secs(30))?;
        ensure!(
            engine.device.validation_messages() == 0,
            "GPU validation reported {} messages",
            engine.device.validation_messages()
        );
        Ok(Some(id))
    }
}

pub(crate) struct Drawn {
    pub lit: bool,
    pub exposed: bool,
}

struct Overlay {
    ctx: egui::Context,
    painter: orr_egui::Painter,
}

impl Overlay {
    fn paint(
        &mut self,
        pass: &mut UiPass<'_, '_>,
        id: u64,
        time: FrameTime,
        draw: impl FnMut(&mut egui::Ui),
    ) {
        let [w, h] = pass.layer.extent();
        let data = self.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(w as f32, h as f32),
                )),
                time: Some(time.absolute),
                predicted_dt: time.delta,
                ..Default::default()
            },
            draw,
        );
        let tris = self.ctx.tessellate(data.shapes, data.pixels_per_point);
        self.painter
            .update_textures(pass.cmd, id, data.textures_delta)
            .expect("HUD textures");
        self.painter
            .paint(pass.cmd, id, &mut pass.layer, &tris, data.pixels_per_point)
            .expect("HUD draw");
    }
}
