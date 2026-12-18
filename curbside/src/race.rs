use crate::assets::Pavement;
use curbside_course::track;
use glam::{Quat, Vec3};
use rapier3d::prelude::{ColliderHandle, PhysicsWorld};

pub(crate) mod marks;
pub(crate) mod spray;

#[cfg(test)]
mod bench;
mod driver;
mod physics;

use driver::Driver;
use physics::Vehicle;
pub(crate) use track::{GRID, Track};

pub(crate) const CARS: usize = GRID.len();
pub(crate) const NUMBERS: [&str; CARS] = ["07", "24", "58", "90"];
pub(crate) const LAPS: u32 = 3;
const WHEELBASE: f32 = 0.260;
pub(crate) const WHEEL_RADIUS: f32 = 0.036;
pub(crate) const WHEELS: [Vec3; 4] = [
    Vec3::new(-0.086, WHEEL_RADIUS, -0.5 * WHEELBASE),
    Vec3::new(0.086, WHEEL_RADIUS, -0.5 * WHEELBASE),
    Vec3::new(-0.086, WHEEL_RADIUS, 0.5 * WHEELBASE),
    Vec3::new(0.086, WHEEL_RADIUS, 0.5 * WHEELBASE),
];
pub(crate) const HZ: i32 = 480;
const DT: f32 = 1.0 / HZ as f32;

#[derive(Clone, Copy, Default)]
pub(crate) struct Input {
    pub throttle: f32,
    pub steer: f32,
    pub drift: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Car {
    pub pos: Vec3,
    pub rotation: Quat,
    pub velocity: Vec3,
    pub steer: [f32; 4],
    pub steering_input: f32,
    pub spin: [f32; 4],
    pub suspension: [f32; 4],
    pub squash: [f32; 4],
    pub grounded: bool,
    pub throttle: f32,
    pub braking: bool,
    pub torque_cut: [f32; 2],
    pub skid: f32,
    pub wet: [f32; 4],
    pub rpm: [f32; 4],
    pub motor_rpm: f32,
    pub slip: [f32; 4],
    pub load: [f32; 4],
    contact: [Option<Vec3>; 4],
    pub impact: f32,
    pub progress: f32,
    pub lap: u32,
    pub place: usize,
    pub lap_time: f32,
    pub best: Option<f32>,
    pub finished: Option<f32>,
}

const STALL_SECONDS: f32 = 1.25;

#[derive(Default)]
struct Timing {
    next: usize,
    lap_start: f32,
    stalled: f32,
}

impl Timing {
    fn clock(&mut self, track: &Track, car: &mut Car, prev: Vec3, s: f32, time: f32) {
        let n = track.gates.len();
        let lap = self.next / n;
        let index = self.next % n;
        let gate = track.sample(track.gates[index]);
        let before = (prev - gate.pos).dot(gate.forward);
        let after = (car.pos - gate.pos).dot(gate.forward);
        let difference = s - car.progress;
        car.progress += difference - (difference / track.length).round() * track.length;
        if car.finished.is_some() {
            return;
        }
        if before < 0.0 && after >= 0.0 {
            let fraction = -before / (after - before);
            let offset = gate.lateral(prev.lerp(car.pos, fraction));
            if offset.abs() <= gate.half_width {
                self.next += 1;
                // Rejoin official distance after reversing through a full loop.
                let target = lap as f32 * track.length + track.gates[index];
                car.progress += ((target - car.progress) / track.length).round() * track.length;
                let crossing = time - (1.0 - fraction) * DT;
                if index == 0 {
                    if lap != 0 {
                        let elapsed = crossing - self.lap_start;
                        car.best = Some(car.best.map_or(elapsed, |best| best.min(elapsed)));
                        if lap as u32 == LAPS {
                            car.finished = Some(crossing);
                            car.lap_time = elapsed;
                            return;
                        }
                        car.lap = lap as u32 + 1;
                    }
                    self.lap_start = crossing;
                }
            }
        }
        if self.next != 0 {
            car.lap_time = time - self.lap_start;
        }
    }

    fn recover(&mut self, track: &Track, cars: &mut [Car; CARS], driver: &Driver) {
        let i = driver.0;
        let gate = self.next.saturating_sub(1);
        let s = if self.next == 0 {
            -GRID[i].1
        } else {
            (gate / track.gates.len()) as f32 * track.length + track.gates[gate % track.gates.len()]
        };
        // Leave clearance to trackside obstacles and separate the rows
        // enough that a car on the inside of a bend can block only one.
        let (progress, pos, rotation) = [
            (driver.lane(), 0.0),
            (-0.68, 0.0),
            (0.68, 0.0),
            (-0.68, 1.5),
            (0.68, 1.5),
        ]
        .into_iter()
        .map(|(x, z)| {
            let road = track.sample(s - z);
            (s - z, road.pos + road.right * x, road.rotation())
        })
        .find(|(_, p, _)| {
            cars.iter()
                .enumerate()
                .all(|(j, other)| i == j || other.pos.distance(*p) > 0.56)
        })
        .expect("free recovery position");
        let car = &mut cars[i];
        *car = Car {
            pos,
            rotation,
            velocity: Vec3::ZERO,
            progress,
            steer: [0.0; 4],
            steering_input: 0.,
            throttle: 0.,
            braking: false,
            torque_cut: [0.; 2],
            skid: 0.0,
            wet: [0.; 4],
            rpm: [0.; 4],
            motor_rpm: 0.,
            slip: [0.; 4],
            load: [0.; 4],
            contact: [None; 4],
            impact: 0.0,
            suspension: [0.0; 4],
            squash: [0.; 4],
            grounded: true,
            ..*car
        };
        self.stalled = 0.0;
    }
}

struct Racer {
    vehicle: Vehicle,
    timing: Timing,
}

impl Racer {
    fn new(world: &mut PhysicsWorld, pos: Vec3) -> Self {
        Self {
            vehicle: Vehicle::new(world, pos),
            timing: Timing::default(),
        }
    }
}

pub(crate) struct Race {
    pub track: Track,
    pub cars: [Car; CARS],
    pub shells: [usize; CARS],
    previous: [Car; CARS],
    pub time: f32,
    recovered: [bool; CARS],
    racers: Vec<Racer>,
    world: PhysicsWorld,
    road: ColliderHandle,
    pub(crate) pavement: Pavement,
    pub spray: spray::Spray,
    pub marks: marks::Marks,
    ticks: i32,
    pending: f64,
}

impl Race {
    pub(crate) fn new(pavement: Pavement) -> Self {
        let track = Track::new(pavement.course);
        let (mut world, road) = physics::world(&track);
        let cars = std::array::from_fn(|i| {
            let (x, z) = GRID[i];
            Car {
                pos: Vec3::new(x, 0.0, z),
                grounded: true,
                progress: -z,
                lap: 1,
                place: CARS - i,
                ..Car::default()
            }
        });
        let racers = cars
            .iter()
            .map(|car| Racer::new(&mut world, car.pos))
            .collect();
        world.detect_collisions(&(), &());
        Self {
            track,
            cars,
            shells: std::array::from_fn(|i| i),
            previous: cars,
            time: -3.0,
            recovered: [false; CARS],
            racers,
            world,
            road,
            spray: spray::Spray::new(pavement.course),
            marks: marks::Marks::new(pavement.course),
            pavement,
            ticks: -3 * HZ,
            pending: 0.0,
        }
    }

    pub(crate) fn restart(&mut self) {
        let shells = self.shells;
        *self = Self::new(self.pavement.clone());
        self.shells = shells;
    }

    pub(crate) fn select(&mut self, shell: usize) {
        self.shells = std::array::from_fn(|i| i);
        self.shells.swap(0, shell);
    }

    pub(crate) fn reset_car(&mut self) {
        if self.time >= 0.0 && self.cars[0].finished.is_none() {
            self.recover(0);
        }
    }

    // A manual reset and several simulation steps can precede a single render.
    pub(crate) fn take_recoveries(&mut self) -> [bool; CARS] {
        std::mem::take(&mut self.recovered)
    }

    fn recover(&mut self, i: usize) {
        let Racer { vehicle, timing } = &mut self.racers[i];
        self.recovered[i] = true;
        self.marks.disconnect(i);
        timing.recover(&self.track, &mut self.cars, &Driver(i));
        self.previous[i] = self.cars[i];
        vehicle.reset(&mut self.world, &self.cars[i]);
    }

    pub(crate) fn update(&mut self, dt: f32, input: Input) {
        self.advance(dt, Some(input));
    }

    pub(crate) fn seek(&mut self, seconds: f32) {
        for _ in 0..(f64::from(seconds) * f64::from(HZ)) as u64 {
            self.demo(DT);
            if self.cars.iter().all(|car| car.finished.is_some()) {
                break;
            }
        }
    }

    pub(crate) fn demo(&mut self, dt: f32) {
        self.advance(dt, None);
    }

    // Render the chassis and wheels at the same fractional tick. Game logic
    // and the next physics step always see the unfiltered simulation.
    pub(crate) fn render_car(&self, index: usize) -> Car {
        let a = &self.previous[index];
        let mut b = self.cars[index];
        let t = self.pending as f32;
        b.pos = a.pos.lerp(b.pos, t);
        b.velocity = a.velocity.lerp(b.velocity, t);
        b.rotation = a.rotation.slerp(b.rotation, t);
        b.progress = a.progress + (b.progress - a.progress) * t;
        for i in 0..WHEELS.len() {
            b.spin[i] = a.spin[i] + (b.spin[i] - a.spin[i]) * t;
            b.steer[i] = a.steer[i] + (b.steer[i] - a.steer[i]) * t;
            b.suspension[i] = a.suspension[i] + (b.suspension[i] - a.suspension[i]) * t;
            b.squash[i] = a.squash[i] + (b.squash[i] - a.squash[i]) * t;
        }
        b
    }

    fn advance(&mut self, dt: f32, player: Option<Input>) {
        for car in &mut self.cars {
            car.impact = 0.0;
        }
        self.pending += f64::from(dt) * f64::from(HZ);
        while self.pending >= 1.0 {
            self.pending -= 1.0;
            self.ticks += 1;
            self.time = self.ticks as f32 / HZ as f32;
            if self.ticks > 0 {
                self.step(player);
            }
        }
        let mut order: [usize; CARS] = std::array::from_fn(|i| i);
        order.sort_by(|&i, &j| {
            let a = &self.cars[i];
            let b = &self.cars[j];
            a.finished
                .unwrap_or(f32::INFINITY)
                .total_cmp(&b.finished.unwrap_or(f32::INFINITY))
                .then_with(|| b.progress.total_cmp(&a.progress))
        });
        for (rank, i) in order.into_iter().enumerate() {
            self.cars[i].place = rank + 1;
        }
    }

    fn step(&mut self, player: Option<Input>) {
        self.previous = self.cars;
        for (i, racer) in self.racers.iter_mut().enumerate() {
            let car = &mut self.cars[i];
            let manual = player.filter(|_| i == 0 && car.finished.is_none());
            let input =
                manual.unwrap_or_else(|| Driver(i).control(&self.track, &self.previous, self.time));
            racer.vehicle.drive(
                &mut self.world,
                car,
                input,
                manual.is_some(),
                self.road,
                &self.pavement,
            );
        }
        self.world.step();
        let mut recover = [false; CARS];
        for (i, Racer { vehicle, timing }) in self.racers.iter_mut().enumerate() {
            let car = &mut self.cars[i];
            let prev = car.pos;
            vehicle.read(&self.world, car);
            self.marks.record(self.ticks, i, car);
            self.spray.emit(self.ticks, i, car);
            let (s, offset) = self.track.closest(car.pos);
            timing.clock(&self.track, car, prev, s, self.time);
            let pilot = i != 0 || player.is_none() || car.finished.is_some();
            let flipped = (car.rotation * Vec3::Y).y < 0.4;
            let section = self.track.sample(s);
            let along = section.forward.dot(car.velocity);
            if flipped || (pilot && along < 0.8) {
                timing.stalled += DT;
            } else {
                timing.stalled = 0.0;
            }
            recover[i] = offset > section.half_width || timing.stalled > STALL_SECONDS;
        }
        for (i, needed) in recover.into_iter().enumerate() {
            if needed {
                self.recover(i);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recoveries_are_per_car_and_survive_all_steps_before_render() {
        let mut race = Race::new(Pavement::uniform(0));
        race.demo(3.);
        race.racers[1].timing.stalled = STALL_SECONDS;
        race.demo(1. / 60.);
        assert_eq!(race.take_recoveries(), [false, true, false, false]);

        race.reset_car();
        race.racers[2].timing.stalled = STALL_SECONDS;
        race.demo(1. / 60.);
        assert_eq!(race.take_recoveries(), [true, false, true, false]);
        race.demo(1. / 60.);
        assert_eq!(race.take_recoveries(), [false; CARS]);
    }

    #[test]
    fn crowded_gate_recovery_clears_the_course_obstacles() {
        for course in crate::course::Course::ALL {
            let track = Track::new(course);
            let (mut world, _) = physics::world(&track);
            let mut vehicle = Vehicle::new(&mut world, Vec3::ZERO);
            let mut cars = [Car::default(); CARS];
            for (gate, &s) in track.gates.iter().enumerate() {
                let section = track.sample(s);
                // Force recovery into the alternate position beside the barrier.
                cars[1].pos = section.pos + section.right * Driver(0).lane();
                cars[2].pos = section.pos - section.right * 0.7;
                let mut timing = Timing {
                    next: gate + 1,
                    ..Timing::default()
                };
                timing.recover(&track, &mut cars, &Driver(0));
                vehicle.reset(&mut world, &cars[0]);
                world.detect_collisions(&(), &());
                for pair in world.contact_pairs() {
                    if world.colliders[pair.collider1].user_data != 0
                        || world.colliders[pair.collider2].user_data != 0
                    {
                        assert!(
                            !pair.has_any_active_contact(),
                            "{course} obstruction at {s} m"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn demo_clears_the_jumps_and_finishes_without_recovery() {
        use crate::course::Course;
        for course in Course::ALL {
            let mut race = Race::new(Pavement::for_course(course));
            let mut splashes = [false; CARS];
            let mut airborne = [[false; LAPS as usize]; CARS];
            for _ in 0..75 * LAPS * 60 {
                race.demo(1.0 / 60.0);
                assert_eq!(
                    race.take_recoveries(),
                    [false; CARS],
                    "{course} recovery at {}",
                    race.time
                );
                for (i, car) in race.cars.iter().enumerate() {
                    splashes[i] |= car.wet.iter().any(|&water| water > 0.9);
                    if !car.grounded {
                        let road = race.track.sample(car.progress);
                        let height = car.pos.y - road.road_y(car.pos);
                        let threshold = if course == Course::Pier07 { 0.3 } else { 0.15 };
                        if height <= threshold {
                            continue;
                        }
                        assert_eq!(car.throttle, 0., "{course} car {i} on power in flight");
                        airborne[i][car.lap as usize - 1] = true;
                    }
                }
                if race.cars.iter().all(|car| car.finished.is_some()) {
                    break;
                }
            }
            if course == Course::Pier07 {
                assert!(splashes.into_iter().all(|hit| hit));
            }
            assert!(
                airborne.into_iter().flatten().all(|jump| jump),
                "{course} missed jumps"
            );
            let mean = race.cars.iter().map(|c| c.finished.unwrap()).sum::<f32>()
                / (CARS as f32 * LAPS as f32);
            log::debug!("{course} mean lap {mean:.2} s");
            let range = if course == Course::Pier07 {
                57.0..=63.0
            } else {
                50.0..=70.0
            };
            assert!(range.contains(&mean), "{course} mean lap {mean:.2} s");
            race.cars.sort_by_key(|car| car.place);
            let mut previous = 0.0;
            for (i, car) in race.cars.iter().enumerate() {
                assert_eq!((car.lap, car.place), (LAPS, i + 1));
                let finish = car.finished.expect("every driver crossed the final gate");
                assert!(finish >= previous);
                assert!(car.best.unwrap() <= car.lap_time);
                previous = finish;
            }
        }
    }

    #[test]
    fn water_extends_the_launch_and_stop_while_axle_loads_reverse() {
        let measure = |water| {
            let mut race = bench::run_up(&Pavement::uniform(water), false);
            let (time, rolling) = (race.time, race.cars[0]);
            let [fl, fr, rl, rr] = rolling.load;
            assert!(rl + rr > fl + fr, "launch loads {:?}", rolling.load);
            let bias = bench::stop(&mut race);
            assert!(bias > 0., "front minus rear braking impulse {bias}");
            (time, rolling.pos.z - race.cars[0].pos.z)
        };
        let dry = measure(0);
        let wet = measure(255);
        assert!(wet.0 > dry.0 && wet.1 > dry.1, "dry {dry:?}, wet {wet:?}");
    }

    #[test]
    fn front_axles_aim_at_one_turn_center_while_the_handbrake_locks_the_rear() {
        let mut race = bench::run_up(&Pavement::uniform(0), false);
        let turn = Input {
            throttle: 0.22,
            steer: 0.8,
            drift: true,
        };
        race.update(0.1, turn);
        let settled = race.cars[0];
        race.update(0.1, turn);
        let car = race.cars[0];
        assert!((car.rotation * Vec3::NEG_Z).x > 0.);
        assert!(car.steer[1] < car.steer[0] && car.steer[0] < 0.);
        let intersection = |i: usize| {
            let axle = Quat::from_rotation_y(car.steer[i]) * Vec3::X;
            WHEELS[i].x + (WHEELS[2].z - WHEELS[i].z) * axle.x / axle.z
        };
        assert!((intersection(0) - intersection(1)).abs() < 0.001);
        for i in 0..2 {
            assert!(car.spin[i] < settled.spin[i]);
            assert_eq!(car.spin[i + 2], settled.spin[i + 2]);
        }
        assert!(car.slip[2..].iter().any(|&slip| slip > 0.));
        assert!(
            race.marks
                .strips
                .iter()
                .flatten()
                .any(|strip| strip.opacity > 0.5)
        );
    }

    #[test]
    fn motor_torque_pitches_the_airborne_chassis_without_adding_thrust() {
        let flight = |input| {
            let mut race = bench::takeoff(&Pavement::uniform(0));
            race.update(DT, Input::default());
            for _ in 0..HZ / 10 {
                race.update(DT, input);
                assert!(!race.cars[0].grounded);
            }
            race.cars[0]
        };
        let coast = flight(Input::default());
        let power = flight(bench::FULL);
        assert!(power.rpm.iter().sum::<f32>() > coast.rpm.iter().sum::<f32>());
        let nose = |car: Car| (car.rotation * Vec3::NEG_Z).y;
        assert!(nose(power) > nose(coast));
        assert!(power.velocity.distance(coast.velocity) < 0.001);
    }

    #[test]
    fn held_power_coasts_over_a_ramp_and_rolls_back_on_after_landing() {
        let mut race = bench::takeoff(&Pavement::uniform(0));
        let launch = race.cars[0].motor_rpm;
        let mut rpm = launch;
        for _ in 0..HZ {
            race.update(DT, bench::FULL);
            let car = race.cars[0];
            if car.grounded {
                assert!(rpm > launch * 0.5 && rpm < launch * 0.94);
                race.update(0.15, bench::FULL);
                assert_eq!(race.cars[0].throttle, 1.);
                return;
            }
            assert_eq!(car.throttle, 0.);
            assert!(car.motor_rpm < rpm);
            rpm = car.motor_rpm;
        }
        panic!("missed landing");
    }
}
