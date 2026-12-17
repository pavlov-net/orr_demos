use crate::{
    course::Course,
    race::{Car, Race},
};
use glam::{Quat, Vec3, vec3};
use orr::{
    math::camera::rh::view,
    scene::{DepthOfField, Focus, Lens, Projection},
};

#[derive(Clone, Copy, Default, PartialEq)]
pub(crate) enum Camera {
    #[default]
    Chase,
    Bumper,
    Wide,
    Trackside,
    Roadside,
    Grid,
    Lead,
    Crane,
    Tide,
}

impl Camera {
    // A straight seen first from a tripod and later from the opposite verge.
    fn roadside(course: Course) -> f32 {
        match course {
            Course::Pier07 => 334.5,
            Course::Glasshouse => 218.,
            Course::Supermarket => 45.,
            Course::Groundwork => 189.,
            Course::Frost => 179.,
            Course::Library => 133.,
        }
    }

    pub(crate) fn showcase(race: &Race) -> Self {
        let car = &race.cars[0];
        if race.time < 0. {
            return Self::Grid;
        }
        if car.finished.is_some() {
            return Self::Lead;
        }
        let lap = car.lap - 1;
        let meters = car.progress - (lap as f32) * race.track.length;
        // Cut by distance so a jump stays in the same shot from takeoff to landing.
        use Camera::*;
        let chase = [Chase, Wide, Trackside];
        let wide = [Wide, Crane, Lead];
        let crane = [Crane, Wide, Chase];
        let lead = [Lead, Chase, Wide];
        let side = [Trackside, Lead, Crane];
        let pass = [Roadside, Trackside, Roadside];
        let tripod = Self::roadside(race.track.course);
        let jump = |i: usize| race.track.ramps[i].station;
        let edit = |cuts: &[(f32, [Self; 3])]| {
            cuts.iter()
                .find(|(end, _)| meters < *end)
                .map_or(lead, |(_, angles)| *angles)[lap as usize]
        };
        match race.track.course {
            Course::Pier07 => edit(&[
                (16., [Chase, Wide, Trackside]),
                (42., [Lead, Chase, Wide]),
                (76., [Trackside, Lead, Crane]),
                (102., [Crane, Wide, Chase]),
                (126., [Chase, Trackside, Lead]),
                (156., [Wide, Chase, Trackside]),
                (179., [Lead, Crane, Wide]),
                (207., [Chase, Lead, Crane]),
                (232., [Crane, Wide, Chase]),
                (252., [Trackside, Chase, Lead]),
                (279., [Wide, Lead, Trackside]),
                (306., [Chase, Crane, Wide]),
                (tripod - 8.5, [Lead, Chase, Crane]),
                (tripod + 8.5, pass),
                (368., [Crane, Wide, Chase]),
                (386., [Wide, Lead, Crane]),
                (411., [Chase, Trackside, Lead]),
            ]),
            Course::Glasshouse => edit(&[
                (jump(0) + 11., chase),
                (46., lead),
                (69., wide),
                (94., side),
                (jump(1) - 11., crane),
                (jump(1) + 12., chase),
                (161., wide),
                (183., lead),
                (tripod - 8.5, crane),
                (tripod + 8.5, pass),
                (jump(2) - 10., chase),
                (jump(2) + 12., side),
                (289., lead),
                (jump(3) - 11., wide),
                (jump(3) + 11., crane),
                (350., side),
                (373., lead),
                (395., chase),
                (413., wide),
            ]),
            Course::Supermarket => edit(&[
                (tripod - 8.5, chase),
                (tripod + 8.5, pass),
                (jump(1) - 12., crane),
                (jump(1) + 12., wide),
                (jump(2) - 12., lead),
                (jump(2) + 12., side),
                (190., chase),
                (211., lead),
                (232., crane),
                (251., wide),
                (jump(3) - 11., side),
                (jump(3) + 11., chase),
                (319., lead),
                (342., wide),
                (364., side),
                (386., crane),
                (408., chase),
            ]),
            Course::Groundwork => edit(&[
                (jump(0) + 11., wide),
                (49., lead),
                (jump(1) - 11., crane),
                (jump(1) + 11., chase),
                (117., side),
                (jump(2) - 13., lead),
                (tripod - 8.5, wide),
                (tripod + 8.5, pass),
                (224., chase),
                (251., crane),
                (275., lead),
                (jump(3) - 11., wide),
                (jump(3) + 12., side),
                (344., lead),
                (jump(4) - 13., crane),
                (jump(4) + 12., chase),
                (414., side),
                (440., wide),
                (462., crane),
            ]),
            Course::Frost => edit(&[
                (jump(0) + 12., chase),
                (41., lead),
                (jump(1) - 12., wide),
                (jump(1) + 11., side),
                (106., crane),
                (127., lead),
                (tripod - 8.5, chase),
                (tripod + 8.5, pass),
                (212., wide),
                (236., side),
                (262., crane),
                (jump(3) - 10., lead),
                (jump(3) + 12., wide),
                (335., chase),
                (356., side),
                (379., lead),
                (400., crane),
                (421., chase),
                (441., side),
            ]),
            Course::Library => edit(&[
                (jump(0) + 12., wide),
                (52., lead),
                (75., crane),
                (jump(1) - 12., side),
                (tripod - 8.5, chase),
                (tripod + 8.5, pass),
                (165., wide),
                (189., lead),
                (213., side),
                (240., chase),
                (jump(2) - 13., crane),
                (jump(2) + 11., wide),
                (312., side),
                (332., lead),
                (353., crane),
                (373., chase),
                (395., side),
            ]),
        }
    }

    pub(crate) fn next(self) -> Self {
        match self {
            Self::Chase => Self::Bumper,
            Self::Bumper => Self::Wide,
            Self::Wide => Self::Trackside,
            Self::Trackside => Self::Lead,
            Self::Lead => Self::Crane,
            _ => Self::Chase,
        }
    }
}

pub(crate) struct Shot {
    pub eye: Vec3,
    pub rotation: Quat,
    pub projection: Projection,
    pub lens: Lens,
}

#[derive(Default)]
struct Spring {
    position: Vec3,
    velocity: Vec3,
    previous: Vec3,
}

impl Spring {
    // Exact critically damped motion between linearly interpolated samples.
    // Feed forward the drone's horizontal travel to keep pace on the straights.
    fn follow(
        &mut self,
        goal: Vec3,
        delay: Vec3,
        dt: f32,
        initial: Option<Vec3>,
        moving: bool,
    ) -> Vec3 {
        if let Some(velocity) = initial {
            self.previous = goal;
            self.position = goal;
            self.velocity = velocity;
        } else if dt > 0. {
            let speed = (goal - self.previous) / dt;
            let lag = if moving { Vec3::Y * speed.y } else { speed } * delay;
            let omega = 2. / delay;
            let error = self.position - self.previous + lag;
            let slope = self.velocity - speed + omega * error;
            let decay = (-omega * dt).exp();
            self.position = goal - lag + (error + slope * dt) * decay;
            self.velocity = speed + (slope - omega * (error + slope * dt)) * decay;
            self.previous = goal;
        }
        self.position
    }
}

#[derive(Default)]
pub(crate) struct Rig {
    pub camera: Camera,
    pub driving: bool,
    heading: f32,
    height: f32,
    speed: f32,
    drone: Spring,
    gimbal: Spring,
}

impl Rig {
    pub(crate) fn new(camera: Camera) -> Self {
        Self {
            camera,
            ..Self::default()
        }
    }

    // Keep suspension travel out of the aim point. The road is the vertical
    // reference until the car starts climbing a ramp.
    fn subject(car: Car, road_y: f32) -> Vec3 {
        car.pos
            .with_y(road_y + 0.087 + (car.pos.y - road_y - 0.018).max(0.))
    }

    fn ramp_lift(race: &Race, pos: Vec3) -> f32 {
        race.track
            .ramps
            .iter()
            .map(|ramp| {
                let lip = ramp.pos + ramp.rotation * (ramp.size * vec3(0., 0.5, -0.5));
                let d = (pos - lip).with_y(0.).length_squared();
                (lip.y - race.track.sample(ramp.station).pos.y) * (-d / 10.).exp()
            })
            .sum()
    }

    pub(crate) fn shoot_showcase(&mut self, race: &Race, dt: f32, cut: bool, clock: f32) -> Shot {
        let car = race.render_car(0);
        let s = car.progress;
        let road = race.track.sample(s);
        let speed = car.velocity.dot(road.forward);
        let swing = (clock * 1.13).sin();
        let lift = (clock * 0.86).cos();
        let lane = road.lateral(car.pos);
        let tripod = Camera::roadside(race.track.course);
        let (station, side, height, pace, lead, fov, aperture) = match self.camera {
            Camera::Roadside if car.lap == 1 => {
                let (side, height) = match race.track.course {
                    Course::Pier07 => (1.26, 1.55),
                    Course::Supermarket => (-1.26, 0.36),
                    _ => (1.26, 0.36),
                };
                (tripod, side, height, 0., 0.14, 1.12, 10.)
            }
            Camera::Roadside => {
                let center = (car.lap - 1) as f32 * race.track.length + tripod;
                (
                    center + 0.24 * (s - center),
                    -1.23,
                    if race.track.course == Course::Pier07 {
                        1.35
                    } else {
                        0.52
                    },
                    0.24,
                    0.12,
                    1.02,
                    9.,
                )
            }
            Camera::Chase => (
                s - 0.91 - 0.12 * lift,
                lane * 0.52 + 0.41 * swing,
                0.33 + 0.09 * lift,
                1.,
                0.39,
                0.83,
                5.6,
            ),
            Camera::Wide => (
                s - 1.53,
                -0.72 * swing,
                0.76 + 0.21 * lift,
                1.,
                0.64,
                0.87,
                8.,
            ),
            Camera::Lead => (
                s + 1.24 + 0.19 * lift,
                -0.46 + 0.46 * swing,
                0.34 - 0.11 * lift,
                1.,
                -0.12,
                0.62,
                4.8,
            ),
            Camera::Trackside => (
                s + 0.82 * swing,
                1.17,
                0.32 + 0.079 * lift,
                1.,
                0.11,
                0.69,
                4.8,
            ),
            Camera::Crane => (
                s - 1.39,
                -0.85 * lift,
                1.16 + 0.21 * swing,
                1.,
                0.32,
                0.85,
                6.3,
            ),
            Camera::Grid | Camera::Bumper | Camera::Tide => {
                return self.shoot(race, dt, cut, false, clock);
            }
        };
        let rail = race.track.sample(station);
        // Start climbing before reaching a lip, independently of the chassis.
        let mut goal = rail.pos + rail.right * side + Vec3::Y * height;
        if self.camera != Camera::Roadside {
            goal.y += Self::ramp_lift(race, road.pos);
        }
        // Arc in over the lane when the dolly approaches a shoulder prop.
        // Raising the eye alone can still hide the car behind the far edge.
        if matches!(self.camera, Camera::Trackside | Camera::Lead) {
            let inward = race
                .track
                .obstacles
                .iter()
                .map(|object| {
                    let d = (goal - object.pos).with_y(0.).length();
                    let t = ((5. - d) / 3.5).clamp(0., 1.);
                    t * t * (3. - 2. * t)
                })
                .fold(0_f32, f32::max);
            goal += (Vec3::Y * 0.92 - rail.right * side * 0.72) * inward;
        }
        let start = cut.then_some(rail.forward * speed * pace);
        let mut eye = self.drone.follow(goal, Vec3::splat(0.19), dt, start, true);
        let offset = rail.lateral(eye);
        let limit = rail.half_width - 0.19;
        eye += (offset.clamp(-limit, limit) - offset) * rail.right;

        let subject = Self::subject(car, road.road_y(car.pos));
        let ahead = race.track.sample(s + lead).pos - road.pos;
        let direct = subject - eye;
        let aim = self.gimbal.follow(
            direct + ahead,
            Vec3::splat(0.064),
            dt,
            cut.then_some(Vec3::ZERO),
            false,
        );
        // Reserve room for the body through the quickest part of a landing.
        let axis = direct.normalize();
        let margin = 2. * (0.145_f32 * fov).sin();
        let aim = axis + (aim.normalize() - axis).clamp_length_max(margin);
        let focus = direct.dot(aim.normalize());
        Shot::new(eye, eye + aim, Vec3::Y, fov, aperture, focus)
    }

    fn chase(&mut self, race: &Race, car: Car, dt: f32, cut: bool) -> Shot {
        let wide = self.camera == Camera::Wide;
        // Heading and aim delays add up in a turn. Keep the vertical springs
        // independent so faster steering feedback doesn't amplify landings.
        let (yaw_rate, mount_delay, aim_delay) = if self.driving {
            (26., vec3(0.036, 0.17, 0.036), vec3(0.018, 0.082, 0.018))
        } else {
            (8., Vec3::splat(0.17), Vec3::splat(0.082))
        };
        let velocity = car.velocity.with_y(0.);
        let speed = velocity.length();
        let nose = (car.rotation * Vec3::NEG_Z).with_y(0.).normalize_or_zero();
        // Follow the direction of travel in a slide, while keeping the
        // camera behind the car when reversing.
        let travel = nose + velocity.normalize_or_zero() * velocity.dot(nose).clamp(0., 1.);
        let yaw = (-travel.x).atan2(-travel.z);
        if cut {
            self.speed = speed;
            self.heading = yaw;
        } else {
            self.speed += (speed - self.speed) * (1. - (-5. * dt).exp());
            let delta = yaw - self.heading;
            self.heading += delta.sin().atan2(delta.cos()) * (1. - (-yaw_rate * dt).exp());
        }
        let forward = Quat::from_rotation_y(self.heading) * Vec3::NEG_Z;
        let road = race.track.sample(car.progress);
        let height = if wide {
            0.69
        } else {
            0.265 + self.speed * 0.009
        };
        let distance = if wide {
            1.26
        } else {
            0.67 + self.speed * 0.014
        };
        let behind = race.track.sample(car.progress - distance);
        let mount = car.pos.with_y(
            behind.road_y(car.pos - forward * distance) + height + Self::ramp_lift(race, car.pos),
        );
        let eye = self.drone.follow(
            mount - forward * distance,
            mount_delay,
            dt,
            cut.then_some(velocity),
            true,
        );
        let direct = Self::subject(car, road.road_y(car.pos)) - eye;
        let lead = if wide { 0.68 } else { 0.32 };
        let aim = self.gimbal.follow(
            direct + (forward + nose) * (0.5 * lead),
            aim_delay,
            dt,
            cut.then_some(Vec3::ZERO),
            false,
        );
        let fov = 0.83 + 0.011 * self.speed;
        let axis = direct.normalize();
        let aim = axis + (aim.normalize() - axis).clamp_length_max(2. * (0.14 * fov).sin());
        let focus = (car.pos + Vec3::Y * 0.087 - eye).dot(aim.normalize());
        Shot::new(
            eye,
            eye + aim,
            Vec3::Y,
            fov,
            if wide { 9. } else { 5.6 },
            focus,
        )
    }

    pub(crate) fn shoot(
        &mut self,
        race: &Race,
        dt: f32,
        cut: bool,
        ready: bool,
        clock: f32,
    ) -> Shot {
        let car = race.render_car(0);
        let mode = if ready { Camera::Grid } else { self.camera };
        if matches!(mode, Camera::Chase | Camera::Wide) {
            return self.chase(race, car, dt, cut);
        }
        let forward = car.rotation * Vec3::NEG_Z;
        let yaw = (-forward.x).atan2(-forward.z);
        if cut {
            self.heading = yaw;
            self.height = car.pos.y;
        } else {
            let delta = yaw - self.heading;
            self.heading += delta.sin().atan2(delta.cos()) * (1. - (-24. * dt).exp());
            self.height += (car.pos.y - self.height) * (1. - (-15. * dt).exp());
        }
        let travel = Quat::from_rotation_y(self.heading);
        let origin = car.pos.with_y(self.height);
        let (eye, target, fov, aperture, focus) = match mode {
            Camera::Grid => {
                let phase = 0.68 + 0.22 * (clock * 0.30).sin();
                let eye = car.pos
                    + travel
                        * vec3(
                            0.61 * phase.sin(),
                            0.158 + 0.025 * (clock * 0.38).sin(),
                            0.61 * phase.cos(),
                        );
                (
                    eye,
                    car.pos + travel * vec3(-0.18, 0.123, 0.02),
                    0.78,
                    3.4,
                    0.51,
                )
            }
            Camera::Chase | Camera::Wide => unreachable!(),
            Camera::Bumper => {
                let eye = car.pos + car.rotation * vec3(0., 0.076, -0.233);
                (eye, eye + forward, 1.03, 22., 0.58)
            }
            Camera::Trackside | Camera::Roadside => {
                let road = race.track.sample(car.progress - 0.36);
                let lift = self.height - race.track.sample(car.progress).road_y(car.pos);
                let eye = road.pos
                    + road.right * (road.half_width - 0.22)
                    + Vec3::Y * (0.12 + lift * 0.66);
                let target = origin + Vec3::Y * 0.091;
                (eye, target, 0.56, 3.5, eye.distance(target))
            }
            Camera::Lead => {
                let ahead = race.track.sample(car.progress + 1.08);
                let lift = self.height - race.track.sample(car.progress).road_y(car.pos);
                let eye = ahead.pos - ahead.right * 0.49 + Vec3::Y * (0.19 + lift);
                let target = car.pos + Vec3::Y * 0.131;
                (eye, target, 0.55, 3.2, eye.distance(target))
            }
            Camera::Tide => {
                let eye = vec3(18.3, 0.24, 16.62);
                let target = vec3(16.15, -0.96, 18.6);
                (eye, target, 0.9, 11., eye.distance(target))
            }
            Camera::Crane => {
                let behind = race.track.sample(car.progress - 1.20);
                let eye = behind.pos - behind.right * 0.68 + Vec3::Y * 1.61;
                let target = origin + travel * Vec3::NEG_Z * 0.32;
                (eye, target, 0.89, 2.5, eye.distance(target))
            }
        };
        let up = if mode == Camera::Bumper {
            car.rotation * Vec3::Y
        } else {
            Vec3::Y
        };
        Shot::new(eye, target, up, fov, aperture, focus)
    }
}

impl Shot {
    pub(crate) fn new(
        eye: Vec3,
        target: Vec3,
        up: Vec3,
        fov: f32,
        aperture: f32,
        focus: f32,
    ) -> Self {
        let lens = Lens {
            shutter: 0.055,
            depth_of_field: Some(DepthOfField {
                f_number: aperture,
                focus: Focus::Manual { distance_m: focus },
                blades: 0,
                round_at_f_number: 2.,
                max_coc: 0.024,
            }),
            ..Default::default()
        };
        Shot {
            eye,
            rotation: view::look_at_quat(eye, target, up).inverse(),
            projection: Projection {
                fov_y: fov,
                near: 0.012,
            },
            lens,
        }
    }
}

#[test]
fn driving_cameras_respond_on_turn_in_and_keep_up_in_the_bend() {
    let race = Race::new(crate::assets::Pavement::uniform(0));
    // A 3 m radius bend at 6 m/s isolates camera delay from steering and tire response.
    let dt = 0.01;
    let rate = 2.;
    for camera in [Camera::Chase, Camera::Wide] {
        let mut rig = Rig::new(camera);
        rig.driving = true;
        let mut car = race.cars[0];
        for frame in 0..=50 {
            let yaw: f32 = rate * frame as f32 * dt;
            car.pos = vec3(yaw.cos() - 1., 0., -yaw.sin()) * 3.;
            car.rotation = Quat::from_rotation_y(yaw);
            car.velocity = car.rotation * Vec3::NEG_Z * 6.;
            let shot = rig.chase(&race, car, dt, frame == 0);
            let look = shot.rotation * Vec3::NEG_Z;
            let heading = (-look.x).atan2(-look.z);
            if frame == 6 {
                assert!(heading > 0.2 * yaw, "turned only {heading} rad in 60 ms");
            }
            if frame == 50 {
                let lag = (yaw - heading) / rate;
                assert!(lag.abs() < 0.065, "camera trails by {lag} s");
            }
        }
    }
}

#[test]
fn chase_ignores_suspension_motion() {
    let race = Race::new(crate::assets::Pavement::uniform(0));
    let mut car = race.cars[0];
    let mut rig = Rig::default();
    let dt = 1. / 60.;
    let reference = rig.chase(&race, car, dt, true);
    for (rise, velocity) in [(0.008, 0.4), (-0.006, -0.4), (0.002, 0.2)] {
        car.pos.y = rise;
        car.velocity.y = velocity;
        car.rotation = Quat::from_rotation_x(rise / 0.26);
        let shot = rig.chase(&race, car, dt, false);
        assert!(shot.eye.distance(reference.eye) < 1e-5);
        assert!((shot.rotation * Vec3::NEG_Z).distance(reference.rotation * Vec3::NEG_Z) < 1e-5);
    }
}

#[test]
fn follow_cameras_frame_the_car_and_clear_the_ramps() {
    for course in Course::ALL {
        check_follow_cameras(course);
    }
}

#[cfg(test)]
fn check_follow_cameras(course: Course) {
    let mut race = Race::new(crate::assets::Pavement::for_course(course));
    let mut rig = Rig::default();
    let mut chase = Rig::default();
    let mut wide = Rig::new(Camera::Wide);
    let dt = 1. / 60.;
    for frame in 0..90 * crate::race::LAPS * 60 {
        race.demo(dt);
        let camera = Camera::showcase(&race);
        let cut = frame == 0 || rig.camera != camera;
        rig.camera = camera;
        let clock = frame as f32 * dt;
        let shots = [
            ("showcase", rig.shoot_showcase(&race, dt, cut, clock)),
            ("chase", chase.shoot(&race, dt, frame == 0, false, clock)),
            ("wide", wide.shoot(&race, dt, frame == 0, false, clock)),
        ];
        if camera == Camera::Grid {
            continue;
        }
        let car = race.render_car(0);
        let target = car.pos + Vec3::Y * 0.08;
        for (mode, shot) in shots {
            let local = shot.rotation.inverse() * (target - shot.eye);
            let half_height = -local.z * (0.5 * shot.projection.fov_y).tan();
            assert!(
                local.y.abs() < 0.85 * half_height && local.x.abs() < 1.5 * half_height,
                "{course} {mode} lost the car at {:.3} s: {local:?}",
                race.time
            );
            for obstacle in &race.track.obstacles {
                let local = |p| obstacle.rotation().inverse() * (p - obstacle.pos);
                let eye: Vec3 = local(shot.eye);
                let ray = local(target) - eye;
                let a = (-obstacle.size * 0.5 - eye) / ray;
                let b = (obstacle.size * 0.5 - eye) / ray;
                let entry = a.min(b).max_element().max(0.);
                let exit = a.max(b).min_element().min(1.);
                assert!(
                    entry >= exit,
                    "{course} {mode} obstructed at {:.3} s by {:?}",
                    race.time,
                    obstacle.pos
                );
            }
            for ramp in &race.track.ramps {
                let local = |p| ramp.rotation.inverse() * (p - ramp.pos);
                let eye = local(shot.eye);
                let center = local(target);
                // Clip the sightline to the slab between the ramp's two ends.
                let extent = ramp.size.z * 0.5;
                for p in [eye, center] {
                    if p.x.abs() <= ramp.size.x * 0.5 && p.z.abs() <= extent {
                        assert!(
                            p.y > ramp.size.y * 0.5,
                            "{course} {mode} below deck at {:.3} s",
                            race.time
                        );
                    }
                }
                for end in [-extent, extent] {
                    if (eye.z - end) * (center.z - end) < 0. {
                        let p = eye.lerp(center, (end - eye.z) / (center.z - eye.z));
                        assert!(
                            p.x.abs() > ramp.size.x * 0.5 || p.y > ramp.size.y * 0.5,
                            "{course} {mode} ramp occlusion at {:.3} s",
                            race.time
                        );
                    }
                }
            }
        }
        if car.finished.is_some() {
            return;
        }
    }
    panic!("{course} showcase never reached the finish");
}
