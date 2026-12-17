#![expect(
    clippy::print_stdout,
    reason = "diagnostics requested with --ignored --nocapture"
)]

use super::physics::{cruise_throttle, steer_limit};
use super::*;

pub(super) const FULL: Input = Input {
    throttle: 1.0,
    steer: 0.0,
    drift: false,
};

pub(super) fn run_up(pavement: &Pavement, jump: bool) -> Race {
    run_up_to(pavement, jump, 5.)
}

fn run_up_to(pavement: &Pavement, jump: bool, speed: f32) -> Race {
    let mut r = Race::new(pavement.clone());
    r.track.walls.clear();
    if !jump {
        r.track.ramps.clear();
    }
    (r.world, r.road) = physics::world(&r.track);
    r.drivers.clear();
    let pos = Vec3::Z * GRID[0].1;
    r.cars[0].pos = pos;
    r.drivers.spawn((
        Driver(0),
        Vehicle::new(&mut r.world, pos),
        Timing::default(),
    ));
    r.world.detect_collisions(&(), &());
    r.update(3., Input::default());
    for _ in 0..2 * HZ {
        r.update(DT, FULL);
        if -r.cars[0].velocity.z >= speed {
            return r;
        }
    }
    panic!("launch failed to reach {speed} m/s: {:?}", r.cars[0]);
}

pub(super) fn stop(r: &mut Race) -> f32 {
    let mut front_impulse = 0.;
    for _ in 0..HZ * 2 {
        r.update(
            DT,
            Input {
                throttle: -1.,
                ..Input::default()
            },
        );
        let c = r.cars[0];
        let [fl, fr, rl, rr] = c.load;
        front_impulse += (fl + fr - rl - rr) * DT;
        if -c.velocity.z < 0.15 {
            return front_impulse;
        }
    }
    panic!(
        "still rolling after two seconds of braking: {:?}",
        r.cars[0]
    );
}

fn longitudinal(pavement: &Pavement) {
    let mut r = run_up(pavement, false);
    let start = r.cars[0];
    let t = r.time;
    let bias = stop(&mut r);
    let mut coast = run_up(pavement, false);
    coast.update(1., Input::default());
    println!(
        "0–5 m/s {t:.3} s   brake {:.3} s / {:.3} m   front load bias {:.2} N   coast 1 s to {:.2} m/s",
        r.time - t,
        start.pos.z - r.cars[0].pos.z,
        bias / (r.time - t),
        -coast.cars[0].velocity.z
    );
}

fn turn(pavement: &Pavement, name: &str, duration: f32, drift: bool, steer: impl Fn(f32) -> f32) {
    let mut r = run_up(pavement, false);
    let start = r.cars[0];
    let (mut max_slip, mut peak_yaw, mut peak_x, mut peak_rate) = (0_f32, 0_f32, 0_f32, 0_f32);
    let mut yaw = 0_f32;
    for tick in 0..(duration * HZ as f32) as i32 {
        let input = Input {
            throttle: 0.22,
            steer: steer(tick as f32 * DT),
            drift,
        };
        r.update(DT, input);
        if r.recovered {
            println!(
                "{name}   left the test lane after {:.3} s",
                tick as f32 * DT
            );
            return;
        }
        let c = r.cars[0];
        let nose = c.rotation * Vec3::NEG_Z;
        let heading = nose.x.atan2(-nose.z);
        let change = heading - yaw;
        peak_rate = peak_rate.max(change.sin().atan2(change.cos()).abs() / DT);
        yaw = heading;
        peak_yaw = peak_yaw.max(yaw.abs());
        peak_x = peak_x.max(c.pos.x.abs());
        max_slip = max_slip.max(c.velocity.dot(c.rotation * Vec3::X).abs());
    }
    let c = r.cars[0];
    let rear = (start.spin[2] - c.spin[2] + start.spin[3] - c.spin[3]) * 0.5 * WHEEL_RADIUS;
    println!(
        "{name} {duration:.2} s   peak {:.1}°   {:.1}°/s   slip {max_slip:.2} m/s   x peak {peak_x:.3} m   end yaw {:.1}°   speed {:.2} m/s   rear roll {rear:.3} m",
        peak_yaw.to_degrees(),
        peak_rate.to_degrees(),
        yaw.to_degrees(),
        c.velocity.length()
    );
}

pub(super) fn takeoff(pavement: &Pavement) -> Race {
    let mut r = run_up(pavement, true);
    let ramp = &r.track.ramps[0];
    let lip = ramp.pos + ramp.rotation * (ramp.size * Vec3::new(0., 0.5, -0.5));
    for _ in 0..HZ * 4 {
        r.update(DT, FULL);
        let c = r.cars[0];
        if !c.grounded && (c.pos + c.rotation * WHEELS[2]).z < lip.z {
            return r;
        }
    }
    panic!("no takeoff: {:?}", r.cars[0]);
}

fn jump(pavement: &Pavement) {
    let mut r = takeoff(pavement);
    let (time, launch) = (r.time, r.cars[0]);
    let mut peak = launch.pos.y;
    for _ in 0..HZ {
        r.update(DT, FULL);
        let c = r.cars[0];
        peak = peak.max(c.pos.y);
        if c.grounded {
            let pitch = (c.rotation * Vec3::NEG_Z).y.asin().to_degrees();
            r.update(0.125, FULL);
            println!(
                "launch {:.2} m/s   flight {:.3} s   {:.3} m   apex {peak:.3} m   touchdown pitch {pitch:.2}°   speed {:.2} m/s   impact Δv {:.2} m/s",
                -launch.velocity.z,
                r.time - time - 0.125,
                launch.pos.z - c.pos.z,
                -c.velocity.z,
                c.impact.max(r.cars[0].impact)
            );
            return;
        }
    }
    println!("no jump completed");
}

#[test]
#[ignore = "manual comparison of handling on different surfaces"]
fn handling() {
    for (name, pavement) in [
        ("dry", Pavement::uniform(0)),
        ("soaked", Pavement::uniform(255)),
        ("course", Pavement::source()),
    ] {
        println!("\n{name}");
        longitudinal(&pavement);
        turn(&pavement, "step", 0.35, false, |_| 0.8);
        turn(&pavement, "handbrake", 0.35, true, |_| 0.8);
        turn(&pavement, "slalom", 1.5, false, |t| {
            0.54 * (std::f32::consts::TAU * 2.0 * t).cos()
        });
        jump(&pavement);
    }
}

#[test]
#[ignore = "summarize each driver's race"]
fn circuit() {
    for course in crate::course::Course::ALL {
        let mut race = Race::new(Pavement::for_course(course));
        let mut worst = [0_f32; CARS];
        let mut resets = 0;
        let mut wall = [0_f32; CARS];
        let mut jump = [0_f32; CARS];
        let mut peak = [0_f32; CARS];
        let mut laps = [[0.; LAPS as usize]; CARS];
        let mut starts = [0.; CARS];
        for _ in 0..HZ * 75 * LAPS as i32 {
            race.demo(DT);
            if race.recovered {
                resets += 1;
            }
            for (i, c) in race.cars.iter().enumerate() {
                let start = c.finished.unwrap_or(race.time) - c.lap_time;
                if c.lap > 1 && start > starts[i] + DT {
                    laps[i][c.lap as usize - 2] = start - starts[i];
                    starts[i] = start;
                } else if c.lap == 1 {
                    starts[i] = start;
                }
                if c.finished.is_some() {
                    laps[i][LAPS as usize - 1] = c.lap_time;
                    continue;
                }
                let (s, dev) = race.track.closest(c.pos);
                let road = race.track.sample(s);
                worst[i] = worst[i].max(dev);
                if dev > road.half_width - 0.12 {
                    wall[i] += DT;
                }
                jump[i] = jump[i].max(c.pos.y - road.road_y(c.pos));
                peak[i] = peak[i].max(c.velocity.length());
            }
            if race.cars.iter().all(|car| car.finished.is_some()) {
                break;
            }
        }
        let strips = race.marks.strips.iter().flatten().count();
        println!(
            "{course}   {:.1} m   recoveries {resets}   active strips {strips}   mean lap {:.2} s",
            race.track.length,
            race.cars.iter().map(|c| c.finished.unwrap()).sum::<f32>()
                / (CARS * LAPS as usize) as f32
        );
        for (i, c) in race.cars.iter().enumerate() {
            println!(
                "car {i}   max offset {:.2} m   near wall {:.2} s   apex {:.2} m   speed {:.2} m/s   laps {:.2?}   finish {:.2?}",
                worst[i], wall[i], jump[i], peak[i], laps[i], c.finished
            );
        }
    }
}

#[test]
fn first_lap_landings_compress_rebound_and_settle() {
    let mut race = Race::new(Pavement::source());
    let mut airborne = false;
    let mut landings = 0;
    while race.cars[0].lap == 1 && race.time < 75. {
        race.demo(DT);
        let car = race.cars[0];
        if !car.grounded {
            airborne |= car.pos.y > 0.22;
            continue;
        }
        if !airborne {
            continue;
        }
        airborne = false;
        landings += 1;
        let touchdown = race.time;
        let mut compression = 0_f32;
        let mut rebound = 0_f32;
        while race.time - touchdown < 0.36 {
            let age = race.time - touchdown;
            let car = race.cars[0];
            let height = (car.pos.y - race.pavement.sample(car.pos).1) * 1000.;
            if age < 0.055 {
                let hub = car.suspension.into_iter().fold(0., f32::max);
                compression = compression.max(hub * 1000.);
            } else {
                rebound = rebound.max(height);
            }
            if age >= 0.23 {
                assert!(
                    height.abs() < 3.,
                    "landing {landings} unsettled at {height} mm"
                );
            }
            race.demo(DT);
        }
        assert!(
            compression > 6.,
            "landing {landings} compressed {compression} mm"
        );
        assert!(
            (2.0..=16.0).contains(&rebound),
            "landing {landings} rebounded {rebound} mm"
        );
    }
    assert_eq!(landings, race.track.ramps.len());
}

#[test]
fn half_stick_turns_under_power_in_both_directions() {
    let pavement = Pavement::uniform(0);
    for direction in [-1., 1.] {
        let mut race = run_up(&pavement, false);
        let steer = crate::platform::steer((direction * 16384.) as i16);
        race.update(0.4, Input { steer, ..FULL });
        let car = race.cars[0];
        let yaw = heading(&car);
        assert!(
            direction * yaw > 15. && direction * car.pos.x > 0.25,
            "yaw {yaw} deg, lateral motion {} m",
            car.pos.x
        );
    }
}

fn heading(car: &Car) -> f32 {
    let dir = car.rotation * Vec3::NEG_Z;
    dir.x.atan2(-dir.z).to_degrees()
}

#[test]
fn half_stick_holds_a_consistent_turn_and_reverses_promptly() {
    let steer = crate::platform::steer(16384);
    for wet in [0, 255] {
        let road = Pavement::uniform(wet);
        for speed in [2.5, 5., 7.5] {
            let mut race = run_up_to(&road, false, speed);
            let mut input = Input {
                throttle: cruise_throttle(speed),
                ..Input::default()
            };
            race.update(0.15, input);
            let start = heading(&race.cars[0]);
            input.steer = steer;
            race.update(0.3, input);
            let turn = heading(&race.cars[0]) - start;
            assert!(
                (11.0..16.5).contains(&turn),
                "{speed} m/s wet={wet} turned {turn}°"
            );
            input.steer = -steer;
            race.update(0.03, input);
            let peak = heading(&race.cars[0]);
            race.update(0.02, input);
            let reversed = peak - heading(&race.cars[0]);
            assert!(
                reversed > 0.15,
                "{speed} m/s wet={wet} reversed {reversed}°"
            );
        }
    }
}

#[test]
fn grid_fans_out_before_full_throttle_reaches_the_front_row() {
    for course in crate::course::Course::ALL {
        let mut race = Race::new(Pavement::for_course(course));
        race.update(4., FULL);
        let player = race.cars[0];
        assert!(
            player.impact < 0.1,
            "{course} launch impact {}",
            player.impact
        );
        assert!(
            heading(&player).abs() < 1.,
            "{course} launch yaw {}",
            heading(&player)
        );
    }
}

#[test]
fn full_power_turn_in_after_the_first_jump_clears_the_outside_wall() {
    let mut race = Race::new(Pavement::source());
    let mut turning = false;
    for _ in 0..8 * 60 {
        let car = race.cars[0];
        let road = race.track.sample(car.progress);
        turning |= road.forward.x > 0.;
        if turning {
            let offset = (car.pos - road.pos).dot(road.right);
            assert!(offset > -1.25, "wide by {} m at {} s", -offset, race.time);
            if heading(&car) >= 85. {
                return;
            }
        }
        race.update(
            1. / 60.,
            Input {
                steer: f32::from(turning),
                ..FULL
            },
        );
        assert!(!race.recovered);
    }
    panic!("didn't complete the first right turn");
}

#[test]
fn steering_responds_promptly_and_unwinds_after_a_puddle() {
    let dry = Pavement::uniform(0);
    let mut race = run_up(&dry, false);
    let turn = Input { steer: 1., ..FULL };
    race.update(0.06, turn);
    let car = &race.cars[0];
    let speed = car.velocity.dot(car.rotation * Vec3::NEG_Z);
    let angle = -0.5 * (car.steer[0] + car.steer[1]);
    assert!(
        angle >= 0.9 * steer_limit(speed),
        "front angle {}",
        angle.to_degrees()
    );
    race.update(0.04, turn);
    race.pavement = Pavement::uniform(255);
    race.update(0.15, turn);
    race.pavement = dry;
    race.update(0.05, turn);
    let release = heading(&race.cars[0]);
    race.update(0.3, Input::default());
    let coast = heading(&race.cars[0]) - release;
    assert!(
        release > 20. && coast.abs() < 7.,
        "turned {release}°, coasted {coast}°"
    );
}

#[test]
fn full_power_with_one_side_in_water_holds_a_straight_line() {
    let mut race = run_up(&Pavement::split(), false);
    race.update(0.3, FULL);
    let car = &race.cars[0];
    assert!((car.wet[0] - car.wet[1]).abs() > 0.9);
    assert!(!race.recovered && -car.velocity.z > 5.);
    assert!(
        heading(car).abs() < 2. && car.pos.x.abs() < 0.04,
        "yaw {}°, x {} m",
        heading(car),
        car.pos.x
    );
}
