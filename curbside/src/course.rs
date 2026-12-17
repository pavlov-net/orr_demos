use anyhow::{Context, Result};
use std::{
    fmt,
    path::{Path, PathBuf},
    str::FromStr,
};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum Course {
    #[default]
    Pier07,
    Glasshouse,
    Supermarket,
    Groundwork,
    Frost,
    Library,
}

pub(crate) struct Profile {
    pub id: &'static str,
    pub district: &'static str,
    pub name: &'static str,
    pub route: &'static str,
    pub sun: f32,
    pub fog: f32,
    pub grip: f32,
    pub rolling: f32,
    pub relief: f32,
    pub crest: f32,
}

impl Course {
    pub(crate) const ALL: [Self; 6] = [
        Self::Pier07,
        Self::Glasshouse,
        Self::Supermarket,
        Self::Groundwork,
        Self::Frost,
        Self::Library,
    ];

    pub(crate) fn offset(self, step: isize) -> Self {
        let index = Self::ALL.iter().position(|&c| c == self).unwrap();
        Self::ALL[(index as isize + step).rem_euclid(Self::ALL.len() as isize) as usize]
    }

    pub(crate) fn profile(self) -> Profile {
        macro_rules! profile {
            ($id:literal, $district:literal, $name:literal, $sun:expr, $fog:expr, $grip:expr, $rolling:expr, $relief:expr, $crest:expr) => {
                Profile {
                    id: $id,
                    district: $district,
                    name: $name,
                    route: include_str!(concat!("../assets/courses/", $id, "/route.txt")),
                    sun: $sun,
                    fog: $fog,
                    grip: $grip,
                    rolling: $rolling,
                    relief: $relief,
                    crest: $crest,
                }
            };
        }
        match self {
            Self::Pier07 => profile!(
                "pier07",
                "PIER 07",
                "NIGHT MARKET",
                -2.,
                0.006,
                1.,
                1.,
                0.005,
                0.0015
            ),
            Self::Glasshouse => profile!(
                "glasshouse",
                "FERN 01",
                "GLASSHOUSE",
                42.,
                0.010,
                1.,
                0.93,
                0.003,
                0.001
            ),
            Self::Supermarket => profile!(
                "supermarket",
                "AISLE 24",
                "AFTER HOURS",
                -3.,
                0.0015,
                0.96,
                0.75,
                0.001,
                0.0004
            ),
            Self::Groundwork => profile!(
                "groundwork",
                "SITE 08",
                "GROUNDWORK",
                18.,
                0.009,
                0.89,
                1.36,
                0.006,
                0.0025
            ),
            Self::Frost => profile!(
                "frost",
                "PINE ST",
                "FIRST FROST",
                8.,
                0.007,
                0.82,
                1.15,
                0.004,
                0.0018
            ),
            Self::Library => profile!(
                "library",
                "ATLAS",
                "GRAND LIBRARY",
                31.,
                0.004,
                0.98,
                0.82,
                0.0015,
                0.0006
            ),
        }
    }

    pub(crate) fn dir(self, root: &Path) -> PathBuf {
        root.join("courses").join(self.profile().id)
    }
}

impl FromStr for Course {
    type Err = anyhow::Error;
    fn from_str(s: &str) -> Result<Self> {
        Self::ALL
            .into_iter()
            .find(|c| c.profile().id == s)
            .with_context(|| {
                format!("Unknown course {s}. Use --list-courses for available courses.")
            })
    }
}

impl fmt::Display for Course {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(self.profile().id)
    }
}
