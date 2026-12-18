use glam::{Quat, Vec2, Vec3};
use rapier3d::prelude::*;

use super::{Car, DT, Input, Track, WHEEL_RADIUS, WHEELBASE, WHEELS};
use crate::assets::Pavement;

const MASS: f32 = 1.70;
const GRAVITY: f32 = 9.81;
const STATIC: f32 = MASS * GRAVITY / 4.;
const TIRE_RATE: f32 = 3350.;
const TIRE_DAMPING: f32 = 4.5;
const INSERT: f32 = 0.005;
const INSERT_RATE: f32 = 12500.;
const SQUASH: f32 = STATIC / TIRE_RATE;
const HUB_MASS: f32 = 0.040;
const PRELOAD: f32 = STATIC - HUB_MASS * GRAVITY;
const SPRING: f32 = 495.;
const DROOP: f32 = PRELOAD / SPRING;
const BUMP: f32 = 0.009;
const STOP_RATE: f32 = 4800.;
const VALVE_SPEED: f32 = 0.08;
const MOTOR: f32 = 0.252;
const FREE_SPEED: f32 = 15.8;
const DRAG: f32 = 0.061;
const RESISTANCE: f32 = 0.48;
// A 25 g wheel with its mass distributed between radii 21 and 36 mm.
const WHEEL_INERTIA: f32 = 0.000022;
// An inline rotor modeled as a 50 g solid cylinder of radius 8 mm.
const ROTOR_INERTIA: f32 = 0.0000016;
const REDUCTION: f32 = 10.;
// The rotor's reflected inertia scales with gearing squared, its angular
// momentum with gearing once. The single motor drives all four wheels.
const INERTIA: f32 = WHEEL_INERTIA + ROTOR_INERTIA * REDUCTION * REDUCTION / 4.;
// Viscous driveline losses at the wheel in N m per rad/s.
const FREE_DRAG: f32 = 0.000031;
const LIMIT: f32 = 0.013;
const MAX_SQUASH: f32 = 0.009;

fn pose(pos: Vec3, rotation: Quat) -> Pose {
    Pose::from_parts(
        Vector::from_array(pos.to_array()),
        Rotation::from_array(rotation.to_array()),
    )
}

pub(super) fn world(track: &Track) -> (PhysicsWorld, ColliderHandle) {
    let mut world = PhysicsWorld::new();
    world.integration_parameters.dt = DT;
    world.integration_parameters.length_unit = WHEELBASE;
    let road = if let Some((vertices, indices)) = track.road_mesh() {
        // A bottoming chassis must slide over a shared edge on touchdown.
        ColliderBuilder::trimesh_with_flags(
            vertices.into_iter().map(vector).collect(),
            indices,
            TriMeshFlags::FIX_INTERNAL_EDGES,
        )
        .expect("course road mesh")
    } else {
        let (min, max) = track.bounds();
        let half = (max - min + Vec3::ONE) * 0.5;
        ColliderBuilder::cuboid(half.x, half.y, half.z)
            .translation(vector((min + max - Vec3::Y) * 0.5))
    };
    let road = world.colliders.insert(road.friction(0.36));
    let mut surface = |pos: Vec3, rotation: Quat, size: Vec3, wall: bool| {
        let half = size * 0.5;
        world.colliders.insert(
            ColliderBuilder::cuboid(half.x, half.y, half.z)
                .position(pose(pos, rotation))
                .user_data(u128::from(wall))
                .friction(0.36)
                .restitution(if wall { 0.10 } else { 0. }),
        )
    };
    for wall in track.walls.iter().chain(&track.obstacles) {
        surface(wall.pos, wall.rotation(), wall.size, true);
    }
    for ramp in &track.ramps {
        surface(ramp.pos, ramp.rotation, ramp.size, false);
    }
    (world, road)
}

pub(super) fn steer_limit(speed: f32) -> f32 {
    (WHEELBASE / min_radius(speed)).atan()
}

fn min_radius(speed: f32) -> f32 {
    0.43 + 0.050 * speed * speed
}

// Shape turn rate in rad/s, then solve for curvature. Applying the radius
// limit first keeps full lock available even at a standstill.
fn player_steer(stick: f32, speed: f32, yaw_rate: Option<f32>) -> f32 {
    let radius = min_radius(speed);
    let full = radius.max(speed.abs() / 2.55).recip();
    let center = radius.max(speed.abs() / 1.75).recip();
    let curvature = stick * (center + (full - center) * stick * stick);
    // Correct understeer and overshoot through the front wheels. Fade the
    // correction near zero speed and never take the wheel at neutral stick.
    let correction = if let Some(yaw) = yaw_rate {
        let error = speed * curvature - yaw;
        let authority = 0.55 * curvature.abs();
        (0.80 * speed * error / (speed * speed + 2.5 * 2.5)).clamp(-authority, authority)
    } else {
        0.
    };
    let lock = radius.recip();
    -(WHEELBASE * (curvature + correction).clamp(-lock, lock)).atan()
}

fn friction(wet: f32) -> f32 {
    1.65 - 0.58 * wet
}

// Reserve grip for turning before applying drive or brake torque. A common
// limit across the axle avoids a steering impulse at the edge of a puddle.
fn axle_limit(car: &Car, axle: usize, cornering: f32, allow_coast: bool, grip: f32) -> f32 {
    // At the grip limit the player can hold the trigger through the bend.
    // Braking and reverse still need longitudinal authority at full lock.
    const BUDGET: f32 = 0.94;
    let max_lateral = if allow_coast { BUDGET } else { 0.88 };
    let grip = |i: usize| {
        let mu = friction(car.wet[i]) * grip;
        let lateral = (cornering / (GRAVITY * mu)).min(max_lateral);
        let longitudinal = (BUDGET * BUDGET - lateral * lateral).sqrt();
        longitudinal * mu * car.load[i] * (WHEEL_RADIUS - car.squash[i])
    };
    let left = 2 * axle;
    if car.load[left] + car.load[left + 1] == 0. {
        // A free axle can still spin up or brake to pitch the chassis.
        return f32::INFINITY;
    }
    grip(left).min(grip(left + 1))
}

struct Axle {
    drive: f32,
    brake: f32,
}

fn motor_torque(speed: f32) -> f32 {
    MOTOR * (1. - (speed / FREE_SPEED).powi(2)).max(0.)
}

pub(super) fn cruise_throttle(speed: f32) -> f32 {
    let demand = MASS * WHEEL_RADIUS * (DRAG * speed * speed + RESISTANCE) / 4.;
    demand / motor_torque(speed).max(demand)
}

fn brake(speed: f32, deceleration: f32) -> f32 {
    speed.signum() * (speed.abs() - deceleration).max(0.)
}

#[derive(Clone, Copy, Default)]
struct Wheel {
    omega: f32,
    shear: Vec2,
    travel: f32,
    travel_rate: f32,
    mount_speed: f32,
    crush: f32,
}

#[derive(Clone, Copy)]
struct Patch {
    point: Vec3,
    normal: Vec3,
    rise: f32,
    wet: f32,
    on_road: bool,
}

fn vector(v: Vec3) -> Vector {
    Vector::from_array(v.to_array())
}
fn vec3(v: Vector) -> Vec3 {
    Vec3::from_array(v.to_array())
}

fn contact(
    world: &PhysicsWorld,
    road: ColliderHandle,
    pavement: &Pavement,
    center: Vec3,
    up: Vec3,
    forward: Vec3,
) -> Option<Patch> {
    let mut patch = None;
    let mut highest = -DROOP - SQUASH;
    let drivable = |_: ColliderHandle, c: &Collider| c.user_data == 0;
    let filter = QueryFilter::only_fixed().predicate(&drivable);
    let height = WHEEL_RADIUS + 0.024;
    // Sample the circular section along its running direction. The tread
    // can bridge a ramp lip after the hub passes its last supporting point.
    for offset in [0., -0.012, 0.012] {
        let side = WHEEL_RADIUS - (WHEEL_RADIUS * WHEEL_RADIUS - offset * offset).sqrt();
        let from = center + up * 0.024 + forward * offset;
        let ray = Ray::new(vector(from), vector(-up));
        if let Some((collider, hit)) = world.cast_ray_and_get_normal(
            &ray,
            height + DROOP + SQUASH + pavement.course.profile().crest,
            false,
            filter,
        ) {
            let normal = vec3(hit.normal);
            let mut point = from - up * hit.time_of_impact;
            let (wet, relief) = if collider == road {
                pavement.sample(point)
            } else {
                (0., 0.)
            };
            point.y += relief;
            let rise = height - hit.time_of_impact - side + relief * up.y;
            if rise > highest && normal.dot(up) > 0. {
                highest = rise;
                patch = Some(Patch {
                    normal,
                    point,
                    rise,
                    wet,
                    on_road: collider == road,
                });
            }
        }
    }
    patch
}

impl Wheel {
    // The hub is free to move relative to the sprung chassis. Solve its
    // momentum balance at the end of the step, including the tire, shock
    // and bump stop. All changes of rate occur at known travel positions.
    fn suspension(
        &mut self,
        hit: Option<Patch>,
        sway: f32,
        mount_speed: f32,
        vertical: f32,
    ) -> (f32, f32, f32) {
        let previous = self.travel;
        let free = self.travel_rate + self.mount_speed - mount_speed - GRAVITY * vertical * DT;
        self.mount_speed = mount_speed;
        let ground = hit.map_or(-DROOP, |h| h.rise + SQUASH);
        let balance = |travel: f32| {
            let speed = (travel - previous) / DT;
            // The shock valve opens on fast impacts. Slow body motions
            // still see the full low-speed compression and rebound rates.
            let (slow, fast) = if speed > 0. { (16., 5.) } else { (22., 6.) };
            let low = speed.clamp(-VALVE_SPEED, VALVE_SPEED);
            let shock = PRELOAD
                + sway
                + SPRING * travel
                + slow * low
                + fast * (speed - low)
                + STOP_RATE * (travel - BUMP).max(0.);
            let crush = (ground - travel).max(0.);
            let load = (TIRE_RATE * crush + TIRE_DAMPING * (crush - self.crush) / DT).max(0.)
                + INSERT_RATE * (crush - INSERT).max(0.);
            (HUB_MASS * (speed - free) / DT + shock - load, load, crush)
        };
        let (mut lo, mut hi) = (-DROOP, LIMIT);
        let release = self.crush * TIRE_DAMPING / (TIRE_RATE * DT + TIRE_DAMPING);
        let mut thresholds = [
            previous - VALVE_SPEED * DT,
            previous,
            previous + VALVE_SPEED * DT,
            ground - release,
            ground - INSERT,
            BUMP,
        ];
        thresholds.sort_unstable_by(f32::total_cmp);
        for q in thresholds {
            if q > lo && q < hi {
                if balance(q).0 < 0. {
                    lo = q;
                } else {
                    hi = q;
                    break;
                }
            }
        }
        let a = balance(lo).0;
        let b = balance(hi).0;
        self.travel = if a >= 0. {
            lo
        } else if b <= 0. {
            hi
        } else {
            lo + (hi - lo) * (-a / (b - a))
        };
        let (_, load, crush) = balance(self.travel);
        let speed = (self.travel - previous) / DT;
        // Rapier carries the full mass. Leave the change of relative
        // momentum with the unsprung part, including at either hard stop.
        let reaction = HUB_MASS * (self.travel_rate - speed);
        self.crush = crush;
        self.travel_rate = speed;
        (load, crush, reaction)
    }

    // A tread element bends in two directions until it rolls out of the
    // contact patch. Solve longitudinal shear and wheel spin together.
    fn tire(
        &mut self,
        speed: Vec2,
        load: f32,
        mu: f32,
        motor: f32,
        braking: f32,
        radius: f32,
    ) -> (Vec2, f32) {
        let free = self.omega + motor * DT / INERTIA;
        let stop = braking * DT / INERTIA;
        if load == 0. {
            self.shear = Vec2::ZERO;
            self.omega = brake(free, stop);
            return (Vec2::ZERO, 0.);
        }
        let roll = speed.x.abs().max((self.omega * radius).abs());
        let rate = roll / 0.027;
        let k = 2880.;
        let damping = 5.2;
        let a = (k - damping * rate) / (1. + rate * DT);
        let b = (k * DT + damping) / (1. + rate * DT);
        let base = self.shear * a - speed * b;
        let omega = brake(free - DT * radius * base.x / INERTIA, stop)
            / (1. + b * DT * radius * radius / INERTIA);
        let demand = base + Vec2::X * (b * radius * omega);
        let slip = Vec2::new(self.omega * radius - speed.x, -speed.y);
        let mu = mu * (0.78 + 0.22 / (1. + slip.length_squared()));
        let capacity = mu * load;
        let force = demand.clamp_length_max(capacity);
        self.omega = brake(free - DT * radius * force.x / INERTIA, stop);
        let actual = Vec2::new(self.omega * radius - speed.x, -speed.y);
        self.shear = ((self.shear + DT * actual) / (1. + DT * rate)).clamp_length_max(capacity / k);
        let skid = (demand.length() / capacity).min(1.) * (actual.length() / 2.5).min(1.);
        (force, skid)
    }
}

pub(super) struct Vehicle {
    chassis: RigidBodyHandle,
    servo: f32,
    wheels: [Wheel; 4],
    spin_momentum: Vec3,
    ramp_trigger: Option<f32>,
    front_on_ramp: bool,
}

impl Vehicle {
    pub(super) fn new(world: &mut PhysicsWorld, pos: Vec3) -> Self {
        let (handle, _) = world.insert(
            RigidBodyBuilder::dynamic()
                .translation(Vector::from_array(pos.to_array()))
                .can_sleep(false)
                .ccd_enabled(true)
                .angular_damping(0.78),
            ColliderBuilder::round_cuboid(0.087, 0.026, 0.207, 0.013)
                .translation(Vector::Y * 0.062)
                .mass(0.50)
                .friction(0.2),
        );
        // The flat battery tray carries most of the mass below the axles.
        world.insert_collider(
            ColliderBuilder::cuboid(0.081, 0.008, 0.157)
                .translation(Vector::Y * 0.022)
                .mass(MASS - 0.55),
            Some(handle),
        );
        world.insert_collider(
            ColliderBuilder::round_cuboid(0.061, 0.010, 0.092, 0.012)
                .translation(Vector::Y * 0.118)
                .mass(0.05),
            Some(handle),
        );

        Self {
            chassis: handle,
            servo: 0.,
            wheels: [Wheel::default(); 4],
            spin_momentum: Vec3::ZERO,
            ramp_trigger: None,
            front_on_ramp: false,
        }
    }

    pub(super) fn reset(&mut self, world: &mut PhysicsWorld, car: &Car) {
        self.servo = 0.;
        self.wheels = [Wheel::default(); 4];
        self.spin_momentum = Vec3::ZERO;
        self.ramp_trigger = None;
        self.front_on_ramp = false;
        let body = &mut world.bodies[self.chassis];
        body.set_position(pose(car.pos, car.rotation), true);
        body.set_linvel(Vector::ZERO, true);
        body.set_angvel(Vector::ZERO, true);
    }

    // Only a ramp can arm the assist. A deliberate trigger movement
    // during flight hands pitch control straight back to the player.
    fn jump_throttle(&mut self, car: &Car, input: Input) -> f32 {
        let trigger = input.throttle;
        if self.front_on_ramp {
            self.ramp_trigger = (trigger > 0. && !input.drift).then_some(trigger);
        } else if let Some(held) = self.ramp_trigger {
            if (trigger - held).abs() > 0.03 || trigger <= 0. || input.drift {
                self.ramp_trigger = None;
            } else if !car.grounded || car.contact.iter().all(Option::is_none) {
                return 0.;
            } else {
                let roll_on = car.throttle + DT * 12.;
                if roll_on < trigger {
                    return roll_on;
                }
                self.ramp_trigger = None;
            }
        }
        trigger
    }

    pub(super) fn drive(
        &mut self,
        world: &mut PhysicsWorld,
        car: &mut Car,
        mut input: Input,
        manual: bool,
        road: ColliderHandle,
        pavement: &Pavement,
    ) {
        if manual {
            input.throttle = self.jump_throttle(car, input);
        } else {
            self.ramp_trigger = None;
        }
        self.front_on_ramp = false;
        let up = car.rotation * Vec3::Y;
        let speed = car.velocity.dot(car.rotation * Vec3::NEG_Z);
        let (target, attack, release) = if manual {
            let yaw_rate = (car.grounded && !input.drift)
                .then(|| -vec3(world.bodies[self.chassis].angvel()).dot(up));
            (player_steer(input.steer, speed, yaw_rate), 0.011, 0.007)
        } else {
            (-input.steer * steer_limit(speed), 0.022, 0.015)
        };
        let returning = self.servo * target <= 0. || self.servo.abs() > target.abs();
        let response = if returning { release } else { attack };
        self.servo += (target - self.servo) * (1. - (-DT / response).exp());
        let braking = input.throttle * speed < 0. && speed.abs() > 0.16;
        car.steering_input = input.steer;
        car.throttle = input.throttle;
        car.braking = braking || input.drift;
        car.skid = 0.;
        car.grounded = false;

        let cornering = speed * speed * self.servo.tan().abs() / WHEELBASE;
        let travel = self.wheels.map(|w| w.travel);
        let omega = self.wheels.map(|w| w.omega);
        let driven = if input.drift { 2 } else { 4 };
        let mean = omega[..driven].iter().sum::<f32>() / driven as f32;
        let rim_speed = mean * WHEEL_RADIUS;
        let motor = if braking {
            0.
        } else if input.throttle < 0. {
            input.throttle * 0.53 * motor_torque(rim_speed * 3.6)
        } else {
            input.throttle * motor_torque(rim_speed)
        };
        // The center coupling shifts torque away from the faster axle.
        let transfer = if input.drift {
            0.
        } else {
            let delta = (omega[0] + omega[1] - omega[2] - omega[3]) * 0.5;
            (delta * 0.005).clamp(-0.11, 0.11)
        };
        // The controller reads the last completed contact sample, before
        // this step writes the four new loads and surface conditions.
        let axles = [0, 1].map(|i| {
            car.torque_cut[i] = 0.;
            if input.drift && i == 1 {
                return Axle {
                    drive: 0.,
                    brake: 2.5,
                };
            }
            let limit = axle_limit(
                car,
                i,
                cornering,
                manual && input.throttle > 0. && !braking,
                pavement.course.profile().grip,
            );
            let bias = if input.drift { 1. } else { [0.84, 1.16][i] };
            let demand = if braking {
                input.throttle.abs() * [0.335, 0.21][i]
            } else {
                motor.abs() * bias
            };
            if demand > limit && !input.drift {
                car.torque_cut[i] = 1. - limit / demand;
            }
            let applied = demand * (1. - car.torque_cut[i]);
            let drive = if braking { 0. } else { applied.copysign(motor) };
            Axle {
                drive: drive + [-transfer, transfer][i],
                brake: if braking {
                    applied
                } else {
                    MASS * RESISTANCE * pavement.course.profile().rolling * WHEEL_RADIUS / 4.
                },
            }
        });
        let body = &world.bodies[self.chassis];
        let mut impulse = Vec3::ZERO;
        let mut angular = Vec3::ZERO;
        let mut spin = Vec3::ZERO;
        let com = vec3(body.center_of_mass());
        for (i, wheel) in self.wheels.iter_mut().enumerate() {
            let axle = WHEELS[i];
            let angle = if i < 2 {
                (WHEELBASE * self.servo.tan() / (WHEELBASE + axle.x * self.servo.tan())).atan()
            } else {
                0.
            };
            car.steer[i] = angle;
            let rot = car.rotation * Quat::from_rotation_y(angle);
            let across = rot * Vec3::X;
            let center = car.pos + car.rotation * axle;
            // The implicit hub solve needs the ground at the end of the step.
            // Evaluate the resulting contact impulse in the current body frame.
            let mount_velocity = vec3(body.velocity_at_point(vector(center)));
            let advance = mount_velocity * DT;
            let hit = contact(
                world,
                road,
                pavement,
                center + advance,
                up,
                rot * Vec3::NEG_Z,
            );
            let sway = (travel[i] - travel[i ^ 1]) * if i < 2 { 110. } else { 78. };
            let mount_speed = mount_velocity.dot(up);
            let (load, squash, reaction) = wheel.suspension(hit, sway, mount_speed, up.y);
            car.suspension[i] = wheel.travel - SQUASH;
            car.squash[i] = squash.min(MAX_SQUASH);
            car.wet[i] = 0.;
            car.contact[i] = None;
            let mut velocity = Vec2::ZERO;
            let mut point = center;
            let mut normal = up;
            let mut forward = rot * Vec3::NEG_Z;
            let mut lateral = across;
            if let Some(patch) = hit
                && load > 0.
            {
                point = patch.point - advance;
                normal = patch.normal;
                forward = normal.cross(across).normalize();
                lateral = forward.cross(normal);
                let v = vec3(body.velocity_at_point(vector(point)));
                velocity = Vec2::new(v.dot(forward), v.dot(lateral));
                car.grounded = true;
                self.front_on_ramp |= i < 2 && !patch.on_road;
                car.wet[i] = patch.wet;
                car.contact[i] = patch.on_road.then_some(patch.point);
            }

            // Equal and opposite coupling across each differential.
            let coupling = if i < driven {
                ((omega[i ^ 1] - omega[i]) * 0.0012).clamp(-0.046, 0.046)
            } else {
                0.
            };
            let torques = &axles[i / 2];
            let radius = WHEEL_RADIUS - car.squash[i];
            let (grip, skid) = wheel.tire(
                velocity,
                load,
                friction(car.wet[i]) * pavement.course.profile().grip,
                torques.drive + coupling,
                if load == 0. && !braking && i < driven {
                    FREE_DRAG * wheel.omega.abs()
                } else {
                    torques.brake
                },
                radius,
            );
            car.load[i] = load;
            car.rpm[i] = wheel.omega * (60. / std::f32::consts::TAU);
            car.slip[i] = if load > 0. {
                Vec2::new(wheel.omega * radius - velocity.x, -velocity.y).length()
            } else {
                0.
            };
            car.spin[i] -= wheel.omega * DT;
            car.skid = car.skid.max(skid);
            let j = DT * (normal * load + forward * grip.x + lateral * grip.y);
            let hub = up * reaction;
            impulse += j + hub;
            angular += (center - com).cross(hub);
            angular += (point - com).cross(j);
            spin -= across * (WHEEL_INERTIA * wheel.omega);
        }
        let shaft = self.wheels[..driven].iter().map(|w| w.omega).sum::<f32>() / driven as f32;
        car.motor_rpm = shaft * REDUCTION * (60. / std::f32::consts::TAU);
        spin += car.rotation * Vec3::Z * (ROTOR_INERTIA * REDUCTION * shaft);
        // Conserve spin in world space. Steering and chassis rotation turn
        // the axles, and the longitudinal motor reacts about the roll axis.
        angular += self.spin_momentum - spin;
        self.spin_momentum = spin;
        let body = &mut world.bodies[self.chassis];
        let vel = car.velocity;
        body.apply_impulse(
            vector(impulse - vel * (vel.length() * DRAG * MASS * DT)),
            true,
        );
        body.apply_torque_impulse(vector(angular), true);
    }

    pub(super) fn read(&self, world: &PhysicsWorld, car: &mut Car) {
        let body = &world.bodies[self.chassis];
        let velocity = vec3(body.linvel());
        car.impact = car.impact.max(velocity.distance(car.velocity));
        car.velocity = velocity;
        car.pos = vec3(body.translation());
        car.rotation = Quat::from_array(body.rotation().to_array());
    }
}

#[test]
fn accelerating_and_braking_the_inline_motor_roll_the_airborne_car_in_opposite_directions() {
    let roll = |throttle| {
        let mut race = super::bench::takeoff(&Pavement::uniform(0));
        race.update(DT, Input::default());
        let launch = race.cars[0].rotation;
        race.update(
            0.1,
            Input {
                throttle,
                ..Input::default()
            },
        );
        let car = race.cars[0];
        assert!(!car.grounded);
        (launch.inverse() * car.rotation * Vec3::X).y
    };
    assert!(roll(1.) < 0.);
    assert!(roll(-1.) > 0.);
}
