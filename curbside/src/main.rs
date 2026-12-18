//! Curbside RC racing demo.

mod assets;
#[cfg(feature = "audio")]
mod audio;
mod camera;
mod capture;
mod cli;
mod focus;
mod game;
mod gpu;
mod hud;
mod platform;
mod race;
mod render;
mod tour;
mod world;

use anyhow::{Context, Result, bail, ensure};
use capture::{Screenshots, Warmup};
use cli::Options;
use curbside_course::{self as course, Course};
use game::Game;
use gpu::Engine;
use orr::{
    FrameDesc,
    output::Display,
    pack::Archive,
    scene::{ConsumerMarker, FrameTime, LoadState, MountId, PackSource},
};
use platform::{Action, Platform};
use race::Race;
use render::Screen;
use std::{
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};
use world::World;

fn main() -> Result<()> {
    let options = Options::parse()?;
    env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("warn,curbside=info"),
    )
    .init();
    let dir = options.pack_dir()?;
    let mut available: Vec<_> = Course::ALL
        .into_iter()
        .filter(|id| dir.join(format!("{id}.orr")).is_file())
        .collect();
    if options.tour.is_some() || options.gallery.is_some() {
        ensure!(
            available.len() == Course::ALL.len(),
            "All courses are required in {}. Run `cargo xtask cook` for a complete set.",
            dir.display()
        );
    }
    let requested = options
        .course
        .or_else(|| available.first().copied())
        .unwrap_or_default();
    let initial = options
        .pack
        .clone()
        .unwrap_or_else(|| dir.join(format!("{requested}.orr")));
    let (mut archive, race) = open_course(&initial)?;
    let first = race.track.course;
    ensure!(
        if options.pack.is_some() {
            options.course.is_none_or(|c| c == first)
        } else {
            first == requested
        },
        "archive is for {first}, check --course"
    );
    ensure!(
        first == Course::Pier07 || options.camera != Some(camera::Camera::Tide),
        "the tide camera is on pier07"
    );

    if !available.contains(&first) {
        // --pack can name an archive outside the course-id naming convention.
        available.insert(0, first);
    }
    let game = Game::new(race, &options, available);
    #[cfg(feature = "audio")]
    if let (Some(path), Some(frames)) = (&options.mixdown, options.frames) {
        let mut race = game.race;
        return audio::Audio::mixdown(&mut race, path, frames);
    }
    if let Some(dir) = &options.sequence {
        std::fs::create_dir_all(dir)?;
    }
    let mut app = App::new(options, game)?;
    let mut path = initial.clone();
    let mut absolute = 0.;
    loop {
        if let Some(t) = app.options.at {
            app.game.race.seek(t);
        }
        let course = app.game.race.track.course;
        let Some(mount) = app.mount(path, &mut absolute)? else {
            break;
        };
        let sun = app
            .options
            .elevation
            .unwrap_or_else(|| course.profile().sun);
        let mut world = World::create(
            &mut app.engine,
            mount,
            archive,
            &app.game.race,
            sun,
            absolute,
        )?;
        let next = app.play(&mut world);
        absolute = world.time.absolute;
        app.finish(Some(&world))?;
        world.unload(&mut app.engine);
        let Some(next) = next? else { break };
        if app.options.gallery.is_some() && next == first {
            break;
        }
        path = if next == first {
            initial.clone()
        } else {
            dir.join(format!("{next}.orr"))
        };
        let (pack, race) = open_course(&path)?;
        ensure!(
            race.track.course == next,
            "{} contains the wrong course",
            path.display()
        );
        archive = pack;
        app.game.change_course(race, &app.options);
    }
    app.screenshots.finish()?;
    Ok(())
}

fn open_course(path: &std::path::Path) -> Result<(Archive, Race)> {
    let archive = Archive::open(path).with_context(|| {
        format!(
            "Opening {}. Run `cargo xtask cook` to build the courses.",
            path.display()
        )
    })?;
    let pavement = assets::Pavement::load(&archive).with_context(|| {
        format!(
            "Reading {}. Rebuild outdated packs with `cargo xtask cook`.",
            path.display()
        )
    })?;
    Ok((archive, Race::new(pavement)))
}

struct App {
    options: Options,
    game: Game,
    tour: Option<tour::Tour>,
    screenshots: Screenshots,
    screen: Screen,
    // The display must be released before its window and device.
    display: Option<Display>,
    platform: Option<Platform>,
    engine: Engine,
}

impl App {
    fn new(options: Options, game: Game) -> Result<Self> {
        let offscreen = options.offscreen();
        let cache = match &options.cache {
            Some(path) => path.clone(),
            None => sdl3::filesystem::get_pref_path("Pavlov", "Curbside")?.join("cache"),
        };
        let engine = Engine::new(&cache, offscreen)?;
        let screen = Screen::new(&engine, offscreen.then_some(options.size))?;
        let platform = (!offscreen)
            .then(|| Platform::new(options.size))
            .transpose()?;
        let display = platform.as_ref().map(|p| engine.display(p)).transpose()?;
        let tour = options
            .tour
            .map(|seconds| tour::Tour::new(game.race.track.course, seconds, options.tour_sync));
        Ok(Self {
            options,
            game,
            tour,
            screenshots: Screenshots::default(),
            screen,
            display,
            platform,
            engine,
        })
    }

    fn mount(&mut self, path: PathBuf, absolute: &mut f64) -> Result<Option<MountId>> {
        let course = self.game.race.track.course;
        let mount = self.engine.renderer.mount(PackSource::File(path));
        let mut last = Instant::now();
        loop {
            match self.engine.renderer.mount_state(mount) {
                LoadState::Ready => return Ok(Some(mount)),
                LoadState::Failed(e) => bail!("mounting {course}: {e}"),
                LoadState::Pending => {}
            }
            let now = Instant::now();
            let delta = (now - last).as_secs_f32();
            last = now;
            *absolute += f64::from(delta);
            let time = FrameTime {
                absolute: *absolute,
                delta,
            };
            let mut frame = self.engine.renderer.begin_frame(FrameDesc {
                time,
                scenes: &[],
                display: self.display.as_mut(),
            })?;
            if let Some(platform) = &mut self.platform
                && platform.poll()?.1.contains(&Action::Quit)
            {
                self.screen.submit(frame)?;
                if let Some(tour) = &self.tour {
                    tour.cancel(course)?;
                }
                self.finish(None)?;
                return Ok(None);
            }
            if frame.display().is_some() {
                self.screen.loading(frame, time, course)?;
            } else {
                self.screen.submit(frame)?;
                thread::sleep(Duration::from_millis(1));
            }
        }
    }

    fn finish(&mut self, world: Option<&World>) -> Result<()> {
        if let Some(display) = &self.display {
            display.wait_idle();
        }
        if let Some(completed) = self.screen.finish(&self.engine)?
            && let Some(world) = world
        {
            self.screenshots
                .collect(&mut self.engine, world.id, completed)?;
        }
        Ok(())
    }

    fn play(&mut self, world: &mut World) -> Result<Option<Course>> {
        let options = &self.options;
        let course = self.game.race.track.course;
        #[cfg(feature = "audio")]
        let mut sound = if options.mute || options.capture() {
            None
        } else {
            Some(audio::Audio::new(course)?)
        };
        if options.offscreen() {
            self.engine.renderer.wait_paths()?;
        }
        let mut warmup = (options.capture() || self.tour.is_some()).then(Warmup::default);
        let mut last_frame = Instant::now();
        let mut last_sample = last_frame;
        let mut samples = Vec::new();
        let mut lit = false;
        let mut number = 0;
        let limit = options.frames.or_else(|| options.capture().then_some(1));
        loop {
            if self.game.density {
                world.prepare_checker(&self.engine)?;
            }
            let now = Instant::now();
            let mut dt = if options.capture() {
                1. / options.fps.unwrap_or(60) as f32
            } else {
                (now - last_frame).as_secs_f32().min(0.1)
            };
            last_frame = now;
            world.time.absolute += f64::from(dt);
            world.time.delta = dt;
            let scenes = [world.id];
            // Begin the frame before sampling input so the display wait is behind us.
            let mut frame = self.engine.renderer.begin_frame(FrameDesc {
                time: world.time,
                scenes: &scenes,
                display: self.display.as_mut(),
            })?;
            let density = self.game.density;
            let mut input = race::Input::default();
            if let Some(platform) = &mut self.platform {
                let (controls, actions) = platform.poll()?;
                frame.latency_marker(ConsumerMarker::InputSample);
                if actions.contains(&Action::Quit) {
                    self.screen.submit(frame)?;
                    if let Some(tour) = &self.tour {
                        tour.cancel(course)?;
                    }
                    return Ok(None);
                }
                if self.tour.is_none() && !options.capture() {
                    input = controls;
                    for action in actions {
                        self.game.action(action);
                    }
                }
                if platform.window.is_minimized() || frame.display().is_none() {
                    self.screen.submit(frame)?;
                    if let Some(tour) = &self.tour {
                        tour.cancel(course)?;
                        return Ok(None);
                    }
                    #[cfg(feature = "audio")]
                    if let Some(sound) = &mut sound {
                        sound.update(&self.game.race, true)?;
                    }
                    thread::sleep(Duration::from_millis(50));
                    last_frame = Instant::now();
                    last_sample = last_frame;
                    self.game.cut = true;
                    continue;
                }
                if !options.capture() {
                    let sampled = Instant::now();
                    dt = (sampled - last_sample).as_secs_f32().min(0.1);
                    last_sample = sampled;
                    if lit && limit.is_some() {
                        samples.push(sampled);
                    }
                }
            }
            if let Some(next) = self.game.next.take() {
                self.screen.loading(frame, world.time, next)?;
                return Ok(Some(next));
            }
            world.apply_density(&frame, density)?;
            let running = lit
                && warmup.is_none()
                && self.tour.as_ref().is_none_or(tour::Tour::running)
                && (!options.capture() || (options.sequence.is_some() && number > 0));
            frame.latency_marker(ConsumerMarker::SimulationStart);
            if running {
                self.game.advance(dt, input);
            }
            frame.latency_marker(ConsumerMarker::SimulationEnd);
            #[cfg(feature = "audio")]
            if let Some(sound) = &mut sound {
                sound.update(&self.game.race, !running || !self.game.active())?;
            }
            let view = self.game.frame(
                options,
                if running { dt } else { 0. },
                self.platform.as_ref().is_some_and(Platform::playstation),
                world.density(),
            );
            let output = if options.capture() && warmup.is_none() {
                capture::output(options, course, number)
            } else {
                None
            };
            let id = frame.id();
            let drawn = self.screen.draw(frame, world, view, output.is_some())?;
            lit = drawn.lit;
            if !lit {
                self.game.cut = true;
                continue;
            }
            if let Some(path) = output {
                self.screenshots.request(id, path);
            }
            if options.capture() {
                let completed = self.engine.renderer.stats().frame;
                self.screenshots
                    .collect(&mut self.engine, world.id, completed)?;
            }
            let warming = warmup.is_some();
            if let Some(state) = &mut warmup
                && state.ready(&self.engine, drawn.exposed)?
            {
                warmup = None;
            }
            if let Some(tour) = &mut self.tour {
                match tour.frame(course, Instant::now(), warmup.is_none())? {
                    tour::Step::Stay => {}
                    tour::Step::Load(next) => return Ok(Some(next)),
                    tour::Step::Exit => return Ok(None),
                }
            }
            if !warming {
                number += 1;
                if limit == Some(number) {
                    if let Some(display) = &self.display
                        && !samples.is_empty()
                    {
                        platform::report_pacing(display, &samples);
                    }
                    return Ok(options.gallery.as_ref().map(|_| course.offset(1)));
                }
            }
        }
    }
}
