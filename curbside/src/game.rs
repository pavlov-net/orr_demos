use crate::{
    camera::{Camera, Rig, Shot},
    cli::Options,
    course::Course,
    hud::Status,
    platform::Action,
    race::{CARS, Input, Race},
    render::Frame,
};

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Grid,
    Manual,
    Autopilot,
    Showcase,
}

pub(crate) struct Game {
    pub race: Race,
    pub next: Option<Course>,
    available: Vec<Course>,
    pub density: bool,
    pub cut: bool,
    rig: Rig,
    mode: Mode,
    paused: bool,
    hud: bool,
    telemetry: bool,
    elapsed: f32,
    teleported: [bool; CARS],
}

impl Game {
    pub(crate) fn new(mut race: Race, options: &Options, available: Vec<Course>) -> Self {
        race.select(options.car);
        let mode = if options.showcase {
            Mode::Showcase
        } else if options.demo || options.at.is_some() || options.sequence.is_some() {
            Mode::Autopilot
        } else {
            Mode::Grid
        };
        Self {
            race,
            rig: Rig::new(options.camera.unwrap_or_default()),
            mode,
            paused: false,
            hud: options.hud && !options.offscreen() && !options.showcase,
            telemetry: options.telemetry,
            density: options.density,
            next: None,
            available,
            elapsed: 0.,
            cut: true,
            teleported: [false; CARS],
        }
    }

    pub(crate) fn change_course(&mut self, mut race: Race, options: &Options) {
        race.select(self.race.shells[0]);
        self.race = race;
        self.rig = Rig::new(if options.capture() {
            options.camera.unwrap_or_default()
        } else {
            Camera::Chase
        });
        self.cut = true;
        self.elapsed = 0.;
    }

    fn restart(&mut self) {
        self.race.restart();
        self.teleported.fill(true);
        self.cut = true;
    }

    pub(crate) fn action(&mut self, action: Action) {
        use Mode::*;
        let grid = self.mode == Grid;
        let finished = self.race.cars[0].finished.is_some();
        match action {
            Action::Hud => self.hud = !self.hud,
            Action::Grid => {
                self.mode = Grid;
                self.paused = false;
                self.hud = true;
                self.restart();
                self.rig.camera = Camera::Chase;
            }
            Action::Course(step) if grid => {
                let here = self.race.track.course;
                let selected = self.next.unwrap_or(here);
                let index = self
                    .available
                    .iter()
                    .position(|&id| id == selected)
                    .unwrap();
                let next = self.available
                    [(index as isize + step).rem_euclid(self.available.len() as isize) as usize];
                self.next = (next != here).then_some(next);
                self.hud = true;
            }
            Action::Select(step) if grid => {
                self.race.select(
                    (self.race.shells[0] as isize + step).rem_euclid(CARS as isize) as usize,
                );
                self.teleported.fill(true);
                self.cut = true;
            }
            Action::Density => self.density = !self.density,
            Action::Telemetry => {
                self.telemetry = !self.telemetry || !self.hud;
                self.hud = true;
            }
            Action::Blur if self.mode == Manual => self.paused = true,
            Action::Pause if !grid => self.paused = !self.paused,
            Action::Recover if !grid && !self.paused => self.race.reset_car(),
            Action::Showcase => {
                if grid || finished {
                    self.restart();
                }
                self.mode = if self.mode == Showcase {
                    Autopilot
                } else {
                    Showcase
                };
                self.paused = false;
                self.hud = self.mode != Showcase;
                self.rig.camera = Camera::Chase;
                self.cut = true;
            }
            Action::Start | Action::Demo => {
                if self.mode == Showcase {
                    self.hud = true;
                    self.rig.camera = Camera::Chase;
                    self.cut = true;
                }
                if action == Action::Start || grid || finished {
                    self.restart();
                }
                self.mode = if action == Action::Demo && (grid || finished || self.mode == Manual) {
                    Autopilot
                } else {
                    Manual
                };
                self.paused = false;
            }
            Action::Camera if !grid => {
                if self.mode == Showcase {
                    self.mode = Autopilot;
                    self.hud = true;
                }
                self.rig.camera = self.rig.camera.next();
                self.cut = true;
            }
            _ => {}
        }
    }

    #[cfg(feature = "audio")]
    pub(crate) fn active(&self) -> bool {
        !self.paused && self.mode != Mode::Grid
    }

    pub(crate) fn advance(&mut self, dt: f32, input: Input) {
        if self.paused {
            return;
        }
        self.elapsed += dt;
        match self.mode {
            Mode::Grid => {}
            Mode::Manual => self.race.update(dt, input),
            Mode::Autopilot | Mode::Showcase => {
                let hold = if self.mode == Mode::Showcase { 1.8 } else { 7. };
                if self.race.cars[0]
                    .finished
                    .is_some_and(|t| self.race.time - t >= hold)
                {
                    self.restart();
                }
                self.race.demo(dt);
            }
        }
    }

    pub(crate) fn frame(
        &mut self,
        options: &Options,
        dt: f32,
        playstation: bool,
        density: bool,
    ) -> Frame<'_> {
        let mut teleported = self.race.take_recoveries();
        for (car, reset) in teleported
            .iter_mut()
            .zip(std::mem::take(&mut self.teleported))
        {
            *car |= reset;
        }
        let mut cut = std::mem::take(&mut self.cut);
        if self.mode == Mode::Showcase {
            let camera = Camera::showcase(&self.race);
            cut |= camera != self.rig.camera;
            self.rig.camera = camera;
        }
        cut |= teleported[0] && self.rig.camera != Camera::Tide && options.view.is_none();
        let ready = self.mode == Mode::Grid;
        self.rig.driving = self.mode == Mode::Manual && self.race.cars[0].finished.is_none();
        let shot = if let Some((eye, target)) = options.view {
            Shot::new(eye, target, glam::Vec3::Y, 0.78, 11., eye.distance(target))
        } else if self.mode == Mode::Showcase {
            self.rig.shoot_showcase(
                &self.race,
                if self.paused { 0. } else { dt },
                cut,
                self.elapsed,
            )
        } else {
            let grid = ready && (!options.capture() || options.camera.is_none());
            self.rig.shoot(&self.race, dt, cut, grid, self.elapsed)
        };
        let status = Status {
            courses: &self.available,
            playstation,
            demo: matches!(self.mode, Mode::Autopilot | Mode::Showcase),
            ready,
            paused: self.paused,
            telemetry: self.telemetry,
            density,
            compiling: false,
            speed: self.race.cars[0].velocity.length(),
        };
        Frame {
            race: &self.race,
            shot,
            cut,
            teleported,
            status,
            hud: self.hud || self.paused,
        }
    }
}
