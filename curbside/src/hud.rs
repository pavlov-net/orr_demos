use crate::course::Course;
use crate::race::{CARS, LAPS, NUMBERS, Race};
use egui::{
    Align2, Color32 as Color, Direction, FontData, FontDefinitions, FontId, Painter, Pos2, Rect,
    Shape, Stroke, Ui, vec2,
};

pub(crate) fn context() -> egui::Context {
    let ctx = egui::Context::default();
    let mut fonts = FontDefinitions::empty();
    let face = FontData::from_static(include_bytes!("../assets/fonts/FiraMono-Medium.ttf"));
    fonts.font_data.insert("Fira Mono".into(), face.into());
    for family in fonts.families.values_mut() {
        family.push("Fira Mono".into());
    }
    ctx.set_fonts(fonts);
    ctx
}

pub(crate) struct Status<'a> {
    pub courses: &'a [Course],
    pub paused: bool,
    pub demo: bool,
    pub ready: bool,
    pub compiling: bool,
    pub speed: f32,
    pub telemetry: bool,
    pub density: bool,
    pub playstation: bool,
}

const BLACK: Color = Color::from_rgb(8, 12, 21);
const WHITE: Color = Color::from_rgb(251, 249, 238);
const ORANGE: Color = Color::from_rgb(255, 87, 38);
const AQUA: Color = Color::from_rgb(98, 255, 226);
const ASH: Color = Color::from_rgb(186, 199, 206);
const SLATE: Color = Color::from_rgb(55, 66, 80);
const LIVERY: [Color; CARS] = [
    ORANGE,
    Color::from_rgb(12, 205, 246),
    Color::from_rgb(255, 202, 24),
    Color::from_rgb(169, 116, 255),
];
const BODIES: [&str; CARS] = ["MANTA GT", "RALLY HATCH", "BAJA PICKUP", "PROTOTYPE"];

struct Canvas<'a> {
    course: Course,
    p: &'a Painter,
    rect: Rect,
    scale: f32,
    width: f32,
    height: f32,
}

fn clock(t: f32) -> String {
    let ms = (t * 1000.).round() as u64;
    format!("{:02}:{:02}.{:03}", ms / 60000, (ms / 1000) % 60, ms % 1000)
}

impl Canvas<'_> {
    fn at(&self, x: f32, y: f32) -> Pos2 {
        self.rect.min + vec2(x, y) * self.scale
    }

    fn rect(&self, x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect::from_min_size(self.at(x, y), vec2(w, h) * self.scale)
    }

    fn type_at(&self, x: f32, y: f32, align: Align2, text: &str, size: f32, color: Color) {
        self.p.text(
            self.at(x, y),
            align,
            text,
            FontId::monospace(size * self.scale),
            color,
        );
    }

    fn label(&self, x: f32, y: f32, text: &str, size: f32, color: Color) {
        self.type_at(x, y, Align2::LEFT_CENTER, text, size, color);
    }

    fn shape(&self, points: impl IntoIterator<Item = Pos2>, color: Color) {
        self.p.add(Shape::convex_polygon(
            points.into_iter().collect(),
            color,
            Stroke::NONE,
        ));
    }

    fn slash(&self, x: f32, y: f32, w: f32, h: f32, color: Color) {
        let offset = h * 0.25;
        self.shape(
            [
                self.at(x + offset, y),
                self.at(x + w + offset, y),
                self.at(x + w, y + h),
                self.at(x, y + h),
            ],
            color,
        );
    }

    fn shadow(&self, rect: Rect, direction: Direction, alpha: u8) {
        self.p.add(Shape::gradient_rect(
            rect,
            direction,
            [
                Color::from_rgba_unmultiplied(4, 8, 17, alpha),
                Color::TRANSPARENT,
            ],
        ));
    }

    fn key(&self, x: f32, y: f32, key: &str) -> f32 {
        let w = key.len() as f32 * 8. + 15.;
        self.p.rect_filled(self.rect(x, y - 11., w, 22.), 3, WHITE);
        self.type_at(x + w * 0.5, y, Align2::CENTER_CENTER, key, 13., BLACK);
        x + w + 9.
    }

    fn hint(&self, x: f32, y: f32, key: &str, action: &str) {
        self.label(self.key(x, y, key), y, action, 15., WHITE);
    }

    fn stripes(&self, x: f32, y: f32, h: f32) {
        for i in 0..3 {
            self.slash(x + i as f32 * h * 0.43, y, h * 0.282, h, ORANGE);
        }
    }

    // The wordmark and the telemetry share a 12 by 16 slanted type grid.
    fn display(&self, x: f32, y: f32, height: f32, text: &str, ink: Color) {
        let unit = height / 16.;
        let mut pen = x;
        for ch in text.bytes() {
            let point = |u: f32, v: f32| self.at(pen + unit * (u + 4. - 0.25 * v), y + unit * v);
            let poly = |pts: &[(f32, f32)]| self.shape(pts.iter().map(|&(a, b)| point(a, b)), ink);
            let bar = |l, t, r, b| poly(&[(l, t), (r, t), (r, b), (l, b)]);
            let top = || {
                poly(&[
                    (0., 2.),
                    (2., 0.),
                    (10., 0.),
                    (12., 2.),
                    (12., 3.6),
                    (0., 3.6),
                ]);
            };
            let bottom = || {
                poly(&[
                    (0., 12.4),
                    (12., 12.4),
                    (12., 14.),
                    (10., 16.),
                    (2., 16.),
                    (0., 14.),
                ]);
            };
            let stem = || bar(0., 0., 3.9, 16.);
            let waist = || bar(0., 6.3, 12., 9.7);
            match ch {
                b'C' => {
                    top();
                    bottom();
                    bar(0., 2., 3.9, 14.);
                    bar(8.2, 2., 12., 5.4);
                    bar(8.2, 10.6, 12., 14.);
                }
                b'U' => {
                    bottom();
                    bar(0., 0., 3.9, 14.);
                    bar(8.1, 0., 12., 14.);
                }
                b'R' | b'B' | b'P' => {
                    stem();
                    top();
                    poly(&[(8.1, 2.), (12., 2.), (12., 7.6), (10., 9.6), (8.1, 9.6)]);
                    bar(1., 6.3, 10., 9.7);
                    if ch == b'R' {
                        poly(&[(5., 8.), (9.3, 8.), (12.45, 16.), (8., 16.)]);
                    } else if ch == b'B' {
                        poly(&[(8.1, 7.), (10., 7.), (12., 9.), (12., 14.), (8.1, 14.)]);
                        bottom();
                    }
                }
                b'I' => stem(),
                b'E' => {
                    stem();
                    bar(0., 0., 12., 3.6);
                    bar(0., 6.3, 10.6, 9.7);
                    bar(0., 12.4, 12., 16.);
                }
                b'1' => {
                    poly(&[(2.1, 2.3), (6.9, 0.), (9.3, 0.), (9.3, 4.), (2.1, 6.2)]);
                    bar(5.3, 2., 9.3, 16.);
                }
                b'4' => {
                    bar(0., 0., 3.9, 9.7);
                    bar(8.1, 0., 12., 16.);
                    waist();
                }
                b'7' => {
                    bar(0., 0., 12., 3.7);
                    poly(&[(8.1, 3.), (12., 3.), (7.1, 16.), (2.7, 16.)]);
                }
                b'G' => {
                    top();
                    bottom();
                    bar(0., 2., 3.9, 14.);
                    bar(6.1, 6.8, 12., 10.);
                    bar(8.1, 7., 12., 14.);
                }
                b'A' => {
                    top();
                    bar(0., 2., 3.9, 16.);
                    bar(8.1, 2., 12., 16.);
                    waist();
                }
                b'D' | b'O' | b'S' | b'0' | b'2' | b'3' | b'5' | b'6' | b'8' | b'9' => {
                    top();
                    bottom();
                    if ch == b'D' {
                        stem();
                    }
                    if !matches!(ch, b'D' | b'O' | b'0') {
                        waist();
                    }
                    if !matches!(ch, b'2' | b'3') {
                        bar(0., 2., 3.9, 8.5);
                    }
                    if !matches!(ch, b'5' | b'6' | b'S') {
                        bar(8.1, 2., 12., 8.5);
                    }
                    if !matches!(ch, b'3' | b'5' | b'S' | b'9') {
                        bar(0., 7.5, 3.9, 14.);
                    }
                    if ch != b'2' {
                        bar(8.1, 7.5, 12., 14.);
                    }
                }
                _ => unreachable!("display glyph"),
            }
            pen += unit * if ch == b'I' { 5.6 } else { 13.7 };
        }
    }

    fn logo(&self, x: f32, y: f32, h: f32) {
        self.display(x, y, h, "CURB", WHITE);
        self.display(x + 3.45 * h, y, h, "SIDE", ORANGE);
    }

    fn location(&self, x: f32, y: f32) {
        self.stripes(x, y - 7., 14.);
        self.label(x + 31., y, self.course.profile().district, 17., WHITE);
        self.label(x + 124., y, "/", 17., ORANGE);
        self.label(x + 143., y, self.course.profile().name, 17., WHITE);
    }

    fn warming(&self, seconds: f64) {
        let x = self.width * 0.5;
        let y = self.height * 0.5;
        self.p.rect_filled(self.rect, 0, BLACK);
        for i in 0..5 {
            self.slash(
                x - 356. + i as f32 * 148. - self.height * 0.125,
                0.,
                129.,
                self.height,
                Color::from_rgb(13, 19, 30),
            );
        }
        self.logo(x - 195., y - 50., 60.);
        self.type_at(
            x,
            y + 67.,
            Align2::CENTER_CENTER,
            "COMPILING SHADERS",
            15.,
            WHITE,
        );
        let peak = (seconds * 18.).rem_euclid(36.) as f32;
        for i in 0..36 {
            let distance = (peak - i as f32).rem_euclid(36.);
            let color = if distance < 4. { ORANGE } else { SLATE };
            self.slash(x - 195. + i as f32 * 10.86, y + 32., 7.6, 6., color);
        }
    }

    fn ready(&self, playstation: bool, shell: usize, courses: &[Course]) {
        let bottom = self.height;
        self.shadow(
            self.rect(0., bottom - 287., self.width, 287.),
            Direction::BottomUp,
            255,
        );
        let mut shade = egui::Mesh::default();
        shade.colored_vertex(self.at(0., bottom), BLACK.gamma_multiply(0.84));
        shade.colored_vertex(self.at(0., bottom - 420.), Color::TRANSPARENT);
        shade.colored_vertex(self.at(825., bottom), Color::TRANSPARENT);
        shade.add_triangle(0, 1, 2);
        self.p.add(shade);
        self.location(49., bottom - 189.);
        self.logo(44., bottom - 161., 59.);
        let x = self.width - 365.;
        let selector = bottom - 185.;
        self.slash(x, selector - 24., 317., 48., BLACK.gamma_multiply(0.94));
        self.slash(x + 6., selector - 24., 7., 48., AQUA);
        if courses.len() > 1 {
            self.key(x + 30., selector, if playstation { "<" } else { "[" });
            self.key(x + 265., selector, if playstation { ">" } else { "]" });
        }
        self.label(x + 77., selector, self.course.profile().name, 17., WHITE);
        for (i, &course) in courses.iter().enumerate() {
            self.slash(
                x + 77. + i as f32 * 27.,
                selector + 14.,
                23.,
                3.,
                if course == self.course { AQUA } else { SLATE },
            );
        }
        let row = bottom - 129.;
        self.slash(x, row - 24., 317., 48., BLACK.gamma_multiply(0.90));
        self.slash(x + 6., row - 24., 7., 48., LIVERY[shell]);
        self.key(x + 30., row, if playstation { "L1" } else { "Q" });
        self.label(
            x + 77.,
            row,
            &format!("#{}", NUMBERS[shell]),
            18.,
            LIVERY[shell],
        );
        self.label(x + 123., row, BODIES[shell], 17., WHITE);
        self.key(x + 265., row, if playstation { "R1" } else { "E" });
        let y = bottom - 56.;
        self.slash(43., y - 22., 236., 44., ORANGE);
        self.p
            .rect_filled(self.rect(62., y - 12., 55., 24.), 3, BLACK);
        self.type_at(89.5, y, Align2::CENTER_CENTER, "ENTER", 14., WHITE);
        self.p
            .circle_filled(self.at(134., y), 11. * self.scale, BLACK);
        self.type_at(
            134.,
            y,
            Align2::CENTER_CENTER,
            if playstation { "X" } else { "A" },
            14.,
            WHITE,
        );
        self.label(160., y, "START RACE", 17., BLACK);
        self.hint(
            311.,
            y,
            if playstation { "CREATE" } else { "TAB" },
            "Autopilot",
        );
        self.hint(475., y, "V", "Showcase");
        if playstation {
            let x = self.width - 508.;
            self.hint(x, y, "R2", "Drive");
            self.hint(x + 96., y, "CIRCLE", "Drift");
            self.hint(x + 224., y, "SQUARE", "Camera");
            self.hint(x + 361., y, "OPTIONS", "Pause");
        } else {
            let x = self.width - 489.;
            self.hint(x, y, "WASD", "Drive");
            self.hint(x + 130., y, "SPACE", "Drift");
            self.hint(x + 259., y, "C", "Camera");
            self.hint(x + 366., y, "P", "Pause");
        }
    }

    fn pause(&self, playstation: bool) {
        self.shadow(self.rect, Direction::LeftToRight, 251);
        let x = 61.;
        let y = self.height * 0.5 - 245.;
        self.location(x, y);
        self.display(x - 3., y + 28., 44., "PAUSED", WHITE);
        self.label(x, y + 114., "KEYBOARD", 14., ASH);
        let pad = |generic, ps| if playstation { ps } else { generic };
        self.label(x + 231., y + 114., pad("GAMEPAD", "PLAYSTATION"), 14., ASH);
        for (i, (key, action, button)) in [
            (
                "WASD",
                "Drive",
                pad("STICK + RT / LT", "LEFT STICK + R2 / L2"),
            ),
            ("SPACE", "Drift", pad("B", "CIRCLE")),
            ("R", "Recover", pad("Y", "TRIANGLE")),
            ("C", "Camera", pad("X", "SQUARE")),
            ("P", "Resume", pad("START", "OPTIONS")),
            ("TAB", "Autopilot", pad("BACK", "CREATE")),
            ("V", "Showcase", ""),
            ("F2", "Return to grid", "D-PAD UP"),
            ("T", "Telemetry", ""),
            ("H", "Toggle HUD", ""),
            ("ENTER", "Restart", pad("A", "CROSS")),
            ("ESC", "Quit", ""),
        ]
        .into_iter()
        .enumerate()
        {
            let row = y + 147. + i as f32 * 34.;
            self.key(x, row, key);
            self.label(x + 85., row, action, 16., WHITE);
            self.label(x + 231., row, button, 15., AQUA);
        }
    }

    fn results(&self, race: &Race, total: f32, playstation: bool) {
        self.shadow(self.rect, Direction::LeftToRight, 250);
        let x = 54.;
        let y = self.height * 0.5 - 191.;
        self.location(x, y);
        self.label(x, y + 46., "FINISH", 17., ASH);
        let player = race.cars[0];
        self.display(x - 4., y + 67., 70., &player.place.to_string(), ORANGE);
        self.label(x + 81., y + 86., "RACE TIME", 14., ASH);
        self.label(x + 81., y + 118., &clock(total), 33., WHITE);
        for (index, car) in race.cars.iter().enumerate() {
            let row = y + 165. + (car.place - 1) as f32 * 34.;
            let ink = if index == 0 { BLACK } else { WHITE };
            let bg = if index == 0 {
                WHITE
            } else {
                BLACK.gamma_multiply(0.71)
            };
            self.slash(x - 2., row - 15., 329., 30., bg);
            self.label(x + 13., row, &format!("P{}", car.place), 15., ink);
            let shell = race.shells[index];
            self.slash(x + 51., row - 9., 7., 18., LIVERY[shell]);
            self.label(x + 73., row, &format!("#{}", NUMBERS[shell]), 15., ink);
            if index == 0 {
                self.label(x + 117., row, "YOU", 14., ink);
            }
            self.type_at(
                x + 314.,
                row,
                Align2::RIGHT_CENTER,
                &car.finished.map_or_else(|| "RACING".into(), clock),
                16.,
                ink,
            );
        }
        if let Some(best) = player.best {
            self.label(x, y + 308., "BEST LAP", 15., ASH);
            self.label(x + 106., y + 308., &clock(best), 18., AQUA);
        }
        self.hint(
            x,
            y + 362.,
            if playstation { "CROSS" } else { "ENTER" },
            "Race again",
        );
        self.hint(x + 207., y + 362., "ESC", "Quit");
    }

    fn map(&self, race: &Race) {
        let points: Vec<_> = (0..512)
            .map(|i| {
                let p = race.track.sample(race.track.length * i as f32 / 512.).pos;
                egui::pos2(p.x, p.z)
            })
            .collect();
        let bounds = Rect::from_points(&points);
        let scale = self.scale * 158. / bounds.size().max_elem();
        let map = |p: Pos2| self.at(103., self.height - 104.) + (p - bounds.center()) * scale;
        let circuit: Vec<_> = points.into_iter().map(map).collect();
        self.p.add(Shape::closed_line(
            circuit.clone(),
            Stroke::new(10. * self.scale, BLACK),
        ));
        self.p.add(Shape::closed_line(
            circuit,
            Stroke::new(4. * self.scale, WHITE),
        ));
        let start = map(Pos2::ZERO);
        self.p.line_segment(
            [
                start - vec2(8., 0.) * self.scale,
                start + vec2(8., 0.) * self.scale,
            ],
            Stroke::new(4. * self.scale, AQUA),
        );
        for (i, driver) in race.cars.iter().enumerate().rev() {
            let center = map(egui::pos2(driver.pos.x, driver.pos.z));
            self.p.circle_filled(center, 6.2 * self.scale, BLACK);
            self.p
                .circle_filled(center, 4.6 * self.scale, LIVERY[race.shells[i]]);
            if i == 0 {
                let f = driver.rotation * glam::Vec3::NEG_Z;
                let d = vec2(f.x, f.z).normalized() * self.scale;
                let n = vec2(-d.y, d.x);
                self.p.circle_stroke(
                    center,
                    7.5 * self.scale,
                    Stroke::new(2. * self.scale, WHITE),
                );
                self.shape(
                    [
                        center + d * 15.,
                        center + d * 8. + n * 4.,
                        center + d * 8. - n * 4.,
                    ],
                    WHITE,
                );
            }
        }
    }

    fn telemetry(&self, car: &crate::race::Car) {
        let x = 32.;
        let y = 107.;
        self.shape(
            [(0., 0.), (284., 0.), (284., 266.), (279., 286.), (0., 286.)]
                .map(|(dx, dy)| self.at(x + dx, y + dy)),
            BLACK.gamma_multiply(0.91),
        );
        self.stripes(x + 14., y + 13., 12.);
        self.label(x + 39., y + 19., "TELEMETRY", 16., WHITE);
        self.type_at(x + 269., y + 19., Align2::RIGHT_CENTER, "[T]", 14., ASH);
        for dy in [38., 84., 113.] {
            self.p
                .rect_filled(self.rect(x + 13., y + dy, 257., 1.), 0, SLATE);
        }
        let input = car.steering_input;
        let percent = (input * 100.).round() as i32;
        let text = if percent == 0 {
            "0%".into()
        } else {
            format!("{percent:+}%")
        };
        self.label(x + 13., y + 55., "Steer", 13., ASH);
        self.type_at(x + 102., y + 55., Align2::RIGHT_CENTER, &text, 14., AQUA);
        for (i, name) in ["FL", "FR"].into_iter().enumerate() {
            // Positive chassis yaw turns the car left. Match the stick's right-positive sign.
            let degrees = -car.steer[i].to_degrees();
            let text = if (degrees * 10.).round() == 0. {
                "0.0°".into()
            } else {
                format!("{degrees:+.1}°")
            };
            let right = x + 190. + i as f32 * 79.;
            self.label(right - 70., y + 55., name, 13., ASH);
            self.type_at(right, y + 55., Align2::RIGHT_CENTER, &text, 14., WHITE);
        }
        let center = x + 141.5;
        let offset = input * 128.5;
        self.p
            .rect_filled(self.rect(x + 13., y + 69., 257., 5.), 0, SLATE);
        self.p.rect_filled(
            self.rect(center + offset.min(0.), y + 69., offset.abs(), 5.),
            0,
            AQUA,
        );
        self.p
            .rect_filled(self.rect(center - 1., y + 66., 2., 11.), 0, WHITE);
        let y = y + 46.;
        let row = |i: usize| y + 84. + i as f32 * 24.;
        for (i, label) in ["Load N", "Slip m/s", "RPM", "Hub mm", "Wet %"]
            .into_iter()
            .enumerate()
        {
            self.label(x + 13., row(i), label, 13., ASH);
        }
        for (i, name) in ["FL", "FR", "RL", "RR"].into_iter().enumerate() {
            let right = x + 121. + i as f32 * 49.;
            self.type_at(right, y + 53., Align2::RIGHT_CENTER, name, 14., AQUA);
            let field = |r, value: &str, ink| {
                self.type_at(right, row(r), Align2::RIGHT_CENTER, value, 14., ink);
            };
            field(0, &format!("{:.1}", car.load[i]), WHITE);
            field(2, &format!("{:.0}", car.rpm[i]), WHITE);
            field(3, &format!("{:.1}", car.suspension[i] * 1000.), WHITE);
            if car.load[i] > 0. {
                field(1, &format!("{:.2}", car.slip[i]), WHITE);
                field(4, &format!("{:.0}", car.wet[i] * 100.), AQUA);
                let bar = |fraction, ink| {
                    self.p.rect_filled(
                        self.rect(right - 36., y + 195., 36. * fraction, 3.),
                        0,
                        ink,
                    );
                };
                bar(1., SLATE);
                bar(car.wet[i], AQUA);
            } else {
                field(1, "-", ASH);
                field(4, "-", ASH);
            }
        }
        self.p
            .rect_filled(self.rect(x + 13., y + 208., 257., 1.), 0, SLATE);
        let cut = if car.braking {
            "Brake cut"
        } else {
            "Drive cut"
        };
        self.label(x + 13., y + 224., cut, 13., ASH);
        for (i, name) in ["Front", "Rear"].into_iter().enumerate() {
            let right = x + 181. + i as f32 * 88.;
            let percent = (100. * car.torque_cut[i]).round() as i32;
            let ink = if percent > 0 { ORANGE } else { WHITE };
            self.label(right - 78., y + 224., name, 13., ASH);
            self.type_at(
                right,
                y + 224.,
                Align2::RIGHT_CENTER,
                &format!("{percent}%"),
                14.,
                ink,
            );
        }
    }

    fn gauges(&self, race: &Race, state: &Status<'_>) {
        let car = &race.cars[0];
        let bottom = self.height;
        let right = self.width;
        self.shadow(self.rect(0., 0., right, 145.), Direction::TopDown, 180);
        self.shadow(
            self.rect(0., bottom - 189., right, 189.),
            Direction::BottomUp,
            164,
        );
        self.map(race);
        if state.telemetry && race.time > 0. {
            self.telemetry(car);
        }
        self.slash(32., 27., 99., 60., ORANGE);
        self.display(49., 38., 38., &car.place.to_string(), BLACK);
        self.label(93., 60., &format!("/ {CARS}"), 16., BLACK);
        self.slash(137., 27., 132., 60., BLACK.gamma_multiply(0.89));
        self.label(160., 57., "LAP", 16., ASH);
        self.display(199., 44., 25., &car.lap.to_string(), WHITE);
        self.label(229., 58., &format!("/ {LAPS}"), 15., ASH);
        self.type_at(
            right - 37.,
            39.,
            Align2::RIGHT_CENTER,
            &clock(race.time.max(0.)),
            26.,
            WHITE,
        );
        self.type_at(right - 205., 39., Align2::RIGHT_CENTER, "RACE", 14., ASH);
        self.type_at(
            right - 37.,
            67.,
            Align2::RIGHT_CENTER,
            &clock(car.lap_time),
            18.,
            AQUA,
        );
        self.type_at(right - 160., 67., Align2::RIGHT_CENTER, "LAP", 14., ASH);
        if let Some(best) = car.best {
            self.type_at(
                right - 37.,
                91.,
                Align2::RIGHT_CENTER,
                &clock(best),
                16.,
                WHITE,
            );
            self.type_at(right - 160., 91., Align2::RIGHT_CENTER, "BEST", 14., ASH);
        }
        let kmh = state.speed * 3.6;
        let speed = format!("{kmh:.0}");
        self.display(
            right - 117. - speed.len() as f32 * 49.66,
            bottom - 115.,
            58.,
            &speed,
            WHITE,
        );
        self.label(right - 101., bottom - 66., "KM/H", 17., WHITE);
        for j in 0..20 {
            let lit = kmh > j as f32 * 2.;
            let color = if !lit {
                SLATE
            } else if j > 15 {
                ORANGE
            } else {
                AQUA
            };
            self.slash(right - 224. + j as f32 * 9.1, bottom - 43., 6.1, 10., color);
        }
        let center = self.width * 0.5;
        if state.demo {
            let width = if state.playstation { 222. } else { 194. };
            self.slash(center - width * 0.5 - 4., 25., width, 33., BLACK);
            self.type_at(
                center,
                41.,
                Align2::CENTER_CENTER,
                if state.playstation {
                    "CREATE   AUTOPILOT ON"
                } else {
                    "TAB   AUTOPILOT ON"
                },
                15.,
                AQUA,
            );
        }
        if race.time < 0.82 {
            let waiting = race.time < 0.;
            let text = if waiting {
                (-race.time).ceil().to_string()
            } else {
                "GO".into()
            };
            let age = if waiting {
                race.time.rem_euclid(1.)
            } else {
                race.time
            };
            let size = 67. + 11. * (1. - age).powi(4);
            let x = center - size * (if waiting { 0.5 } else { 0.928 });
            let y = self.height * 0.30;
            self.slash(
                center - 110.,
                y - 23.,
                192.,
                123.,
                BLACK.gamma_multiply(0.85),
            );
            self.display(x, y, size, &text, if waiting { WHITE } else { AQUA });
            for i in 0..3 {
                let light = if !waiting {
                    AQUA
                } else if race.time >= (i - 3) as f32 {
                    ORANGE
                } else {
                    SLATE
                };
                self.slash(center - 53. + i as f32 * 36., y + 86., 30., 6., light);
            }
        } else if !state.demo {
            let opposite = race.track.sample(car.progress).forward.dot(car.velocity);
            let upside_down = (car.rotation * glam::Vec3::Y).y < 0.;
            let hint = if upside_down {
                if state.playstation {
                    "TRIANGLE  RECOVER"
                } else {
                    "R   RECOVER"
                }
            } else if opposite < -1. {
                "WRONG WAY"
            } else {
                return;
            };
            let width = if upside_down && state.playstation {
                190.
            } else {
                155.
            };
            self.slash(center - width * 0.5 - 4.5, 99., width, 34., BLACK);
            self.type_at(center, 116., Align2::CENTER_CENTER, hint, 16., ORANGE);
        }
    }
}

fn canvas(ui: &Ui, course: Course) -> Canvas<'_> {
    let rect = ui.max_rect();
    let scale = (rect.width() / 1120.).min(rect.height() / 720.);
    Canvas {
        course,
        p: ui.painter(),
        rect,
        scale,
        width: rect.width() / scale,
        height: rect.height() / scale,
    }
}

pub(crate) fn loading(ui: &mut Ui, next: Course) {
    let canvas = canvas(ui, next);
    canvas.p.rect_filled(canvas.rect, 0, BLACK);
    canvas.type_at(
        canvas.width * 0.5,
        canvas.height * 0.5 - 28.,
        Align2::CENTER_CENTER,
        "LOADING COURSE",
        16.,
        AQUA,
    );
    canvas.type_at(
        canvas.width * 0.5,
        canvas.height * 0.5 + 12.,
        Align2::CENTER_CENTER,
        next.profile().name,
        32.,
        WHITE,
    );
}

pub(crate) fn draw(ui: &mut Ui, race: &Race, state: &Status<'_>) {
    let canvas = canvas(ui, race.track.course);
    if state.compiling {
        canvas.warming(ui.input(|i| i.time));
    } else if state.density && !state.paused {
        canvas.slash(34., 24., 315., 69., BLACK.gamma_multiply(0.92));
        canvas.label(51., 46., "TEXEL DENSITY", 17., WHITE);
        canvas.label(289., 46., "[F6]", 14., ASH);
        canvas.label(48., 73., "32 × 32 texels", 13., AQUA);
        canvas.label(216., 73., "Road decals", 13., ORANGE);
    } else if state.ready {
        canvas.ready(state.playstation, race.shells[0], state.courses);
    } else if state.paused {
        canvas.pause(state.playstation);
    } else if let Some(total) = race.cars[0].finished {
        canvas.results(race, total, state.playstation);
    } else {
        canvas.gauges(race, state);
    }
}
