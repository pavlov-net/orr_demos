use crate::{cli::Options, course::Course, gpu::Engine};
use anyhow::{Context, Result, ensure};
use orr::scene::SceneId;
use std::{
    collections::VecDeque,
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};

#[derive(Default)]
pub(crate) struct Warmup {
    started: Option<Instant>,
    quiet: u32,
}

impl Warmup {
    // GPU feedback for the first pose arrives several frames after it is drawn.
    pub(crate) fn ready(&mut self, engine: &Engine, exposed: bool) -> Result<bool> {
        let started = self.started.get_or_insert_with(Instant::now);
        let stats = engine.renderer.residency();
        self.quiet = if stats.busy() || !exposed {
            0
        } else {
            self.quiet + 1
        };
        ensure!(
            started.elapsed() < Duration::from_secs(60),
            "Capture did not settle (exposed {exposed}, residency {stats:?})"
        );
        Ok(self.quiet >= 8)
    }
}

pub(crate) fn output(options: &Options, course: Course, number: usize) -> Option<PathBuf> {
    if let Some(dir) = &options.sequence {
        return number
            .is_multiple_of(options.stride)
            .then(|| dir.join(format!("frame-{number:06}.png")));
    }
    if number + 1 != options.frames.unwrap_or(1) {
        return None;
    }
    options.photo.clone().or_else(|| {
        options
            .gallery
            .as_ref()
            .map(|dir| dir.join(format!("{course}.png")))
    })
}

#[derive(Default)]
pub(crate) struct Screenshots {
    pending: VecDeque<(u64, PathBuf)>,
    writers: VecDeque<thread::JoinHandle<Result<()>>>,
}

impl Screenshots {
    pub(crate) fn request(&mut self, frame: u64, path: PathBuf) {
        self.pending.push_back((frame, path));
    }

    pub(crate) fn collect(
        &mut self,
        engine: &mut Engine,
        scene: SceneId,
        completed: u64,
    ) -> Result<()> {
        if self.pending.is_empty() {
            return Ok(());
        }
        for shot in engine.renderer.screenshots(engine.history, completed) {
            let (frame, path) = self.pending.pop_front().context("unexpected screenshot")?;
            ensure!(
                shot.frame == frame,
                "expected capture {frame}, got {}",
                shot.frame
            );
            if let Some(stats) = engine.renderer.lighting_stats(scene, frame) {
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
            // Bound the number of full-resolution float images being encoded.
            self.join(3)?;
            self.writers.push_back(thread::spawn(move || {
                shot.save_png_srgb(&path)
                    .with_context(|| format!("saving {}", path.display()))?;
                log::info!("Saved {}", path.display());
                Ok(())
            }));
        }
        Ok(())
    }

    fn join(&mut self, keep: usize) -> Result<()> {
        while self.writers.len() > keep {
            self.writers
                .pop_front()
                .unwrap()
                .join()
                .unwrap_or_else(|e| std::panic::resume_unwind(e))?;
        }
        Ok(())
    }

    pub(crate) fn finish(&mut self) -> Result<()> {
        self.join(0)?;
        ensure!(self.pending.is_empty(), "missing display capture");
        Ok(())
    }
}
