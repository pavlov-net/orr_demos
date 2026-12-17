//! Curbside RC racing demo.

mod assets;
#[cfg(feature = "audio")]
mod audio;
mod camera;
mod course;
mod focus;
mod gpu;
mod hud;
mod platform;
mod race;
mod render;
mod tour;
mod world;

use anyhow::{Context, Result, bail, ensure};
use camera::{Camera, Rig};
use course::Course;
use gpu::Engine;
use orr::{
    FrameDesc,
    output::{Display, DisplayRequest},
    scene::ConsumerMarker,
};
use platform::{Action, Platform};
use race::Race;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use render::{Frame, Screen};
use std::{path::PathBuf, time::Instant};
use world::World;

#[derive(Default)]
struct Options {
    size: [u32; 2],
    car: usize,
    camera: Option<Camera>,
    view: Option<(glam::Vec3, glam::Vec3)>,
    pack: Option<PathBuf>,
    photo: Option<PathBuf>,
    window_photo: bool,
    sequence: Option<PathBuf>,
    mixdown: Option<String>,
    gallery: Option<PathBuf>,
    stride: usize,
    fps: Option<u32>,
    at: Option<f32>,
    frames: Option<usize>,
    elevation: Option<f32>,
    hud: bool,
    telemetry: bool,
    density: bool,
    demo: bool,
    showcase: bool,
    tour: Option<u32>,
    tour_sync: bool,
    mute: bool,
    cook: bool,
    course: Option<Course>,
}

impl Options {
    #[expect(clippy::print_stdout, reason = "command-line help and course listing")]
    fn parse() -> Result<Self> {
        let mut s = Self {
            size: [1920, 1080],
            stride: 1,
            hud: true,
            ..Default::default()
        };
        let mut args = std::env::args().skip(1);
        while let Some(arg) = args.next() {
            let mut take = || {
                args.next()
                    .with_context(|| format!("Missing value after {arg}"))
            };
            match arg.as_str() {
                "--cook" => s.cook = true,
                "--gallery" => s.gallery = Some(take()?.into()),
                "--course" => s.course = Some(take()?.parse()?),
                "--export-routes" | "--list-courses" => {
                    let root = assets::cache().join("layouts");
                    for course in Course::ALL {
                        let track = race::Track::new(course);
                        println!(
                            "{course:14}  {:14}   {:.1} m   {} jumps",
                            course.profile().name,
                            track.length,
                            track.ramps.len()
                        );
                        if arg == "--export-routes" {
                            std::fs::create_dir_all(&root)?;
                            std::fs::write(
                                root.join(format!("{course}.txt")),
                                format!(
                                    "hash {}\n{}",
                                    race::Track::signature(course),
                                    track.layout()
                                ),
                            )?;
                        }
                    }
                    std::process::exit(0);
                }
                "--demo" => s.demo = true,
                "--car" => {
                    let number = take()?;
                    s.car = race::NUMBERS
                        .iter()
                        .position(|n| *n == number)
                        .with_context(|| {
                            format!("Unknown car {number}. Choose 07, 24, 58 or 90.")
                        })?;
                }
                "--showcase" => s.showcase = true,
                "--tour" => s.tour = Some(take()?.parse().context("expected seconds per course")?),
                "--tour-sync" => s.tour_sync = true,
                "--mute" => s.mute = true,
                "--telemetry" => s.telemetry = true,
                "--no-hud" => s.hud = false,
                "--pack" => s.pack = Some(take()?.into()),
                "--sequence" => s.sequence = Some(take()?.into()),
                "--mixdown" => s.mixdown = Some(take()?),
                "--fps" => s.fps = Some(take()?.parse()?),
                "--stride" => s.stride = take()?.parse()?,
                "--photo" => s.photo = Some(take()?.into()),
                "--density" => s.density = true,
                "--window-photo" => {
                    s.photo = Some(take()?.into());
                    s.window_photo = true;
                }
                "--at" => s.at = Some(take()?.parse()?),
                "--frames" => s.frames = Some(take()?.parse()?),
                "--sun" => s.elevation = Some(take()?.parse()?),
                "--view" => {
                    let mut point = || -> Result<glam::Vec3> {
                        Ok(glam::vec3(
                            take()?.parse()?,
                            take()?.parse()?,
                            take()?.parse()?,
                        ))
                    };
                    s.view = Some((point()?, point()?));
                }
                "--camera" => {
                    s.camera = Some(match take()?.as_str() {
                        "chase" => Camera::Chase,
                        "bumper" => Camera::Bumper,
                        "wide" => Camera::Wide,
                        "side" => Camera::Trackside,
                        "lead" => Camera::Lead,
                        "crane" => Camera::Crane,
                        "grid" => Camera::Grid,
                        "tide" => Camera::Tide,
                        c => bail!("unknown camera {c}"),
                    });
                }
                "--size" => {
                    let size = take()?;
                    let (x, y) = size.split_once('x').context("expected WIDTHxHEIGHT")?;
                    s.size = [x.parse()?, y.parse()?];
                }
                "--help" | "-h" => {
                    println!(
                        "Curbside
  --list-courses | --course ID | --export-routes
  --cook | --pack FILE
  --demo  --showcase  --mute  --telemetry  --density  --no-hud  --size 1920x1080  --sun DEGREES
  --tour SECONDS_PER_COURSE [--tour-sync]
  --car 07|24|58|90  --camera chase|wide|bumper|side|lead|crane|grid|tide
  --view EYE_X EYE_Y EYE_Z AIM_X AIM_Y AIM_Z (photo)
  --photo FILE.png | --window-photo FILE.png | --gallery DIRECTORY
  --at SECONDS_FROM_COUNTDOWN  --frames N
  --sequence DIRECTORY --frames N [--fps N] [--stride N]
  --mixdown FILE.wav --frames N (offline game sound from countdown at 60 fps, 48 kHz stereo, requires audio)"
                    );
                    std::process::exit(0);
                }
                _ => bail!("Unknown option {arg}. Try --help."),
            }
        }
        ensure!(s.size.into_iter().all(|n| n > 0), "empty frame");
        if let Some((eye, target)) = s.view {
            let forward = target - eye;
            ensure!(
                s.photo.is_some()
                    && s.camera.is_none()
                    && !s.showcase
                    && forward.is_finite()
                    && (forward.x != 0. || forward.z != 0.),
                "--view requires --photo or --window-photo and an eye and target with a horizontal separation"
            );
        }
        ensure!(s.frames != Some(0), "frame count must be positive");
        if s.mixdown.is_some() {
            ensure!(
                cfg!(feature = "audio"),
                "--mixdown requires the audio feature"
            );
            ensure!(s.frames.is_some(), "--mixdown requires --frames");
            ensure!(
                !s.cook
                    && !s.mute
                    && s.photo.is_none()
                    && s.sequence.is_none()
                    && s.gallery.is_none()
                    && s.tour.is_none(),
                "--mixdown exports game sound separately from rendering or cooking"
            );
        }
        ensure!(!s.tour_sync || s.tour.is_some(), "--tour-sync needs --tour");
        if let Some(seconds) = s.tour {
            ensure!(seconds > 0, "--tour needs a positive number of seconds");
            ensure!(
                !s.cook
                    && s.pack.is_none()
                    && s.photo.is_none()
                    && s.sequence.is_none()
                    && s.gallery.is_none()
                    && s.frames.is_none()
                    && s.camera.is_none()
                    && !s.density
                    && !s.telemetry,
                "--tour runs the live showcase with its own cameras and duration"
            );
            s.showcase = true;
        }
        ensure!(
            s.elevation.is_none_or(|e| (-90.0..=90.).contains(&e)),
            "invalid sun elevation"
        );
        if let Some(dir) = &s.gallery {
            ensure!(
                s.sequence.is_none()
                    && s.photo.is_none()
                    && s.pack.is_none()
                    && s.course.is_none()
                    && !s.cook
                    && s.camera != Some(Camera::Tide),
                "--gallery captures every course and needs its own output directory"
            );
            std::fs::create_dir_all(dir)?;
            s.at.get_or_insert(4.65);
            s.camera.get_or_insert(Camera::Wide);
        }
        if s.sequence.is_some() {
            ensure!(
                s.frames.is_some() && s.photo.is_none(),
                "--sequence requires --frames and a separate output directory"
            );
            ensure!(s.stride > 0, "--stride must be positive");
        } else {
            ensure!(s.stride == 1, "--stride needs --sequence");
        }
        if let Some(fps) = s.fps {
            ensure!(s.sequence.is_some(), "--fps needs --sequence");
            ensure!(
                (1..=race::HZ as u32).contains(&fps),
                "--fps must be between 1 and {}",
                race::HZ
            );
        }
        if let Some(t) = s.at {
            ensure!(
                (s.photo.is_some() || s.sequence.is_some() || s.gallery.is_some())
                    && t.is_finite()
                    && t >= 0.,
                "--at takes a nonnegative capture time"
            );
        }
        ensure!(
            !s.cook || s.pack.is_none(),
            "--pack chooses an existing archive"
        );
        Ok(s)
    }
}

fn report_pacing(display: &Display, samples: &[Instant]) {
    let mut reports = Vec::new();
    if let Some(latency) = display.latency() {
        latency.timings(&mut reports);
    }
    let presented = display.last_presented();
    log::info!(
        "Display   VSync {}   Reflex handle {}   driver reports {}   frame generation {:?}, \
         generating {} at {:?}",
        display.request().vsync,
        display.latency().is_some(),
        reports.len(),
        display.frame_generation_mode(),
        presented.map_or(0, |p| p.generated),
        presented.map(|p| p.extent)
    );
    let mut intervals: Vec<_> = samples
        .windows(2)
        .map(|s| (s[1] - s[0]).as_secs_f64() * 1000.)
        .collect();
    intervals.sort_unstable_by(f64::total_cmp);
    if let Some(max) = intervals.last() {
        let n = intervals.len();
        log::info!(
            "Input sampling   {n} intervals   median {:.2} ms   p95 {:.2} ms   p99 {:.2} ms   max {max:.2} ms",
            intervals[n / 2],
            intervals[n * 95 / 100],
            intervals[n * 99 / 100]
        );
    }
}

fn main() -> Result<()> {
    let options = Options::parse()?;
    let mut logger = env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("warn,curbside=info"),
    );
    if options.cook || options.frames.is_some() {
        logger.filter_module("curbside", log::LevelFilter::Info);
    }
    logger.init();
    let pack = match &options.pack {
        Some(p) => p.clone(),
        None => assets::prepare(options.course.unwrap_or_default(), options.cook)?,
    };
    if options.cook {
        return Ok(());
    }
    let photo = options.photo.is_some() || options.gallery.is_some();
    let mut race = Race::new(assets::Pavement::load(&pack)?);
    let course = race.track.course;
    let mut tour = options
        .tour
        .map(|seconds| tour::Tour::new(course, seconds, options.tour_sync));
    ensure!(
        options.course.is_none_or(|c| c == course),
        "archive is for {course}, check --course"
    );
    ensure!(
        course == Course::Pier07 || options.camera != Some(Camera::Tide),
        "the tide camera is on pier07"
    );
    race.select(options.car);
    #[cfg(feature = "audio")]
    if let (Some(path), Some(frames)) = (&options.mixdown, options.frames) {
        return audio::Audio::mixdown(&mut race, path, frames);
    }
    if let Some(t) = options.at {
        race.seek(t);
    }
    if let Some(dir) = &options.sequence {
        std::fs::create_dir_all(dir)?;
    }
    let sequence = options.sequence.is_some();
    let capture = photo || sequence;
    let offscreen = sequence || (photo && !options.window_photo);
    let mut engine = Engine::new(&assets::cache(), offscreen)?;
    let mut world = World::load(
        &mut engine,
        pack,
        &race,
        options.elevation.unwrap_or_else(|| course.profile().sun),
        0.,
    )?;
    let mut screen = Screen::new(&engine, offscreen.then_some(options.size))?;
    if capture || tour.is_some() {
        log::info!("Preparing path tracing…");
        engine.renderer.wait_paths()?;
    }
    let mut platform = if offscreen {
        None
    } else {
        Some(Platform::new(options.size)?)
    };
    let mut display = platform
        .as_ref()
        .map(|p| -> Result<_> {
            let mut display = Display::new(
                &engine.device,
                p.window.window_handle()?.as_raw(),
                p.window.display_handle()?.as_raw(),
                &DisplayRequest::default(),
                engine.frames,
            )?;
            display.set_low_latency(true, false);
            #[cfg(reconstruction)]
            if let Some(backend) = &engine.backend {
                use orr::output::{FrameGenerationBackend, FrameGenerationMode};
                let mode = backend
                    .max_generated(&engine.device, display.latency().is_some())
                    .map(FrameGenerationMode::recommended)
                    .and_then(|mode| display.set_frame_generation(backend.clone(), mode));
                if let Err(err) = mode {
                    log::warn!("Frame generation unavailable: {err}");
                }
            }
            Ok(display)
        })
        .transpose()?;
    #[cfg(feature = "audio")]
    let mut sound = if options.mute || capture {
        None
    } else {
        Some(audio::Audio::new(course)?)
    };
    let mut rig = Rig::new(options.camera.unwrap_or_default());
    let mut cut = true;
    let mut showcase = options.showcase;
    let mut demo = options.demo || options.at.is_some() || showcase || sequence;
    let mut ready = !demo;
    let mut paused = false;
    let mut hud = options.hud && !offscreen && !showcase;
    let mut telemetry = options.telemetry;
    let mut density = options.density;
    let mut checks_applied = false;
    let mut lit = capture;
    let mut elapsed = 0.;
    let mut last_frame = Instant::now();
    let mut last_sample = last_frame;
    let mut number = 0_usize;
    // Settle scene streaming, exposure and history on the first pose.
    // Otherwise a sequence starts with the cars alone against an empty sky.
    let mut warmup = if sequence { 72 } else { 0 };
    let mut samples = Vec::new();
    let limit = options.frames.or_else(|| photo.then_some(72));
    let mut pending = None::<Course>;
    'run: loop {
        if let Some(next) = pending.take() {
            #[cfg(feature = "audio")]
            drop(sound.take());
            screen.finish(&mut engine, None)?;
            if let Some(d) = &display {
                d.wait_idle();
            }
            let absolute = world.time.absolute;
            world.unload(&mut engine);
            let path = assets::prepare(next, false)?;
            let pavement = assets::Pavement::load(&path)?;
            ensure!(pavement.course == next, "{next} has the wrong archive");
            let car = race.shells[0];
            race = Race::new(pavement);
            race.select(car);
            if let Some(t) = options.at {
                race.seek(t);
            }
            world = World::load(
                &mut engine,
                path,
                &race,
                options.elevation.unwrap_or_else(|| next.profile().sun),
                absolute,
            )?;
            if capture || tour.is_some() {
                engine.renderer.wait_paths()?;
            }
            #[cfg(feature = "audio")]
            if !options.mute && !capture {
                sound = Some(audio::Audio::new(next)?);
            }
            rig = Rig::new(if capture {
                options.camera.unwrap_or_default()
            } else {
                Camera::Chase
            });
            elapsed = 0.;
            cut = true;
            lit = capture;
            checks_applied = false;
            last_frame = Instant::now();
            last_sample = last_frame;
        }
        let scenes = [world.id];
        let now = Instant::now();
        let frame_dt = if capture {
            1. / options.fps.unwrap_or(60) as f32
        } else {
            (now - last_frame).as_secs_f32().min(0.1)
        };
        last_frame = now;
        world.time.absolute += f64::from(frame_dt);
        world.time.delta = frame_dt;
        // Wait for the GPU and display pacing before sampling the stick.
        let render_frame = engine.renderer.begin_frame(FrameDesc {
            time: world.time,
            scenes: &scenes,
            display: display.as_mut(),
        })?;
        let mut input = race::Input::default();
        let mut dt = frame_dt;
        if let Some(platform) = &mut platform {
            let (controls, actions) = platform.poll()?;
            render_frame.latency_marker(ConsumerMarker::InputSample);
            if !capture {
                // A variable display wait belongs to this sample, not the next one.
                let sampled = Instant::now();
                dt = (sampled - last_sample).as_secs_f32().min(0.1);
                last_sample = sampled;
                if lit && limit.is_some() {
                    samples.push(sampled);
                }
            }
            input = controls;
            for action in actions {
                match action {
                    Action::Quit => {
                        if let Some(tour) = &tour {
                            tour.cancel(race.track.course)?;
                        }
                        render_frame.end()?;
                        break 'run;
                    }
                    _ if tour.is_some() => {}
                    Action::Hud => hud = !hud,
                    Action::Grid if !capture => {
                        ready = true;
                        paused = false;
                        demo = false;
                        showcase = false;
                        hud = true;
                        race.restart();
                        rig.camera = Camera::Chase;
                        cut = true;
                    }
                    Action::Course(step) if ready && !capture => {
                        let next = pending.unwrap_or(race.track.course).offset(step);
                        pending = (next != race.track.course).then_some(next);
                        hud = true;
                    }
                    Action::Select(step) if ready => {
                        race.select(
                            (race.shells[0] as isize + step).rem_euclid(race::CARS as isize)
                                as usize,
                        );
                        cut = true;
                    }
                    Action::Density => density = !density,
                    Action::Telemetry => {
                        telemetry = !telemetry || !hud;
                        hud = true;
                    }
                    Action::Blur if !ready && !demo => paused = true,
                    Action::Pause if !ready => paused = !paused,
                    Action::Recover if !ready && !paused => {
                        race.reset_car();
                        cut = true;
                    }
                    Action::Showcase => {
                        showcase = !showcase;
                        if ready || race.cars[0].finished.is_some() {
                            race.restart();
                        }
                        ready = false;
                        paused = false;
                        demo = true;
                        hud = !showcase;
                        rig.camera = Camera::Chase;
                        cut = true;
                    }
                    Action::Start | Action::Demo => {
                        if showcase {
                            showcase = false;
                            hud = true;
                            rig.camera = Camera::Chase;
                        }
                        let auto = matches!(action, Action::Demo);
                        let restart = ready || race.cars[0].finished.is_some();
                        if !auto || restart {
                            race.restart();
                        }
                        demo = auto && (!demo || restart);
                        ready = false;
                        paused = false;
                        cut = true;
                    }
                    Action::Camera if !ready => {
                        if showcase {
                            showcase = false;
                            hud = true;
                        }
                        rig.camera = rig.camera.next();
                        cut = true;
                    }
                    _ => {}
                }
            }
            if platform.window.is_minimized() {
                render_frame.end()?;
                if let Some(tour) = &tour {
                    tour.cancel(race.track.course)?;
                    break;
                }
                #[cfg(feature = "audio")]
                if let Some(audio) = &mut sound {
                    audio.update(&race, true)?;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
                last_frame = Instant::now();
                last_sample = last_frame;
                cut = true;
                continue;
            }
        }
        if density != checks_applied {
            world.checker.apply(render_frame.materials(), density)?;
            checks_applied = density;
            cut = true;
        }
        render_frame.latency_marker(ConsumerMarker::SimulationStart);
        let playing = tour.as_ref().is_none_or(tour::Tour::running);
        let active = lit && !paused && !ready && playing;
        if !photo && active && !(sequence && number == 0) {
            if demo {
                let hold = if showcase { 1.8 } else { 7. };
                if race.cars[0].finished.is_some_and(|t| race.time - t >= hold) {
                    race.restart();
                    cut = true;
                }
                race.demo(dt);
            } else {
                race.update(dt, input);
            }
            cut |= race.recovered;
        }
        render_frame.latency_marker(ConsumerMarker::SimulationEnd);
        #[cfg(feature = "audio")]
        if let Some(audio) = &mut sound {
            audio.update(&race, !active)?;
        }
        if !paused && !photo && lit && playing && warmup == 0 {
            elapsed += dt;
        }
        if showcase {
            let camera = Camera::showcase(&race);
            cut |= camera != rig.camera;
            rig.camera = camera;
        }
        let status = hud::Status {
            loading: pending,
            playstation: platform.as_ref().is_some_and(Platform::playstation),
            demo,
            ready,
            paused,
            telemetry,
            density,
            compiling: !lit,
            speed: race.cars[0].velocity.length(),
        };
        let show_grid = ready && (!photo || options.camera.is_none());
        rig.driving = !demo && !ready && race.cars[0].finished.is_none();
        let shot = if let Some((eye, target)) = options.view {
            camera::Shot::new(eye, target, glam::Vec3::Y, 0.78, 11., eye.distance(target))
        } else if showcase {
            rig.shoot_showcase(&race, if active && !photo { dt } else { 0. }, cut, elapsed)
        } else {
            rig.shoot(&race, dt, cut, show_grid, elapsed)
        };
        let output = options
            .sequence
            .as_ref()
            .filter(|_| warmup == 0 && number.is_multiple_of(options.stride))
            .map(|dir| dir.join(format!("frame-{number:06}.png")));
        let frame = Frame {
            dt,
            race: &race,
            shot,
            cut,
            status,
            hud: hud || (paused && !offscreen),
            capture: output.is_some() || (photo && limit == Some(number + 1)),
        };
        lit = screen.draw(render_frame, &mut world, frame)?;
        cut = !lit;
        if lit {
            if warmup != 0 {
                warmup -= 1;
                continue;
            }
            if let Some(tour) = &mut tour {
                match tour.frame(race.track.course, Instant::now())? {
                    tour::Step::Stay => {}
                    tour::Step::Load(next) => pending = Some(next),
                    tour::Step::Exit => break,
                }
            }
            if let Some(path) = output {
                screen.finish(&mut engine, Some(&path))?;
            }
            number += 1;
            if limit == Some(number) {
                if let Some(dir) = &options.gallery {
                    let here = race.track.course;
                    screen.finish(&mut engine, Some(&dir.join(format!("{here}.png"))))?;
                    let next = here.offset(1);
                    if next != course {
                        pending = Some(next);
                        number = 0;
                        continue;
                    }
                }
                break;
            }
        }
    }
    #[cfg(feature = "audio")]
    drop(sound);
    if let Some(d) = &display {
        d.wait_idle();
        if !samples.is_empty() {
            report_pacing(d, &samples);
        }
    }
    screen.finish(&mut engine, options.photo.as_deref())?;
    screen.flush_captures(0)?;
    drop(screen);
    drop(world);
    drop(display);
    drop(platform);
    drop(engine);
    Ok(())
}
