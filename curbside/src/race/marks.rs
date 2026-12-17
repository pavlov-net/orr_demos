use super::{CARS, Car, DT, HZ, WHEEL_RADIUS};
use crate::course::Course;
use glam::Vec3;

// Every ray hit in a spatial bin visits its decals. Keep a bounded ring
// plus a live end for each wheel so the newest print reaches the tire.
const HISTORY: usize = 96;
pub(crate) const COUNT: usize = HISTORY + 4 * CARS;
pub(crate) const WIDTH: f32 = 28. / 1024.;
pub(crate) const LENGTH: f32 = 112. / 1024.;
pub(crate) const TREAD_WIDTH: f32 = 32. / 1024.;
pub(crate) const TREAD_LENGTH: f32 = 448. / 1024.;
pub(crate) const OVERLAP: f32 = 2. / 1024.;
const WET_LIFETIME: f32 = 0.55;
const CIRCUMFERENCE: f32 = std::f32::consts::TAU * WHEEL_RADIUS;

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Kind {
    Rubber,
    Snow,
    Wet,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Strip {
    pub a: Vec3,
    pub b: Vec3,
    pub opacity: f32,
    pub kind: Kind,
    tick: i32,
}

#[derive(Clone, Copy, Default)]
struct Wheel {
    start: Option<Vec3>,
    film: f32,
}

pub(crate) struct Marks {
    pub strips: [Option<Strip>; COUNT],
    wheels: [[Wheel; 4]; CARS],
    next: usize,
    tick: i32,
    snow: bool,
}

impl Marks {
    pub(crate) fn new(course: Course) -> Self {
        Self {
            strips: [None; COUNT],
            wheels: [[Wheel::default(); 4]; CARS],
            next: 0,
            tick: 0,
            snow: course == Course::Frost,
        }
    }

    fn finish(&mut self, slot: usize) {
        if let Some(strip) = self.strips[slot].take() {
            self.strips[self.next] = Some(strip);
            self.next = (self.next + 1) % HISTORY;
        }
    }

    pub(crate) fn disconnect(&mut self, car: usize) {
        self.wheels[car] = [Wheel::default(); 4];
        for i in 0..4 {
            self.finish(HISTORY + car * 4 + i);
        }
    }

    pub(crate) fn visible(&self) -> impl Iterator<Item = Option<Strip>> + '_ {
        self.strips.iter().enumerate().map(|(i, entry)| {
            let mut strip = (*entry)?;
            if strip.kind == Kind::Wet {
                let age = (self.tick - strip.tick) as f32 / HZ as f32;
                if age >= WET_LIFETIME {
                    return None;
                }
                strip.opacity *= 1. - age / WET_LIFETIME;
            }
            if i < HISTORY {
                let remaining = (i + HISTORY - self.next) % HISTORY;
                strip.opacity *= ((remaining + 1) as f32 / 24.).min(1.);
            }
            Some(strip)
        })
    }

    pub(crate) fn record(&mut self, tick: i32, driver: usize, car: &Car) {
        self.tick = tick;
        for i in 0..4 {
            let slot = HISTORY + driver * 4 + i;
            let wheel = &mut self.wheels[driver][i];
            let Some(point) = car.contact[i] else {
                *wheel = Wheel::default();
                self.finish(slot);
                continue;
            };
            let pressure = (car.load[i] / 4.).min(1.);
            let skid = ((car.slip[i] - 0.85) * 0.45).clamp(0., 1.);
            let (kind, opacity) = if self.snow {
                if i < 2 {
                    continue;
                }
                (Kind::Snow, 0.58 + 0.26 * pressure + 0.14 * skid)
            } else {
                // A water film sheds over two tire revolutions. Only the rear
                // tread leaves a visible transfer, and only on drier ground.
                let water = car.wet[i];
                let turns = (car.rpm[i].abs() / 60.).max(car.velocity.length() / CIRCUMFERENCE);
                wheel.film = water.max(wheel.film * (-(turns + 1.) * DT).exp());
                let transfer = (wheel.film - water) * (1. - water);
                if wheel.film < 0.125 {
                    (Kind::Rubber, skid * pressure * (1. - water) * 0.85)
                } else if i >= 2 && transfer > 0.125 {
                    (Kind::Wet, transfer.sqrt() * pressure * 0.42)
                } else {
                    (Kind::Wet, 0.)
                }
            };
            let end = point;
            if opacity == 0. || self.strips[slot].is_some_and(|last| last.kind != kind) {
                wheel.start = (opacity > 0.).then_some(end);
                self.finish(slot);
                continue;
            }
            let a = *wheel.start.get_or_insert(end);
            let axis = end - a;
            let length = axis.length();
            if length < OVERLAP {
                continue;
            }
            let step = match kind {
                Kind::Rubber => LENGTH,
                Kind::Snow | Kind::Wet => TREAD_LENGTH,
            } - OVERLAP;
            let b = if length >= step {
                let b = a + axis * (step / length);
                wheel.start = Some(b);
                b
            } else {
                end
            };
            self.strips[slot] = Some(Strip {
                a,
                b,
                opacity,
                kind,
                tick,
            });
            if length >= step {
                self.finish(slot);
            }
        }
    }
}

#[test]
fn a_jump_breaks_a_tread_and_only_water_drains_away() {
    for course in [Course::Frost, Course::Pier07] {
        let mut marks = Marks::new(course);
        let mut car = Car::default();
        car.load[2] = 4.;
        for (tick, start, end) in [(1, 0., 0.02), (33, 0.64, 0.66)] {
            if course == Course::Pier07 {
                car.contact[2] = Some(Vec3::NEG_Z * (start - 0.02));
                car.wet[2] = 1.;
                marks.record(tick - 1, 0, &car);
                car.wet[2] = 0.;
            }
            car.contact[2] = Some(Vec3::NEG_Z * start);
            marks.record(tick, 0, &car);
            car.contact[2] = Some(Vec3::NEG_Z * end);
            marks.record(tick + 1, 0, &car);
            car.contact[2] = None;
            marks.record(tick + 2, 0, &car);
        }
        let strips = marks.visible().flatten().collect::<Vec<_>>();
        assert_eq!(strips.len(), 2);
        assert_eq!(strips[0].b.z, -0.02);
        assert_eq!(strips[1].a.z, -0.64);
        marks.disconnect(0);
        marks.record(2 * HZ, 0, &Car::default());
        assert_eq!(
            marks.visible().flatten().count(),
            if course == Course::Frost { 2 } else { 0 }
        );
    }
}

#[test]
fn wet_tires_only_print_on_exit_then_dry_with_distance() {
    let mut marks = Marks::new(Course::Glasshouse);
    let mut car = Car {
        velocity: Vec3::NEG_Z * 8.,
        load: [4.; 4],
        slip: [4.; 4],
        wet: [1.; 4],
        ..Car::default()
    };
    for tick in 0..60 {
        car.contact = [Some(car.velocity * (tick as f32 * DT)); 4];
        marks.record(tick, 0, &car);
    }
    assert!(marks.visible().flatten().next().is_none());
    car.wet = [0.; 4];
    car.slip = [0.; 4];
    for tick in 60..120 {
        car.contact = [Some(car.velocity * (tick as f32 * DT)); 4];
        marks.record(tick, 0, &car);
    }
    let strips = marks.visible().flatten().collect::<Vec<_>>();
    assert_eq!(strips.len(), 2);
    for strip in strips {
        assert!(strip.kind == Kind::Wet);
        assert!(strip.a.z <= -1.);
        assert!(strip.b.z > -1.5);
    }
    marks.record(HZ, 0, &Car::default());
    assert!(marks.visible().flatten().next().is_none());
}
