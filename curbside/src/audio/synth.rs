use crate::course::Course;
use std::f32::consts::{PI, TAU};

pub(super) const HZ: i32 = 48_000;

pub(super) fn sample(ms: usize, repeat: bool, mut f: impl FnMut(f32) -> f32) -> Vec<u8> {
    let n = ms * HZ as usize / 1000;
    let fade = if repeat { HZ as usize / 16 } else { 0 };
    let mut data: Vec<f32> = (0..n + fade).map(|i| f(i as f32 / HZ as f32)).collect();
    // Crossfade the continuation into the attack so the filters don't reset on each lap.
    for i in 0..fade {
        let a = i as f32 / fade as f32;
        data[i] = data[n + i] * (1. - a) + data[i] * a;
    }
    data.truncate(n);
    if repeat {
        let mean = data.iter().sum::<f32>() / n as f32;
        data.iter_mut().for_each(|x| *x -= mean);
    }
    let peak = data.iter().fold(0_f32, |x, y| x.max(y.abs()));
    data.into_iter()
        .flat_map(|x| (x / peak).to_ne_bytes())
        .collect()
}

fn sine(cycles: f32) -> f32 {
    (TAU * cycles).sin()
}

fn decay(time: f32, rate: f32) -> f32 {
    (-time * rate).exp()
}

pub(super) fn noise(seed: u32, f: impl Fn(f32, [f32; 3]) -> f32) -> impl FnMut(f32) -> f32 {
    let mut state = seed;
    let mut filter = [0.; 3];
    move |t| {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        let noise = (state >> 8) as f32 / 8388608. - 1.;
        for (v, k) in filter.iter_mut().zip([0.014, 0.11, 0.53]) {
            *v += k * (noise - *v);
        }
        let [low, mid, top] = filter;
        f(t, [low, mid - low, top - mid])
    }
}

pub(super) fn motor(t: f32, [low, mid, high]: [f32; 3]) -> f32 {
    let wheel = sine(27. * t);
    let phase = 202. * t + 0.019 * wheel + 0.004 * low;
    let rotor = sine(phase) + 0.43 * sine(2. * phase) + 0.29 * sine(4. * phase);
    let gear = sine(9. * phase) + 0.57 * sine(13. * phase);
    (rotor + 0.25 * gear) * (0.67 + 0.15 * wheel) + 2.2 * mid + 0.38 * high + 2.1 * low
}

pub(super) fn road(course: Course) -> impl Fn(f32, [f32; 3]) -> f32 {
    move |t: f32, [low, mid, high]: [f32; 3]| {
        let tread = 0.84 + 0.12 * sine(32. * t) + 0.04 * sine(163. * t);
        // Front and rear axle hits on the joints of the floor at 6 m/s.
        let seams = |spacing: f32| {
            let distance = (t * 6.) % spacing;
            decay(distance, 36.) + decay((distance + spacing - 0.26) % spacing, 36.)
        };
        let bed = match course {
            Course::Pier07 => low * 4.9 + mid * 1.5 + high,
            Course::Glasshouse => {
                (low * 5. + mid * 1.9 + high * 0.8) * (1. + 0.76 * seams(1. / 3.))
            }
            Course::Supermarket => (low * 6. + mid + high * 0.43) * (1. + 0.61 * seams(0.6)),
            Course::Library => (low * 7. + mid + high * 0.38) * (1. + 1.32 * seams(1.)),
            Course::Groundwork => low * 5.2 + mid * 1.86 + high + 8. * high * mid * mid,
            Course::Frost => {
                (low * 2.8 + mid * 2. + high * 0.62)
                    * (0.85 + 0.29 * sine(t * 11.) + 0.16 * sine(t * 23.))
            }
        };
        bed * tread
    }
}

pub(super) fn spray(t: f32, [low, mid, high]: [f32; 3]) -> f32 {
    let spray = 0.72 + 0.20 * sine(t * 14.) + 0.08 * sine(t * 31.);
    (high * 1.6 + mid * 2.2 + low) * spray + (high * mid) * 1.7
}

pub(super) fn slide(course: Course) -> impl Fn(f32, [f32; 3]) -> f32 {
    move |t: f32, [low, mid, high]: [f32; 3]| {
        let flex = 1.4 * sine(7. * t) + 0.53 * sine(13. * t) + 0.15 * low;
        let slip = sine(713. * t + flex) + 0.5 * sine(1191. * t + 1.3 * flex);
        let squeal = slip * (0.7 + 0.3 * sine(4. * t));
        match course {
            Course::Groundwork => 3.6 * low + 1.9 * mid + high * (0.84 + 2.1 * mid),
            Course::Frost => 0.06 * squeal + (2.3 * mid + 1.4 * high) * (0.8 + 0.2 * sine(15. * t)),
            Course::Supermarket | Course::Library => 0.73 * squeal + 1.2 * mid + 0.81 * high,
            _ => 0.41 * squeal + 1.5 * mid + high,
        }
    }
}

pub(super) fn shell(t: f32, [low, mid, high]: [f32; 3]) -> f32 {
    let thud = (sine(82. * t - 0.7 * decay(t, 65.)) + 2. * low) * decay(t, 25.);
    let crack = (2.1 * high + mid + 0.8 * sine(422. * t)) * decay(t, 64.);
    let mut ring = 0.;
    for hit in [0., 0.039, 0.105] {
        let s = t - hit;
        if s >= 0. {
            ring +=
                (sine(638. * s) + 0.66 * sine(878. * s) + mid) * decay(s, 48.) * decay(hit, 13.);
        }
    }
    thud + crack + 0.49 * ring
}

pub(super) fn water(t: f32, [low, mid, high]: [f32; 3]) -> f32 {
    let swell = 0.52 + 0.28 * sine(0.25 * t) + 0.20 * sine(0.375 * t);
    let spray = swell * swell * (0.83 + 0.17 * sine(3. * t));
    let ferry = 0.06 * sine(55. * t + 0.23 * sine(t)) + 0.035 * sine(110. * t);
    4. * low * (0.4 + swell) + (1.8 * mid + high) * spray + ferry
}

pub(super) fn gull(t: f32, [low, mid, _]: [f32; 3]) -> f32 {
    let mut cry = 0.;
    for (at, len, base) in [(0., 0.49, 1190.), (0.58, 0.29, 1120.), (0.95, 0.23, 1080.)] {
        let a = (t - at) / len;
        if (0.0..1.0).contains(&a) {
            let p =
                len * (base * a - 190. * a * a - 19. * sine(a)) + 0.09 * sine(18. * t) + 0.07 * low;
            cry += (sine(p) + 0.38 * sine(2. * p) + 0.35 * mid) * (PI * a).sin() * decay(at, 0.8);
        }
    }
    cry
}

pub(super) fn horn(t: f32) -> f32 {
    let phase = 108. * t + 0.14 * sine(t);
    let chord = sine(phase) + 0.62 * sine(1.503 * phase) + 0.37 * sine(2. * phase);
    chord * (1. - decay(t, 6.)) * decay((t - 1.25).max(0.), 4.)
}

pub(super) fn fountain(t: f32, [low, mid, high]: [f32; 3]) -> f32 {
    let flutter = 0.74 + 0.14 * sine(0.63 * t) + 0.11 * sine(3.31 * t);
    (2.3 * low + 1.65 * mid + 0.78 * high) * flutter + 1.8 * mid * high
}

pub(super) fn drops(t: f32, [_, mid, high]: [f32; 3]) -> f32 {
    let mut drops = 0.;
    for (at, freq, scale) in [
        (0., 882., 1.),
        (0.092, 1226., 0.51),
        (0.61, 1260., 0.62),
        (0.72, 936., 0.29),
    ] {
        let d = t - at;
        if d >= 0. {
            let bubble = sine(d * (freq + 1730. * d));
            drops += scale * (bubble * decay(d, 49.) + (mid + high) * decay(d, 21.));
        }
    }
    drops
}

pub(super) fn songbird(t: f32, [low, mid, _]: [f32; 3]) -> f32 {
    let mut phrase = 0.;
    for (at, len, pitch, sweep) in [
        (0., 0.12, 2010., 295.),
        (0.18, 0.24, 2470., -380.),
        (0.71, 0.15, 1980., 220.),
        (0.93, 0.16, 2330., -325.),
        (1.16, 0.20, 1900., 143.),
    ] {
        let a = (t - at) / len;
        if (0.0..1.).contains(&a) {
            let p = len * a * (pitch + a * sweep) + 0.71 * sine(28. * t) + 0.08 * low;
            phrase += (PI * a).sin() * (sine(p) + 0.16 * sine(2. * p) + 0.24 * mid);
        }
    }
    phrase
}

pub(super) fn diesel(t: f32, [low, mid, _]: [f32; 3]) -> f32 {
    let firing = 41. * t + 0.35 * sine(0.375 * t) + 0.024 * low;
    let exhaust = sine(firing) + 0.78 * sine(2. * firing) + 0.39 * sine(3. * firing);
    3.2 * low + 0.25 * exhaust + mid * (0.65 + 0.28 * sine(firing))
}

pub(super) fn steel(t: f32, [_, mid, high]: [f32; 3]) -> f32 {
    let mut sound = 0.;
    for (at, strength) in [(0., 1.), (0.08, 0.33), (0.534, 0.76), (0.613, 0.21)] {
        let d = t - at;
        if d >= 0. {
            let ring = sine(337. * d) + 0.56 * sine(803. * d) + 0.43 * sine(1281. * d);
            sound += strength * (ring * decay(d, 10.) + (mid + high * 2.) * decay(d, 64.));
        }
    }
    sound
}

pub(super) fn reverse(t: f32, [_, mid, _]: [f32; 3]) -> f32 {
    let pulse = t % 0.81;
    let envelope = (1. - decay(pulse, 62.)) * decay((pulse - 0.295).max(0.), 21.);
    (sine(974. * t) + 0.2 * sine(1948. * t) + 0.28 * mid) * envelope
}

pub(super) fn wind(t: f32, [low, mid, high]: [f32; 3]) -> f32 {
    let gust = 0.64 + 0.22 * sine(0.375 * t) + 0.15 * sine(0.625 * t) + 0.06 * sine(1.375 * t);
    gust * (4.2 * low + (mid + high * 0.45) * gust + 0.053 * sine(299. * t + 18. * gust))
}

pub(super) fn sleigh(t: f32, [_, mid, high]: [f32; 3]) -> f32 {
    let mut sound = 0.;
    for (at, hz) in [
        (0., 2100.),
        (0.09, 1690.),
        (0.29, 2211.),
        (0.65, 1740.),
        (0.82, 2290.),
        (1., 1912.),
    ] {
        let d = t - at;
        if d >= 0. {
            let p = d * hz;
            sound += (sine(p) + 0.7 * sine(p * 1.417) + 0.51 * sine(p * 2.102) + mid + high)
                * decay(d, 14.);
        }
    }
    sound
}

pub(super) fn chimes(pitch: f32) -> impl Fn(f32) -> f32 {
    move |t| {
        let p = t * pitch;
        let rim = sine(p) + 0.46 * sine(1.004 * p) + 0.32 * sine(1.198 * p);
        let bell = 0.56 * sine(2.023 * p) + 0.34 * sine(3.15 * p);
        (rim + bell * decay(t, 1.8)) * decay(t, 1.81) * (1. - decay(t, 160.))
    }
}

pub(super) fn chiller(t: f32, [low, mid, high]: [f32; 3]) -> f32 {
    let fan = 0.11 * sine(59.875 * t) + 0.16 * sine(120. * t) + 0.063 * sine(240. * t);
    fan + low * 3. + (mid + 0.37 * high) * (0.83 + 0.11 * sine(7.75 * t))
}

pub(super) fn scanner(t: f32) -> f32 {
    let pulse = t % 0.774;
    (sine(1976. * t) + 0.17 * sine(3952. * t))
        * (1. - decay(pulse, 520.))
        * decay((pulse - 0.086).max(0.), 33.)
}

pub(super) fn cart(t: f32, [low, mid, high]: [f32; 3]) -> f32 {
    let wheel = t % 0.145;
    let axle = 2.1 * low + mid + 0.25 * sine(1013. * t + 2.8 * sine(8. * t));
    let wire = (sine(428. * wheel) + 0.54 * sine(1341. * wheel) + high) * decay(wheel, 41.);
    (axle + wire) * (PI * t / 1.2).sin()
}

pub(super) fn hall(t: f32, [low, mid, _]: [f32; 3]) -> f32 {
    let air = 4.3 * low + mid + 0.07 * sine(120. * t);
    air * (0.87 + 0.12 * sine(0.25 * t))
}

pub(super) fn page(t: f32, [low, mid, high]: [f32; 3]) -> f32 {
    let fold = (t - 0.56).abs();
    let flutter = 0.61 + 0.21 * sine(t * 8.5) + 0.13 * sine(t * 15.);
    let rustle = (mid + high) * flutter * decay(fold, 7.);
    let tap = (2.7 * low + mid) * decay((t - 0.71).abs(), 38.);
    rustle + tap
}

pub(super) fn notes(notes: &'static [f32], spacing: f32, rate: f32) -> impl Fn(f32) -> f32 {
    move |time| {
        let mut cue = 0.;
        for (i, hz) in notes.iter().enumerate() {
            let t = time - i as f32 * spacing;
            if t >= 0. {
                let tone = sine(t * hz) + 0.25 * sine(2.004 * t * hz);
                cue += tone * (1. - decay(t, 550.)) * decay(t, rate);
            }
        }
        cue
    }
}
