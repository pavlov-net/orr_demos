use std::collections::BTreeMap;

use anyhow::Result;
use sdl3::{
    EventPump, GamepadSubsystem,
    event::{Event, WindowEvent},
    gamepad::{Axis, Button, Gamepad, GamepadType},
    joystick::JoystickId,
    keyboard::{Mod, Scancode as Key},
    video::{FullscreenType, Window, WindowPos},
};
use sdl3_sys as _;

use crate::race::Input;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Start,
    Select(isize),
    Course(isize),
    Grid,
    Demo,
    Showcase,
    Pause,
    Blur,
    Camera,
    Recover,
    Hud,
    Telemetry,
    Density,
    Quit,
}

pub(crate) struct Platform {
    pub window: Window,
    events: EventPump,
    gamepads: GamepadSubsystem,
    pads: BTreeMap<JoystickId, Gamepad>,
    active: Option<JoystickId>,
}

pub(crate) fn steer(value: i16) -> f32 {
    const CENTER: f32 = 0.03 * i16::MAX as f32;
    let value = f32::from(value);
    if value < -CENTER {
        (value + CENTER) / (-f32::from(i16::MIN) - CENTER)
    } else if value > CENTER {
        (value - CENTER) / (f32::from(i16::MAX) - CENTER)
    } else {
        0.0
    }
}

impl Platform {
    pub(crate) fn new([w, h]: [u32; 2]) -> Result<Self> {
        let sdl = sdl3::init()?;
        let mut window = sdl
            .video()?
            .window("Curbside", w, h)
            .position_centered()
            .resizable()
            .high_pixel_density()
            .build()?;
        // SDL sizes windows in points. macOS backs each with `pixel_density` pixels (2 on Retina),
        // Windows with one. `--size` names pixels, so the window renders as many everywhere.
        let density = window.pixel_density();
        if density > 1.0 {
            window.set_size(
                (w as f32 / density).round() as u32,
                (h as f32 / density).round() as u32,
            )?;
            window.set_position(WindowPos::Centered, WindowPos::Centered);
        }
        Ok(Self {
            window,
            events: sdl.event_pump()?,
            gamepads: sdl.gamepad()?,
            pads: BTreeMap::new(),
            active: None,
        })
    }

    pub(crate) fn poll(&mut self) -> Result<(Input, Vec<Action>)> {
        let mut actions = Vec::new();
        while let Some(event) = self.events.poll_event() {
            match event {
                Event::Quit { .. }
                | Event::Window {
                    win_event: WindowEvent::CloseRequested,
                    ..
                } => actions.push(Action::Quit),
                Event::Window {
                    win_event: WindowEvent::FocusLost,
                    ..
                } => actions.push(Action::Blur),
                Event::KeyDown {
                    scancode: Some(key),
                    keymod,
                    repeat: false,
                    ..
                } => match key {
                    Key::Return | Key::KpEnter => actions.push(Action::Start),
                    Key::LeftBracket => actions.push(Action::Course(-1)),
                    Key::RightBracket => actions.push(Action::Course(1)),
                    Key::F2 => actions.push(Action::Grid),
                    Key::Q => actions.push(Action::Select(-1)),
                    Key::E => actions.push(Action::Select(1)),
                    Key::Tab if !keymod.intersects(Mod::LALTMOD | Mod::RALTMOD) => {
                        actions.push(Action::Demo);
                    }
                    Key::V => actions.push(Action::Showcase),
                    Key::P => actions.push(Action::Pause),
                    Key::C => actions.push(Action::Camera),
                    Key::R => actions.push(Action::Recover),
                    Key::T => actions.push(Action::Telemetry),
                    Key::F6 => actions.push(Action::Density),
                    Key::H => actions.push(Action::Hud),
                    Key::Escape => actions.push(Action::Quit),
                    Key::F11 => self
                        .window
                        .set_fullscreen(self.window.fullscreen_state() == FullscreenType::Off)?,
                    _ => {}
                },
                Event::GamepadAdded { which, .. } => match self.gamepads.open(which) {
                    Ok(pad) => {
                        self.pads.insert(which, pad);
                        self.active.get_or_insert(which);
                    }
                    Err(error) => log::warn!("Could not open gamepad {which}: {error}"),
                },
                Event::GamepadRemoved { which, .. } => {
                    self.pads.remove(&which);
                    if self.active == Some(which) {
                        self.active = self.pads.keys().next().copied();
                    }
                }
                Event::GamepadAxisMotion {
                    which, axis, value, ..
                } => {
                    let driving = match axis {
                        Axis::LeftX => steer(value) != 0.0,
                        Axis::TriggerLeft | Axis::TriggerRight => value > 0,
                        _ => false,
                    };
                    if driving && self.pads.contains_key(&which) {
                        self.active = Some(which);
                    }
                }
                Event::GamepadButtonDown { which, button, .. }
                    if self.window.has_input_focus() && self.pads.contains_key(&which) =>
                {
                    self.active = Some(which);
                    match button {
                        Button::DPadLeft => actions.push(Action::Course(-1)),
                        Button::DPadRight => actions.push(Action::Course(1)),
                        Button::DPadUp => actions.push(Action::Grid),
                        Button::North => actions.push(Action::Recover),
                        Button::West => actions.push(Action::Camera),
                        Button::South => actions.push(Action::Start),
                        Button::LeftShoulder => actions.push(Action::Select(-1)),
                        Button::RightShoulder => actions.push(Action::Select(1)),
                        Button::Start => actions.push(Action::Pause),
                        Button::Back => actions.push(Action::Demo),
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        Ok((self.input(), actions))
    }

    pub(crate) fn playstation(&self) -> bool {
        self.active
            .and_then(|id| self.pads.get(&id))
            .is_some_and(|pad| matches!(pad.r#type(), GamepadType::PS4 | GamepadType::PS5))
    }

    fn input(&self) -> Input {
        if !self.window.has_input_focus() {
            return Input::default();
        }
        let keys = self.events.keyboard_state();
        let down = |key| keys.is_scancode_pressed(key);
        let mut input = Input {
            throttle: f32::from(down(Key::W) || down(Key::Up))
                - f32::from(down(Key::S) || down(Key::Down)),
            steer: f32::from(down(Key::D) || down(Key::Right))
                - f32::from(down(Key::A) || down(Key::Left)),
            drift: down(Key::Space),
        };
        if let Some(pad) = self.active.and_then(|id| self.pads.get(&id)) {
            if input.steer == 0.0 {
                input.steer = steer(pad.axis(Axis::LeftX));
            }
            if input.throttle == 0.0 {
                let trigger = |axis| f32::from(pad.axis(axis)) / f32::from(i16::MAX);
                input.throttle = trigger(Axis::TriggerRight) - trigger(Axis::TriggerLeft);
            }
            input.drift |= pad.button(Button::East);
        }
        input
    }
}
