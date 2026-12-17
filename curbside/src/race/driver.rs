use glam::Vec3;

use super::{
    CARS, Car, DT, Input, Track, WHEELBASE,
    physics::{cruise_throttle, steer_limit},
};

pub(super) struct Driver(pub(super) usize);

impl Driver {
    pub(super) fn lane(&self) -> f32 {
        [0.23, -0.25, 0.72, -0.69][self.0]
    }

    fn line(
        &self,
        track: &Track,
        cars: &[Car; CARS],
        station: f32,
        ahead: &super::track::Section,
    ) -> f32 {
        let car = &cars[self.0];
        let road = track.sample(car.progress);
        let lane = road.lateral(car.pos);
        let cut = [0.32, 0.21, 0.14, 0.27][self.0];
        let apex = [0.40, -0.18, 0.85, -0.46][self.0];
        let mut target = self.lane() + cut * track.line(station - apex);

        // Give a nearby rival a car width to complete a pass. Use the same
        // pre-step snapshot for both drivers, independent of ECS ordering.
        for (j, rival) in cars.iter().enumerate() {
            let delta = rival.pos - car.pos;
            if j == self.0 || delta.length_squared() > 16. {
                continue;
            }
            let gap = delta.dot(road.forward);
            if !(-0.6..3.).contains(&gap) {
                continue;
            }
            let section = track.sample(rival.progress);
            let other = section.lateral(rival.pos);
            let space = 0.48 * ((3. - gap) / 2.).min(1.);
            if lane > other {
                target = target.max(other + space);
            } else {
                target = target.min(other - space);
            }
        }
        let clearance = (ahead.half_width - 0.3).min(1.06);
        target = target.clamp(-clearance, clearance);
        for wall in &track.obstacles {
            let delta = wall.pos - ahead.pos;
            if delta.length_squared() > 25. {
                continue;
            }
            let side = ahead.right.with_y(0.);
            let center = delta.dot(side);
            let half = 0.5 * (wall.rotation().inverse() * side).abs().dot(wall.size);
            let t = ((5. - delta.dot(ahead.forward).abs()) / 3.).clamp(0., 1.);
            let space = center.abs() - half - 0.3;
            let adjust = (target * center.signum() - space).max(0.);
            target -= center.signum() * adjust * t * t * (3. - 2. * t);
        }
        target
    }

    pub(super) fn control(&self, track: &Track, cars: &[Car; CARS], time: f32) -> Input {
        let i = self.0;
        // The front row can be caught before it fans out. React early
        // when a car directly behind is closing on the launch straight.
        let car = &cars[i];
        let chased = time < 0.75
            && cars.iter().any(|rival| {
                let gap = rival.pos - car.pos;
                let closing = car.velocity.z - rival.velocity.z;
                gap.x.abs() < 0.26 && gap.z > 0. && gap.z - (0.75 - time) * closing < 0.48
            });
        if !chased && time < [0.076, 0.168, 0.094, 0.045][i] {
            return Input::default();
        }
        let speed = car.velocity.dot(car.rotation * Vec3::NEG_Z);
        let station = car.progress + 0.62 + [0.17, 0.192, 0.184, 0.156][i] * speed.max(0.);
        let road = track.sample(station);
        let lane = self.line(track, cars, station, &road);
        let target = road.pos + road.right * lane;
        let local = car.rotation.inverse() * (target - car.pos);
        let bend = 2. * WHEELBASE * local.x / local.length_squared();
        let steer = (bend.atan() / steer_limit(speed)).clamp(-1., 1.);

        let top = [9.35 + 0.48 * (car.lap - 1) as f32, 10.1, 9.66, 8.94][i];
        let cornering = [8.15, 7.75, 7.94, 8.45][i];
        let braking = [7.45, 6.65, 7.75, 7.25][i];
        let desired = if car.finished.is_some() {
            4.
        } else {
            track.target_speed(car.progress, lane, top, cornering, braking)
        };
        // Lift when either axle runs off the lip. Roll back onto the power
        // once both axles have found grip, as on the exit of a corner.
        let [fl, fr, rl, rr] = car.load;
        let throttle = if fl + fr == 0. || rl + rr == 0. {
            0.
        } else if chased {
            1.
        } else {
            let demand = (desired - speed) * 0.78 + cruise_throttle(speed);
            let attack = [12., 8., 6.5, 10.][i] * DT;
            let ceiling = [0.90, 0.82, 0.75, 0.87][i];
            demand.clamp(-0.73, (car.throttle.max(0.) + attack).min(ceiling))
        };
        Input {
            throttle,
            steer,
            drift: false,
        }
    }
}
