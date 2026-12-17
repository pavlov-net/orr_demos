use super::{CARS, Car, DT, HZ, Track, WHEELS};
use crate::course::Course;
use glam::{Affine3, Quat, Vec3};

const LANES: usize = CARS * WHEELS.len();
const POWDER_INTERVAL: i32 = HZ / 160;
const SHEET_INTERVAL: i32 = HZ / 240;
const LIFETIME: i32 = HZ * 45 / 100;
const BREAKUP: i32 = HZ / 24;

#[derive(Default, Clone, Copy)]
struct Flight {
    origin: Vec3,
    velocity: Vec3,
    born: i32,
}

impl Flight {
    // Closed-form flight under gravity and linear drag, evaluated at render time.
    fn sample(&self, age: f32, drag: f32) -> (Vec3, Vec3) {
        let terminal = Vec3::NEG_Y * (9.81 / drag);
        let decay = (-drag * age).exp();
        let relative = self.velocity - terminal;
        let position = self.origin + age * terminal + relative * ((1. - decay) / drag);
        (position, terminal + relative * decay)
    }
}

#[derive(Default, Clone, Copy)]
struct Bead {
    path: Flight,
    radius: f32,
    roll: f32,
    spin: f32,
}

#[derive(Default, Clone, Copy)]
struct Sheet {
    path: Flight,
    rotation: Quat,
    size: Vec3,
}

pub(crate) struct Spray {
    beads: Box<[Bead]>,
    sheets: Box<[Sheet]>,
    tick: i32,
    seed: u32,
    course: Course,
}

impl Spray {
    pub(super) fn new(course: Course) -> Self {
        let powder = course == Course::Frost;
        let rate = if powder { POWDER_INTERVAL } else { 1 };
        let beads = LANES * (LIFETIME / rate) as usize;
        let sheets = if powder {
            0
        } else {
            LANES * (BREAKUP / SHEET_INTERVAL) as usize
        };
        Self {
            beads: vec![Bead::default(); beads].into_boxed_slice(),
            sheets: vec![Sheet::default(); sheets].into_boxed_slice(),
            tick: 0,
            seed: 75409,
            course,
        }
    }

    pub(crate) fn models(&self) -> impl Iterator<Item = (&'static str, usize)> {
        let drop = if self.course == Course::Frost {
            "Powder"
        } else {
            "Drop"
        };
        [(drop, self.beads.len()), ("Spume", self.sheets.len())]
            .into_iter()
            .filter(|&(_, count)| count != 0)
    }

    fn random(&mut self) -> f32 {
        self.seed = self.seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (self.seed >> 8) as f32 / 16777216.
    }

    pub(super) fn emit(&mut self, tick: i32, driver: usize, car: &Car) {
        self.tick = tick;
        let powder = self.course == Course::Frost;
        let up = car.rotation * Vec3::Y;
        let velocity = car.velocity - up * car.velocity.dot(up);
        let speed = velocity.length();
        for (wheel, &point) in car.contact.iter().enumerate() {
            let Some(point) = point else {
                continue;
            };
            let lane = driver * WHEELS.len() + wheel;
            let rate = if powder { POWDER_INTERVAL } else { 1 };
            if tick % rate != lane as i32 % rate {
                continue;
            }
            // The coat mask measures coverage. A fully coated greenhouse tile
            // carries a thinner water film than a pool in the asphalt.
            let depth = match self.course {
                Course::Frost => 1.,
                Course::Glasshouse => 0.42 * car.wet[wheel],
                Course::Groundwork => 0.78 * car.wet[wheel],
                _ => car.wet[wheel],
            };
            let energy = ((speed + 0.6 * car.slip[wheel]) / 8.).min(1.);
            let strength = depth.sqrt() * energy;
            if strength == 0. {
                continue;
            }
            let tire = car.rotation * Quat::from_rotation_y(car.steer[wheel]);
            let outward = tire * Vec3::X * WHEELS[wheel].x.signum();
            let forward = tire * Vec3::NEG_Z;
            let trailing = -forward * velocity.dot(forward).signum();
            let front = wheel < 2;
            if !powder
                && tick % SHEET_INTERVAL == lane as i32 % SHEET_INTERVAL
                && self.random() < strength
            {
                // A low lip peels off the outside shoulder. Successive pieces
                // travel independently, even when the tire has left the pool.
                let direction = Quat::from_axis_angle(up, (self.random() - 0.5) * 1.2) * outward;
                let heading =
                    Quat::from_mat3(&glam::Mat3::from_cols(direction, up, direction.cross(up)));
                let path = Flight {
                    origin: point + outward * 0.014 + trailing * 0.006,
                    velocity: velocity * (0.16 + 0.24 * self.random())
                        + strength
                            * (direction * (0.80 + 1.65 * self.random())
                                + up * (0.20 + 0.62 * self.random())),
                    born: tick,
                };
                let size = Vec3::new(
                    0.8 + 0.7 * self.random(),
                    0.6 + self.random(),
                    0.8 + 0.55 * self.random(),
                ) * strength;
                let slot = ((tick % BREAKUP) / SHEET_INTERVAL) as usize * LANES + lane;
                self.sheets[slot] = Sheet {
                    path,
                    rotation: heading,
                    size,
                };
            }

            let flow = strength * if front { 0.64 } else { 1. };
            if self.random() >= flow {
                continue;
            }
            let bead = if powder {
                let sideways = (if front { 0.8 } else { 0.25 }) + 1.25 * self.random();
                let loft = if front { 1.25 } else { 1.85 };
                let lift = 0.24 + loft * self.random();
                let carry = 0.26 + 0.53 * self.random();
                Bead {
                    path: Flight {
                        origin: point + outward * 0.018 + trailing * 0.025 + up * 0.007,
                        velocity: velocity * carry + (outward * sideways + up * lift) * energy,
                        born: tick,
                    },
                    radius: (0.8 + 1.45 * self.random().powi(2)) * 1.28,
                    roll: std::f32::consts::TAU * self.random(),
                    spin: (self.random() - 0.5) * 32.,
                }
            } else {
                // Fine spray sheds sideways. Larger beads ride the tread
                // farther around the wheel and leave on a steeper arc.
                let size = self.random().powi(2);
                let loft = self.random().powi(2) * (if front { 1.25 } else { 1.7 });
                let lift = 0.28 + loft + 0.35 * size;
                let sideways = (if front { 0.95 } else { 0.34 }) + (2.2 - size) * self.random();
                let carry = 0.06 + 0.44 * self.random() + 0.22 * size;
                let release = 0.012 + 0.02 * self.random();
                Bead {
                    path: Flight {
                        origin: point
                            + outward * (0.013 + 0.012 * self.random())
                            + trailing * release
                            + up * (0.003 + 0.006 * size),
                        velocity: velocity * carry + (outward * sideways + up * lift) * strength,
                        born: tick,
                    },
                    radius: (0.31 + 0.83 * size) * (0.52 + 0.48 * strength),
                    ..Bead::default()
                }
            };
            let slot = ((tick % LIFETIME) / rate) as usize * LANES + lane;
            self.beads[slot] = bead;
        }
    }

    pub(crate) fn poses(&self, track: &Track) -> impl Iterator<Item = Option<(i32, Affine3)>> {
        let powder = self.course == Course::Frost;
        let drops = self.beads.iter().map(move |bead| {
            let elapsed = self.tick - bead.path.born;
            if bead.path.born == 0 || elapsed >= LIFETIME {
                return None;
            }
            let age = elapsed as f32 * DT;
            let drag = if powder { 4.8 } else { 1.8 / bead.radius };
            let (pos, vel) = bead.path.sample(age, drag);
            let floor = if track.has_hills() {
                track.sample(track.closest(pos).0).road_y(pos)
            } else {
                0.
            };
            if pos.y <= floor {
                return None;
            }
            let tilt = Quat::from_rotation_arc(Vec3::Z, vel.normalize())
                * Quat::from_rotation_z(bead.roll + bead.spin * age);
            let stretch = if powder { 0.04 } else { 0.10 };
            let size = Vec3::new(1., 1., 1. + stretch * vel.length()) * bead.radius;
            Some((
                bead.path.born,
                Affine3::from_scale_rotation_translation(size, tilt, pos),
            ))
        });
        let sheets = self.sheets.iter().map(move |sheet| {
            let elapsed = self.tick - sheet.path.born;
            if sheet.path.born == 0 || elapsed >= BREAKUP {
                return None;
            }
            let t = elapsed as f32 / BREAKUP as f32;
            let (pos, _) = sheet.path.sample(elapsed as f32 * DT, 8.);
            let size = sheet.size * Vec3::new(1. + t, 0.65 + 1.8 * t, 1.) * (1. - t * t);
            let rotation = sheet.rotation * Quat::from_rotation_z(-0.45 * t);
            Some((
                sheet.path.born,
                Affine3::from_scale_rotation_translation(size, rotation, pos),
            ))
        });
        drops.chain(sheets)
    }
}

#[test]
fn water_sheets_break_up_before_the_drops_land() {
    let crest = |course| {
        let track = Track::new(course);
        let mut spray = Spray::new(course);
        let mut car = Car {
            velocity: Vec3::NEG_Z * 8.,
            contact: [None, None, None, Some(Vec3::ZERO)],
            wet: [1.; 4],
            ..Car::default()
        };
        for tick in 1..=HZ / 3 {
            spray.emit(tick, 0, &car);
        }
        let mut poses = spray.poses(&track);
        let height = poses
            .by_ref()
            .take(spray.beads.len())
            .flatten()
            .map(|(_, p)| p.translation.y)
            .fold(0., f32::max);
        assert!(poses.flatten().any(|(_, p)| p.translation.x > 0.02));
        car.contact = [None; 4];
        spray.emit(HZ / 3 + BREAKUP, 0, &car);
        let mut remaining = spray.poses(&track);
        assert!(remaining.by_ref().take(spray.beads.len()).flatten().count() > 0);
        assert!(remaining.flatten().next().is_none());
        height
    };
    assert!(crest(Course::Glasshouse) < crest(Course::Pier07));
}

#[test]
fn front_wheels_throw_a_fan_only_on_wet_or_snowy_contact() {
    for (course, wet) in [(Course::Pier07, 1.), (Course::Frost, 0.)] {
        let track = Track::new(course);
        let mut spray = Spray::new(course);
        let mut car = Car {
            velocity: Vec3::NEG_Z * 9.,
            contact: [Some(Vec3::ZERO), None, None, None],
            ..Car::default()
        };
        for tick in 1..=HZ {
            if tick == HZ / 2 {
                car.contact = [None; 4];
            }
            if tick == HZ / 4 {
                if course == Course::Pier07 {
                    assert!(spray.poses(&track).flatten().next().is_none());
                }
                car.wet[0] = wet;
            }
            spray.emit(tick, 0, &car);
            if tick == HZ / 2 {
                assert!(spray.poses(&track).flatten().any(|(_, pose)| {
                    pose.translation.x < -0.08 && pose.translation.y > super::WHEEL_RADIUS
                }));
            }
        }
        assert!(spray.poses(&track).flatten().next().is_none());
    }
}
