//! Road geometry, barriers and racing line.

use std::f32::consts::FRAC_PI_2;

use glam::{Quat, Vec3};

use crate::Course;
#[cfg(feature = "bake")]
use std::fmt::Write;

/// Starting positions in world (X, Z) meters.
pub const GRID: [(f32, f32); crate::CARS.len()] =
    [(0.39, 1.70), (-0.39, 1.40), (0.39, 0.75), (-0.39, 0.45)];
/// Nominal lane extent on each side of the center line, in meters.
pub const HALF_WIDTH: f32 = 1.5;

fn route_lines(route: &str) -> impl Iterator<Item = &str> {
    route
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
}

// Exported transforms depend on platform math. Bump the version when the same
// route inputs would produce different geometry.
fn route_signature(route: &str) -> String {
    let mut hash = blake3::Hasher::new();
    hash.update(b"curbside-route-v1\0");
    hash.update(&HALF_WIDTH.to_le_bytes());
    for line in route_lines(route) {
        for field in line.split_whitespace() {
            hash.update(field.as_bytes());
            hash.update(b"\0");
        }
        hash.update(b"\n");
    }
    hash.finalize().to_hex().to_string()
}

#[test]
fn route_signature_ignores_text_formatting_but_preserves_field_boundaries() {
    let signature = route_signature("0 -18 4 7.5 0.21\n");
    assert_eq!(
        signature,
        route_signature("# start\r\n\r\n0\t-18  4 7.5 0.21\r\n")
    );
    assert_ne!(signature, route_signature("0 -18 4 7.5 0.25\n"));
    assert_ne!(signature, route_signature("0 -1 84 7.5 0.21\n"));
}

/// A cross section of the road.
pub struct Section {
    /// Center of the road.
    pub pos: Vec3,
    /// Horizontal tangent in the direction of travel.
    pub forward: Vec3,
    /// Right vector including the bank slope per horizontal meter.
    pub right: Vec3,
    /// Heading in radians.
    pub yaw: f32,
    /// Horizontal distance from the center line to either edge.
    pub half_width: f32,
    grade: f32,
}

impl Section {
    fn new(pos: Vec3, forward: Vec3) -> Self {
        Self {
            pos,
            forward,
            right: forward.cross(Vec3::Y),
            yaw: (-forward.x).atan2(-forward.z),
            half_width: HALF_WIDTH,
            grade: 0.,
        }
    }

    /// Orientation including grade and banking.
    pub fn rotation(&self) -> Quat {
        frame(self.forward + Vec3::Y * self.grade, self.right)
    }

    /// Signed horizontal offset to the right of the center line.
    pub fn lateral(&self, point: Vec3) -> f32 {
        (point - self.pos).dot(self.right.with_y(0.))
    }

    /// Surface elevation including banking at the given point.
    pub fn road_y(&self, point: Vec3) -> f32 {
        self.pos.y + self.right.y * self.lateral(point)
    }
}

fn frame(tangent: Vec3, right: Vec3) -> Quat {
    let back = -tangent.normalize();
    let normal = back.cross(right).normalize();
    Quat::from_mat3(&glam::Mat3::from_cols(normal.cross(back), normal, back))
}

/// An oriented box for a barrier or obstacle.
pub struct Wall {
    /// Center of the box.
    pub pos: Vec3,
    /// Heading in radians.
    pub yaw: f32,
    /// Width, height and depth.
    pub size: Vec3,
    pitch: f32,
    roll: f32,
}

impl Wall {
    /// Full orientation of the box.
    pub fn rotation(&self) -> Quat {
        Quat::from_euler(glam::EulerRot::YXZ, self.yaw, self.pitch, self.roll)
    }
}

struct Transition {
    peak: f32,
    stations: [f32; 4],
}

impl Transition {
    // Return the cubic profile and its derivative for vehicle placement.
    fn sample(&self, s: f32) -> (f32, f32) {
        let [a, b, c, d] = self.stations;
        let ease = |start: f32, end: f32| {
            let t = ((s - start) / (end - start)).clamp(0., 1.);
            (t * t * (3. - 2. * t), 6. * t * (1. - t) / (end - start))
        };
        let (up, du) = ease(a, b);
        let (down, dd) = ease(c, d);
        (self.peak * (up - down), self.peak * (du - dd))
    }
}

type RoadMesh = (Vec<Vec3>, Vec<[u32; 3]>);

/// A jump on a straight.
pub struct Ramp {
    /// Distance along the center line at the base of the ramp.
    pub station: f32,
    /// Center of the ramp slab.
    pub pos: Vec3,
    /// Orientation including the ramp slope.
    pub rotation: Quat,
    /// Width, thickness and sloped length.
    pub size: Vec3,
}

impl Ramp {
    fn new(section: Section, rise: f32, station: f32) -> Self {
        let run = 1.20;
        let depth = 0.05;
        let rotation = Quat::from_rotation_y(section.yaw) * Quat::from_rotation_x(rise.atan2(run));
        Self {
            station,
            pos: section.pos + Vec3::Y * (rise * 0.5) - rotation * Vec3::Y * (depth * 0.5),
            rotation,
            size: Vec3::new(HALF_WIDTH * 2.0, depth, rise.hypot(run)),
        }
    }
}

struct Span {
    origin: Section,
    start: f32,
    length: f32,
    turn: f32,
    radius: f32,
}

impl Span {
    fn sample(&self, distance: f32) -> Section {
        let origin = &self.origin;
        if self.turn == 0.0 {
            return Section::new(origin.pos + origin.forward * distance, origin.forward);
        }
        let (sin, cos) = (distance / self.radius).sin_cos();
        let right = origin.right * self.turn;
        Section::new(
            origin.pos + self.radius * (origin.forward * sin + right * (1.0 - cos)),
            origin.forward * cos + right * sin,
        )
    }

    fn project(&self, pos: Vec3) -> f32 {
        let delta = pos - self.origin.pos;
        let along = delta.dot(self.origin.forward);
        let distance = if self.turn == 0.0 {
            along
        } else {
            self.radius * along.atan2(self.radius - self.turn * delta.dot(self.origin.right))
        };
        distance.clamp(0.0, self.length)
    }

    fn barriers(&self, walls: &mut Vec<Wall>) {
        let thickness = 0.1;
        let height = 0.13;
        let count = if self.turn == 0.0 {
            self.length.ceil()
        } else {
            14.0
        };
        let stride = self.length / count;
        for i in 0..count as usize {
            let distance = (i as f32 + 0.5) * stride;
            let section = self.sample(distance);
            for side in [-1.0, 1.0] {
                let offset = side * (HALF_WIDTH + 0.5 * thickness);
                let length = if self.turn == 0.0 {
                    stride
                } else {
                    // Tangent segments meet at the outer edge of each bend.
                    2.0 * (self.radius - self.turn * offset + 0.5 * thickness)
                        * (0.5 * stride / self.radius).tan()
                };
                walls.push(Wall {
                    pos: section.pos + section.right * offset + Vec3::Y * (height * 0.5),
                    yaw: section.yaw,
                    pitch: 0.,
                    roll: 0.,
                    size: Vec3::new(thickness, height, length),
                });
            }
        }
    }
}

/// Circuit measurements in meters from the starting line.
pub struct Track {
    /// Venue of this circuit.
    pub course: Course,
    spans: Vec<Span>,
    hills: Vec<Transition>,
    banks: Vec<Transition>,
    widths: Vec<Transition>,
    /// Horizontal length of one lap.
    pub length: f32,
    /// Ordered checkpoint distances.
    pub gates: Vec<f32>,
    /// Edge barriers.
    pub walls: Vec<Wall>,
    /// Obstacles within the barriers.
    pub obstacles: Vec<Wall>,
    /// Jumps in lap order.
    pub ramps: Vec<Ramp>,
}

impl Track {
    /// Build the circuit from the embedded route description.
    pub fn new(course: Course) -> Self {
        let profile = course.profile();
        let (mut hills, mut banks, mut widths) = (Vec::new(), Vec::new(), Vec::new());
        let mut obstacles = Vec::new();
        let corners: Vec<_> = route_lines(profile.route)
            .filter_map(|line| {
                let mut fields = line.split_whitespace();
                let first = fields.next()?;
                let number = |s: &str| s.parse::<f32>().expect("route coordinate");
                if matches!(first, "hill" | "bank" | "widen" | "obstacle") {
                    let [a, b, c, d, e]: [f32; 5] = fields
                        .map(number)
                        .collect::<Vec<_>>()
                        .try_into()
                        .unwrap_or_else(|_| panic!("{course}: expected five values in {line}"));
                    if first == "obstacle" {
                        assert!(
                            b.abs() == 1. && c > 0. && d > 0. && e > 0.,
                            "{course}: invalid obstacle {line}"
                        );
                        obstacles.push((a, b, Vec3::new(c, d, e)));
                    } else {
                        assert!(
                            0. <= b && b < c && c <= d && d < e,
                            "{course}: unordered stations in {line}"
                        );
                        let change = Transition {
                            peak: a,
                            stations: [b, c, d, e],
                        };
                        match first {
                            "hill" => hills.push(change),
                            "bank" => banks.push(change),
                            _ => widths.push(change),
                        }
                    }
                    return None;
                }
                let values = std::iter::once(first)
                    .chain(fields)
                    .map(number)
                    .collect::<Vec<_>>();
                let jump = match values.as_slice() {
                    [_, _, _] => None,
                    [_, _, _, distance, rise] => Some((*distance, *rise)),
                    _ => panic!("invalid route row in {course}: {line}"),
                };
                Some((Vec3::new(values[0], 0., values[1]), values[2], jump))
            })
            .collect();
        let mut track = Self {
            course,
            spans: Vec::new(),
            hills,
            banks,
            widths,
            length: 0.0,
            gates: vec![0.0],
            walls: Vec::new(),
            obstacles: Vec::new(),
            ramps: Vec::new(),
        };
        let mut from = Vec3::ZERO;
        let mut forward = Vec3::NEG_Z;
        // The optional jump is measured from the start of the incoming straight.
        for (i, &(corner, radius, jump)) in corners.iter().enumerate() {
            let exit = corners.get(i + 1).map_or(Vec3::ZERO, |c| c.0);
            let next = (exit - corner) / (exit - corner).abs().max_element();
            assert!(
                radius > HALF_WIDTH
                    && forward.dot(next) == 0.
                    && (corner - from).dot(forward) > radius
                    && (corner - from).cross(forward).length_squared() == 0.,
                "{course}: invalid approach to corner {i}"
            );
            let entry = corner - forward * radius;
            let length = entry.distance(from);
            if let Some((distance, rise)) = jump {
                assert!(
                    distance > 2.5 && distance + 0.6 < length && rise > 0.,
                    "{course}: misplaced ramp at {i}"
                );
                track.gates.push(track.length + distance - 2.5);
                track.ramps.push(Ramp::new(
                    Section::new(from + forward * distance, forward),
                    rise,
                    track.length + distance,
                ));
            } else {
                track.gates.push(track.length + length * 0.5);
            }
            track.push(from, forward, length, 0.0, 0.);
            track.gates.push(track.length + FRAC_PI_2 * radius * 0.5);
            track.push(
                entry,
                forward,
                FRAC_PI_2 * radius,
                forward.cross(Vec3::Y).dot(next),
                radius,
            );
            from = corner + next * radius;
            forward = next;
        }
        assert!(
            forward == Vec3::NEG_Z && from.x == 0. && from.z > GRID[0].1,
            "{course}: grid clearance"
        );
        track.gates.push(track.length + from.z * 0.5);
        track.push(from, forward, from.z, 0.0, 0.);
        if track.profiled() {
            track.build_rails();
        }
        for (station, side, size) in obstacles {
            let mid = track.sample(station);
            let rot = mid.rotation();
            let (yaw, pitch, roll) = rot.to_euler(glam::EulerRot::YXZ);
            let offset = side * (mid.half_width - (size.x * 0.5 + 0.01));
            track.obstacles.push(Wall {
                pos: mid.pos + mid.right * offset + rot * Vec3::Y * (size.y * 0.5 - 0.005),
                yaw,
                pitch,
                roll,
                size,
            });
        }
        track
    }

    /// Whether an elevated road surface is needed.
    pub fn has_hills(&self) -> bool {
        !self.hills.is_empty()
    }

    fn profiled(&self) -> bool {
        !(self.hills.is_empty() && self.widths.is_empty() && self.banks.is_empty())
    }

    fn build_rails(&mut self) {
        for span in &self.spans {
            let count = (span.length / 0.62).ceil() as usize;
            let step = span.length / count as f32;
            for i in 0..count {
                let start = span.start + i as f32 * step;
                let mid = self.sample(start + step * 0.5);
                for side in [-1., 1.] {
                    let edge = |s: f32| {
                        let row = self.sample(s);
                        row.pos + row.right * (side * (row.half_width + 0.05))
                    };
                    let a = edge(start);
                    let b = edge(start + step);
                    let rot = frame(b - a, mid.right);
                    let (yaw, pitch, roll) = rot.to_euler(glam::EulerRot::YXZ);
                    self.walls.push(Wall {
                        pos: (a + b) * 0.5 + rot * Vec3::Y * 0.06,
                        yaw,
                        pitch,
                        roll,
                        size: Vec3::new(0.1, 0.14, a.distance(b) + 0.012),
                    });
                }
            }
        }
    }

    fn rows(&self) -> impl Iterator<Item = (f32, Section)> {
        let n = (self.length * 8.).ceil() as usize;
        (0..n).map(move |i| {
            let s = self.length * i as f32 / n as f32;
            (s, self.sample(s))
        })
    }

    /// Triangle mesh for collisions where the surface departs from the flat tile grid.
    pub fn road_mesh(&self) -> Option<RoadMesh> {
        if !self.profiled() {
            return None;
        }
        let mut vertices = Vec::new();
        for (_, row) in self.rows() {
            for i in 0..=12 {
                let x = (i as f32 - 6.) / 6. * (row.half_width + 0.08);
                vertices.push(row.pos + row.right * x);
            }
        }
        let n = vertices.len() as u32;
        let mut faces = Vec::new();
        for a in (0..n).step_by(13) {
            let b = (a + 13) % n;
            for j in 0..12 {
                faces.push([a + j, a + j + 1, b + j + 1]);
                faces.push([a + j, b + j + 1, b + j]);
            }
        }
        Some((vertices, faces))
    }

    /// The spans and collision shapes used by the scene exporter.
    #[cfg(feature = "bake")]
    pub fn layout(&self) -> String {
        let (lo, hi) = self.bounds();
        let mut lines = format!(
            "bounds {} {} {} {} {}\n",
            self.length,
            lo.x + HALF_WIDTH,
            lo.z + HALF_WIDTH,
            hi.x - HALF_WIDTH,
            hi.z - HALF_WIDTH
        );
        for span in &self.spans {
            let p = &span.origin;
            let k = if span.turn == 0. {
                0.
            } else {
                span.turn / span.radius
            };
            writeln!(
                lines,
                "span {} {} {} {} {} {}",
                span.start, p.pos.x, p.pos.z, p.yaw, span.length, k
            )
            .unwrap();
        }
        if self.profiled() {
            for (s, row) in self.rows() {
                writeln!(
                    lines,
                    "profile {s} {} {} {}",
                    row.pos.y, row.half_width, row.right.y
                )
                .unwrap();
            }
        }
        let rail = self.walls.iter().map(|wall| ("rail", wall));
        let obstacles = self.obstacles.iter().map(|wall| ("obstacle", wall));
        for (kind, w) in rail.chain(obstacles) {
            if self.profiled() || kind == "obstacle" {
                writeln!(
                    lines,
                    "{kind} {} {} {} {} {} {} {} {} {}",
                    w.pos.x, w.pos.y, w.pos.z, w.yaw, w.size.x, w.size.y, w.size.z, w.pitch, w.roll
                )
                .unwrap();
                continue;
            }
            writeln!(
                lines,
                "wall {} {} {} {} {} {} {}",
                w.pos.x, w.pos.y, w.pos.z, w.yaw, w.size.x, w.size.y, w.size.z
            )
            .unwrap();
        }
        for r in &self.ramps {
            let dir = r.rotation * Vec3::NEG_Z;
            writeln!(
                lines,
                "ramp {} {} {} {} {} {} {} {}",
                r.pos.x,
                r.pos.y,
                r.pos.z,
                (-dir.x).atan2(-dir.z),
                dir.y.asin(),
                r.size.x,
                r.size.y,
                r.size.z
            )
            .unwrap();
        }
        lines
    }

    /// Portable digest of the layout inputs and geometry revision.
    pub fn signature(course: Course) -> String {
        route_signature(course.profile().route)
    }

    /// Horizontal bounds of the corner centers plus the nominal shoulder.
    pub fn bounds(&self) -> (Vec3, Vec3) {
        let mut min = Vec3::ZERO;
        let mut max = Vec3::ZERO;
        for span in &self.spans {
            min = min.min(span.origin.pos);
            max = max.max(span.origin.pos);
        }
        let shoulder = Vec3::new(HALF_WIDTH, 0., HALF_WIDTH);
        (min - shoulder, max + shoulder)
    }

    fn push(&mut self, pos: Vec3, forward: Vec3, length: f32, turn: f32, radius: f32) {
        let span = Span {
            origin: Section::new(pos, forward),
            start: self.length,
            length,
            turn,
            radius,
        };
        if !self.profiled() {
            span.barriers(&mut self.walls);
        }
        self.spans.push(span);
        self.length += length;
    }

    /// Start wide, cut the apex and run back out on exit. The shortest
    /// straights blend the run-out of one bend with the next approach.
    pub fn line(&self, s: f32) -> f32 {
        let s = s.rem_euclid(self.length);
        let i = self.spans.partition_point(|span| span.start <= s) - 1;
        let span = &self.spans[i];
        let along = s - span.start;
        if span.turn != 0. {
            let cut = (std::f32::consts::PI * along / span.length).sin();
            return span.turn * (1.5 * cut * cut - 0.5);
        }
        let n = self.spans.len();
        let previous = &self.spans[(i + n - 1) % n];
        let next = &self.spans[(i + 1) % n];
        let blend = |distance: f32| {
            let t = (1. - distance / span.length.min(4.)).max(0.);
            t * t * (3. - 2. * t)
        };
        -0.5 * (previous.turn * blend(along) + next.turn * blend(span.length - along))
    }

    /// Speed allowed by cornering and braking limits on approach to bends.
    pub fn target_speed(&self, s: f32, lane: f32, top: f32, cornering: f32, braking: f32) -> f32 {
        let s = s.rem_euclid(self.length);
        let mut squared = top * top;
        for span in &self.spans {
            if span.turn == 0. {
                continue;
            }
            let ahead = if s >= span.start && s < span.start + span.length {
                0.
            } else {
                (span.start - s).rem_euclid(self.length)
            };
            let radius = span.radius - lane * span.turn;
            // Reserve tire load for steering before the point of turn-in.
            let entry = cornering * radius;
            squared = squared.min(entry + 2. * braking * (ahead - 0.72).max(0.));
        }
        squared.sqrt()
    }

    /// Road cross section at a lap distance, wrapping at the finish line.
    pub fn sample(&self, s: f32) -> Section {
        let s = s.rem_euclid(self.length);
        let span = &self.spans[self.spans.partition_point(|span| span.start <= s) - 1];
        let mut row = span.sample(s - span.start);
        if self.profiled() {
            for hill in &self.hills {
                let (height, grade) = hill.sample(s);
                row.pos.y += height;
                row.grade += grade;
            }
            row.right.y = self.banks.iter().map(|bank| bank.sample(s).0).sum();
            row.half_width += self
                .widths
                .iter()
                .map(|width| width.sample(s).0)
                .sum::<f32>();
        }
        row
    }

    /// Lap distance and horizontal separation at the nearest point on the center line.
    pub fn closest(&self, pos: Vec3) -> (f32, f32) {
        let mut nearest = (0.0, f32::INFINITY);
        for span in &self.spans {
            let d = span.project(pos);
            let mut delta = pos - span.sample(d).pos;
            delta.y = 0.0;
            let distance = delta.length_squared();
            if distance < nearest.1 {
                nearest = (span.start + d, distance);
            }
        }
        (nearest.0, nearest.1.sqrt())
    }
}
