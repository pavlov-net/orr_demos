use crate::course::Course;
use anyhow::{Result, bail};
use std::{
    io::{self, BufRead, Write},
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::{Duration, Instant},
};

enum Phase {
    Warming(u8),
    Ready,
    Running(Instant),
    Holding,
}

pub(crate) enum Step {
    Stay,
    Load(Course),
    Exit,
}

pub(crate) struct Tour {
    first: Course,
    duration: Duration,
    phase: Phase,
    commands: Option<Receiver<io::Result<String>>>,
}

impl Tour {
    pub(crate) fn new(first: Course, seconds: u32, sync: bool) -> Self {
        let commands = sync.then(|| {
            let (tx, rx) = mpsc::channel();
            thread::spawn(move || {
                for line in io::stdin().lock().lines() {
                    if tx.send(line).is_err() {
                        break;
                    }
                }
            });
            rx
        });
        Self {
            first,
            duration: Duration::from_secs(u64::from(seconds)),
            phase: Phase::Warming(0),
            commands,
        }
    }

    pub(crate) fn running(&self) -> bool {
        matches!(self.phase, Phase::Running(_))
    }

    pub(crate) fn cancel(&self, course: Course) -> Result<()> {
        self.signal("cancel", course)
    }

    fn signal(&self, event: &str, course: Course) -> Result<()> {
        if self.commands.is_some() {
            let mut out = io::stdout().lock();
            writeln!(out, "tour {event} {course} {}", course.profile().name)?;
            out.flush()?;
        }
        Ok(())
    }

    pub(crate) fn frame(&mut self, course: Course, now: Instant) -> Result<Step> {
        let command = match self.commands.as_ref().map(Receiver::try_recv) {
            Some(Ok(line)) => Some(line?),
            Some(Err(TryRecvError::Disconnected)) => return Ok(Step::Exit),
            _ => None,
        };
        let next = course.offset(1);
        let last = next == self.first;
        match (&mut self.phase, command.as_deref()) {
            (_, Some("abort")) => return Ok(Step::Exit),
            (Phase::Warming(frames), None) => {
                // Let exposure and reconstruction settle on the static opening shot.
                *frames += 1;
                if *frames == 24 {
                    self.signal("ready", course)?;
                    self.phase = Phase::Ready;
                }
            }
            (Phase::Running(start), None) if now.duration_since(*start) >= self.duration => {
                self.signal(if last { "done" } else { "pause" }, course)?;
                self.phase = Phase::Holding;
            }
            (Phase::Ready, Some("go")) | (Phase::Holding, Some("next")) => {}
            (_, Some(value)) => bail!("Unexpected tour command {value}"),
            _ => return Ok(Step::Stay),
        }
        if self.commands.is_none() || command.is_some() {
            match self.phase {
                Phase::Ready => {
                    log::info!("Showcase   {course}   {} s", self.duration.as_secs());
                    self.phase = Phase::Running(now);
                }
                Phase::Holding => {
                    self.phase = Phase::Warming(0);
                    return Ok(if last { Step::Exit } else { Step::Load(next) });
                }
                _ => {}
            }
        }
        Ok(Step::Stay)
    }
}
