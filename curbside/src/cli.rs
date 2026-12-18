use crate::{camera::Camera, course::Course, race};
use anyhow::{Context, Result, bail, ensure};
use std::path::PathBuf;

#[derive(Default)]
pub(crate) struct Options {
    pub size: [u32; 2],
    pub car: usize,
    pub camera: Option<Camera>,
    pub view: Option<(glam::Vec3, glam::Vec3)>,
    pub pack: Option<PathBuf>,
    pub photo: Option<PathBuf>,
    pub window_photo: bool,
    pub sequence: Option<PathBuf>,
    pub mixdown: Option<String>,
    pub gallery: Option<PathBuf>,
    pub stride: usize,
    pub fps: Option<u32>,
    pub at: Option<f32>,
    pub frames: Option<usize>,
    pub elevation: Option<f32>,
    pub hud: bool,
    pub telemetry: bool,
    pub density: bool,
    pub demo: bool,
    pub showcase: bool,
    pub tour: Option<u32>,
    pub tour_sync: bool,
    pub mute: bool,
    pub packs: Option<PathBuf>,
    pub cache: Option<PathBuf>,
    pub course: Option<Course>,
}

impl Options {
    #[expect(clippy::print_stdout, reason = "command-line help and course listing")]
    pub(crate) fn parse() -> Result<Self> {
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
                "--cook" | "--export-routes" => {
                    bail!("Cooking moved to `cargo xtask cook` and `cargo xtask export-routes`.")
                }
                "--gallery" => s.gallery = Some(take()?.into()),
                "--course" => s.course = Some(take()?.parse()?),
                "--list-courses" => {
                    for course in Course::ALL {
                        let track = race::Track::new(course);
                        println!(
                            "{course:14}  {:14}   {:.1} m   {} jumps",
                            course.profile().name,
                            track.length,
                            track.ramps.len()
                        );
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
                "--packs" => s.packs = Some(take()?.into()),
                "--cache" => s.cache = Some(take()?.into()),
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
  --list-courses | --course ID
  --packs DIRECTORY | --pack FILE    --cache DIRECTORY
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
                !s.mute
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
                s.pack.is_none()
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
            s.packs.is_none() || s.pack.is_none(),
            "choose --packs or --pack"
        );
        Ok(s)
    }

    pub(crate) fn capture(&self) -> bool {
        self.photo.is_some() || self.gallery.is_some() || self.sequence.is_some()
    }

    pub(crate) fn offscreen(&self) -> bool {
        self.capture() && !self.window_photo
    }

    pub(crate) fn pack_dir(&self) -> Result<PathBuf> {
        if let Some(dir) = &self.packs {
            return Ok(dir.clone());
        }
        if let Some(path) = &self.pack {
            return Ok(path.parent().context("--pack needs a filename")?.to_owned());
        }
        let shipped = std::env::current_exe()?.with_file_name("packs");
        Ok(if shipped.is_dir() {
            shipped
        } else {
            PathBuf::from("target/curbside")
        })
    }
}
