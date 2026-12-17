use std::{
    ffi::{CStr, CString},
    fs::File,
    io::{Read, Seek, Write},
    sync::Mutex,
};

use anyhow::{Context, Result, ensure};
use fmod::{
    Channel, InitFlags, Mode, OutputType, Sound, SoundBuilder, SoundFormat, SpeakerMode, System,
    SystemBuilder, TimeUnit,
};
use glam::Vec3;

use crate::{
    course::Course,
    race::{CARS, Race},
};

mod synth;

static LIFETIME: Mutex<()> = Mutex::new(());
const MIXDOWN_FPS: u32 = 60;
const MIXDOWN_SAMPLES: u32 = synth::HZ as u32 / MIXDOWN_FPS;

// FMOD's WAV writer flushes silent DSP buffers on shutdown. Retain just the
// requested PCM samples and update both lengths in its RIFF/WAVEFORMATEX file.
fn trim_mixdown(path: &str, bytes: u32) -> Result<()> {
    let mut file = File::options().read(true).write(true).open(path)?;
    let mut header = [0; 46];
    file.read_exact(&mut header)?;
    ensure!(
        &header[..4] == b"RIFF"
            && &header[8..16] == b"WAVEfmt "
            && header[32..34] == 4_u16.to_le_bytes()
            && &header[38..42] == b"data",
        "Unexpected FMOD WAV format in {path}"
    );
    let len = header.len() as u64 + u64::from(bytes);
    ensure!(
        file.metadata()?.len() >= len,
        "Short FMOD mixdown in {path}"
    );
    header[4..8].copy_from_slice(&u32::try_from(len - 8)?.to_le_bytes());
    header[42..].copy_from_slice(&bytes.to_le_bytes());
    file.rewind()?;
    file.write_all(&header)?;
    file.set_len(len)?;
    Ok(())
}

struct Mixer {
    system: System,
    sounds: Vec<Sound>,
}

impl Mixer {
    fn new(output: Option<&CStr>) -> Result<Self> {
        let _lock = LIFETIME.lock().unwrap();
        // SAFETY: The lifetime mutex serializes FMOD creation and release.
        let mut builder = unsafe { SystemBuilder::new() }?;
        let system = if let Some(path) = output {
            // The non-realtime writer mixes one DSP buffer per update.
            builder
                .output(OutputType::WavWriterNRT)?
                .software_format(synth::HZ, SpeakerMode::Stereo, 0)?
                .dsp_buffer_size(MIXDOWN_SAMPLES, 4)?;
            // SAFETY: WAVWRITER_NRT takes a const char* filename as driver data.
            unsafe {
                builder.build_with_extra_driver_data(
                    96,
                    InitFlags::STREAM_FROM_UPDATE,
                    path.as_ptr().cast_mut().cast(),
                )
            }?
        } else {
            builder.build(96, InitFlags::NORMAL)?
        };
        Ok(Self {
            system,
            sounds: Vec::new(),
        })
    }

    fn load(&mut self, ms: usize, repeat: bool, signal: impl FnMut(f32) -> f32) -> Result<Sound> {
        let pcm = synth::sample(ms, repeat, signal);
        let looping = if repeat {
            Mode::LOOP_NORMAL
        } else {
            Mode::LOOP_OFF
        };
        // SAFETY: A blocking OPEN_MEMORY sample copies the PCM before create_sound returns.
        let builder = unsafe { SoundBuilder::open_memory(&pcm) }
            .with_open_raw(1, synth::HZ, SoundFormat::PCMFloat)
            .with_mode(Mode::CREATE_SAMPLE | Mode::D2 | looping);
        let sound = self.system.create_sound(&builder)?;
        self.sounds.push(sound);
        Ok(sound)
    }

    fn play(&self, sound: Sound, volume: f32, pitch: f32, pan: f32) -> Result<()> {
        let channel = self.system.play_sound(sound, None, true)?;
        mix(channel, volume, pitch, pan)?;
        channel.set_paused(false)?;
        Ok(())
    }

    fn looping(&self, sound: Sound, offset_ms: u32) -> Result<Channel> {
        let channel = self.system.play_sound(sound, None, true)?;
        channel.set_priority(0)?;
        channel.set_position(offset_ms, TimeUnit::MS)?;
        channel.set_volume(0.)?;
        channel.set_paused(false)?;
        Ok(channel)
    }
}

impl Drop for Mixer {
    fn drop(&mut self) {
        for sound in self.sounds.drain(..) {
            if let Err(e) = sound.release() {
                log::error!("FMOD sound release failed ({e})");
            }
        }
        let _lock = LIFETIME.lock().unwrap();
        // SAFETY: This mixer owns the system and releases it once under the lifetime lock.
        if let Err(e) = unsafe { self.system.release() } {
            log::error!("FMOD system release failed ({e})");
        }
    }
}

fn mix(channel: Channel, volume: f32, pitch: f32, pan: f32) -> Result<()> {
    channel.set_volume(volume)?;
    channel.set_pitch(pitch)?;
    channel.set_pan(pan)?;
    Ok(())
}

struct Samples {
    motor: Sound,
    road: Sound,
    spray: Sound,
    slide: Sound,
    ambience: Sound,
    impact: Sound,
    tick: Sound,
    go: Sound,
    lap: Sound,
    finish: Sound,
    detail: Sound,
    distant: Sound,
}

impl Samples {
    fn new(mixer: &mut Mixer, course: Course) -> Result<Self> {
        use synth::{noise, notes};
        let (ambience, detail, distant) = match course {
            Course::Pier07 => (
                mixer.load(8000, true, noise(404, synth::water))?,
                mixer.load(1200, false, noise(165, synth::gull))?,
                mixer.load(3500, false, synth::horn)?,
            ),
            Course::Glasshouse => (
                mixer.load(8000, true, noise(144, synth::fountain))?,
                mixer.load(1100, false, noise(811, synth::drops))?,
                mixer.load(1500, false, noise(293, synth::songbird))?,
            ),
            Course::Groundwork => (
                mixer.load(8000, true, noise(110, synth::diesel))?,
                mixer.load(1450, false, noise(610, synth::steel))?,
                mixer.load(2300, false, noise(995, synth::reverse))?,
            ),
            Course::Frost => (
                mixer.load(8000, true, noise(192, synth::wind))?,
                mixer.load(1600, false, noise(360, synth::sleigh))?,
                mixer.load(3900, false, synth::chimes(392.))?,
            ),
            Course::Supermarket => (
                mixer.load(8000, true, noise(509, synth::chiller))?,
                mixer.load(1200, false, noise(810, synth::cart))?,
                mixer.load(1200, false, synth::scanner)?,
            ),
            Course::Library => (
                mixer.load(8000, true, noise(338, synth::hall))?,
                mixer.load(1100, false, noise(929, synth::page))?,
                mixer.load(3900, false, synth::chimes(224.))?,
            ),
        };
        Ok(Self {
            motor: mixer.load(1000, true, noise(209, synth::motor))?,
            spray: mixer.load(1500, true, noise(631, synth::spray))?,
            road: mixer.load(2000, true, noise(108, synth::road(course)))?,
            slide: mixer.load(1000, true, noise(884, synth::slide(course)))?,
            ambience,
            detail,
            distant,
            impact: mixer.load(390, false, noise(120, synth::shell))?,
            tick: mixer.load(420, false, notes(&[660.], 0., 23.))?,
            go: mixer.load(840, false, notes(&[990., 1320.], 0.07, 10.))?,
            lap: mixer.load(940, false, notes(&[784., 988.], 0.10, 10.))?,
            finish: mixer.load(
                1840,
                false,
                notes(&[523., 659., 784., 988., 1175., 1568.], 0.13, 6.),
            )?,
        })
    }
}

struct Vehicle {
    motor: Channel,
    road: Channel,
    spray: Channel,
    water: f32,
    slide: Channel,
    next_impact: f32,
}

struct Voices {
    cars: Vec<Vehicle>,
    ambience: [Channel; 2],
    next_detail: f32,
    next_distant: f32,
    time: f32,
    lap: u32,
    finished: bool,
}

impl Voices {
    fn start(mixer: &Mixer, samples: &Samples) -> Result<Self> {
        let mut cars = Vec::with_capacity(CARS);
        for i in 0..CARS {
            let offset = 131 * i as u32;
            cars.push(Vehicle {
                motor: mixer.looping(samples.motor, offset)?,
                spray: mixer.looping(samples.spray, offset)?,
                water: 0.,
                road: mixer.looping(samples.road, offset)?,
                slide: mixer.looping(samples.slide, offset)?,
                next_impact: 0.,
            });
        }
        let ambience = [
            mixer.looping(samples.ambience, 0)?,
            mixer.looping(samples.ambience, 2451)?,
        ];
        Ok(Self {
            cars,
            ambience,
            next_detail: 1.6,
            next_distant: 5.,
            time: -4.,
            lap: 1,
            finished: false,
        })
    }
}

pub(crate) struct Audio {
    voices: Voices,
    samples: Samples,
    mixer: Mixer,
}

impl Audio {
    pub(crate) fn new(course: Course) -> Result<Self> {
        Self::from_mixer(course, Mixer::new(None)?)
    }

    pub(crate) fn mixdown(race: &mut Race, path: &str, frames: usize) -> Result<()> {
        let bytes = u32::try_from(frames)?
            .checked_mul(MIXDOWN_SAMPLES * 4)
            .context("Mixdown exceeds the WAV file size limit")?;
        let filename = CString::new(path)?;
        let mixer = Mixer::new(Some(&filename)).with_context(|| format!("Opening {path}"))?;
        let mut audio = Self::from_mixer(race.track.course, mixer)?;
        for _ in 0..frames {
            audio.update(race, false)?;
            race.demo(1. / MIXDOWN_FPS as f32);
        }
        drop(audio);
        trim_mixdown(path, bytes)?;
        log::info!("Saved {path}");
        Ok(())
    }

    fn from_mixer(course: Course, mut mixer: Mixer) -> Result<Self> {
        let samples = Samples::new(&mut mixer, course)?;
        let voices = Voices::start(&mixer, &samples)?;
        mixer.system.get_master_channel_group()?.set_volume(0.71)?;
        Ok(Self {
            mixer,
            samples,
            voices,
        })
    }

    pub(crate) fn update(&mut self, race: &Race, paused: bool) -> Result<()> {
        let master = self.mixer.system.get_master_channel_group()?;
        if race.time < self.voices.time {
            master.stop()?;
            self.voices = Voices::start(&self.mixer, &self.samples)?;
        }
        master.set_paused(paused)?;
        if !paused {
            self.cues(race)?;
            self.drive(race)?;
            self.environment(race)?;
            self.voices.time = race.time;
        }
        self.mixer.system.update()?;
        Ok(())
    }

    fn cues(&mut self, race: &Race) -> Result<()> {
        let player = race.cars[0];
        let v = &mut self.voices;
        if race.time < 0. && race.time.floor() != v.time.floor() {
            self.mixer.play(self.samples.tick, 0.39, 1., 0.)?;
        } else if race.time >= 0. && v.time < 0. {
            self.mixer.play(self.samples.go, 0.46, 1., 0.)?;
        }
        if player.finished.is_some() && !v.finished {
            self.mixer.play(self.samples.finish, 0.49, 1., 0.)?;
        } else if player.lap > v.lap {
            self.mixer.play(self.samples.lap, 0.34, 1., 0.)?;
        }
        v.finished = player.finished.is_some();
        v.lap = player.lap;
        Ok(())
    }

    fn drive(&mut self, race: &Race) -> Result<()> {
        let player = race.cars[0];
        let right = player.rotation * Vec3::X;
        let dt = race.time - self.voices.time;
        let course = race.track.course;
        let resistance = course.profile().rolling;
        for (i, (v, car)) in self.voices.cars.iter_mut().zip(&race.cars).enumerate() {
            let (gain, pan, doppler) = if i == 0 {
                (1., 0., 1.)
            } else {
                let delta = car.pos - player.pos;
                let direction = delta / (delta.length() + 0.22);
                let closing = (player.velocity - car.velocity).dot(direction);
                let attenuation = 0.51 / (1. + delta.length_squared() * 0.23);
                (attenuation, direction.dot(right), 1. + closing / 343.)
            };
            let rpm = car.motor_rpm.abs();
            let speed = car.velocity.with_y(0.).length();
            let rolling = speed / (speed + 3.);
            let load = car.throttle.abs();
            let pitch = (0.20 + rpm * 0.000056) * (1. + i as f32 * 0.018);
            let motor = 0.18 * rpm / (rpm + 8000.) + 0.069 * load;
            let coverage = car.wet.iter().sum::<f32>() * 0.25;
            v.water = coverage.max(v.water * (-18. * dt).exp());
            let road = if car.grounded {
                0.28 * rolling * resistance * (1. - 0.43 * coverage)
            } else {
                0.
            };
            mix(
                v.spray,
                gain * v.water * 0.43 * rolling,
                (0.78 + 0.056 * speed) * doppler,
                pan,
            )?;
            mix(v.motor, gain * motor, pitch * doppler, pan)?;
            let pitch = match course {
                // Joint crossings on hard floors are sampled at 6 m/s.
                Course::Library | Course::Glasshouse | Course::Supermarket => (speed / 6.).max(0.2),
                _ => 0.65 + 0.07 * speed,
            };
            mix(v.road, gain * road, pitch * doppler, pan)?;
            mix(
                v.slide,
                gain * 0.29 * car.skid,
                (0.79 + 0.44 * rolling) * doppler,
                pan,
            )?;
            if car.impact > 0.63 && race.time >= v.next_impact {
                let strength = car.impact / (car.impact + 1.8);
                self.mixer.play(
                    self.samples.impact,
                    0.94 * gain * strength,
                    1.18 - 0.34 * strength,
                    pan,
                )?;
                v.next_impact = race.time + 0.1;
            }
        }
        Ok(())
    }

    fn environment(&mut self, race: &Race) -> Result<()> {
        let player = race.cars[0];
        let right = player.rotation * Vec3::X;
        // Blend bearings so passing between two sources cannot jump across stereo.
        let field = |points: &[(f32, f32)]| {
            let mut near = 0_f32;
            let mut direction = Vec3::ZERO;
            let mut weight = 0.;
            for &(x, z) in points {
                let delta = Vec3::new(x, 2., z) - player.pos;
                let gain = 1. / (1. + delta.length_squared() / 144.);
                near = near.max(gain);
                direction += gain * gain * delta / (2. + delta.length());
                weight += gain * gain;
            }
            (near, direction.dot(right) / weight)
        };
        let (base, boost, detail, distant, (near, pan)) = match race.track.course {
            Course::Pier07 => {
                let distance = 16.4 - player.pos.z;
                let near = 1. / (1. + 0.021 * distance * distance);
                (0.088, 0.23, 1., 0.162, (near, right.z))
            }
            Course::Glasshouse => (
                0.058,
                0.112,
                0.68,
                0.082,
                field(&[
                    (8.4, -13.),
                    (-11., -44.),
                    (14., -64.),
                    (50., -33.),
                    (29., 6.),
                ]),
            ),
            Course::Groundwork => (
                0.066,
                0.126,
                0.86,
                0.054,
                field(&[
                    (-4.72, -9.9),
                    (-25.3, -69.),
                    (39., -84.),
                    (56.3, -63.),
                    (55.55, -10.),
                    (19.7, 8.),
                ]),
            ),
            Course::Frost => (
                0.093,
                0.061,
                0.64,
                0.081,
                field(&[(10., -33.), (37., -54.), (50., 10.)]),
            ),
            Course::Supermarket => (
                0.050,
                0.061,
                0.7,
                0.047,
                field(&[(8., -25.), (44., -57.), (51., 10.)]),
            ),
            Course::Library => (0.035, 0.036, 0.61, 0.066, field(&[(0., -43.42)])),
        };
        let level = base + boost * near;
        let v = &mut self.voices;
        mix(v.ambience[0], level, 0.941, -0.57 + pan * 0.39)?;
        mix(v.ambience[1], level, 1.041, 0.57 + pan * 0.39)?;
        if race.time >= v.next_detail {
            self.mixer.play(
                self.samples.detail,
                detail * (0.078 + 0.073 * near),
                0.94 + 0.11 * near,
                0.74 * pan,
            )?;
            v.next_detail = race.time + 8.9 + 5.6 * near;
        }
        if race.time >= v.next_distant && near > 0.25 {
            self.mixer
                .play(self.samples.distant, distant, 1., 0.67 * pan)?;
            v.next_distant = race.time + 24.;
        }
        Ok(())
    }
}
