//! Circuit layout and the gameplay data stored in each Curbside archive.

pub mod pack;
#[cfg(feature = "bake")]
pub mod paint;
pub mod pavement;
pub mod track;

/// Widths and lengths of tire decals in meters.
pub mod marks {
    /// Width of a dry skid.
    pub const WIDTH: f32 = 28. / 1024.;
    /// Length of a dry skid.
    pub const LENGTH: f32 = 112. / 1024.;
    /// Width of a tire print.
    pub const TREAD_WIDTH: f32 = 32. / 1024.;
    /// Length of a tire print.
    pub const TREAD_LENGTH: f32 = 448. / 1024.;
}

/// Vehicle models in starting grid order.
pub const CARS: [&str; 4] = ["Manta07", "Manta24", "Manta58", "Manta90"];

use anyhow::{Context, Result};
use std::{fmt, str::FromStr};

/// A race venue, identified by the stem of its cooked archive.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Course {
    /// Night market on the waterfront.
    #[default]
    Pier07,
    /// Greenhouse.
    Glasshouse,
    /// Supermarket after hours.
    Supermarket,
    /// Construction site.
    Groundwork,
    /// Snow village.
    Frost,
    /// Library.
    Library,
}

/// Environment and handling settings shared by the race and the cooker.
pub struct Profile {
    /// Archive stem and command-line identifier.
    pub id: &'static str,
    /// District on the starting grid.
    pub district: &'static str,
    /// Display name.
    pub name: &'static str,
    route: &'static str,
    /// Sun elevation in degrees.
    pub sun: f32,
    /// Height fog density.
    pub fog: f32,
    /// Grip multiplier.
    pub grip: f32,
    /// Rolling resistance multiplier.
    pub rolling: f32,
    /// Full height range of the displacement map in meters.
    pub relief: f32,
    /// Surface elevation at a depth of zero, in meters.
    pub crest: f32,
}

impl Course {
    /// Order in the course selector and tour.
    pub const ALL: [Self; 6] = [
        Self::Pier07,
        Self::Glasshouse,
        Self::Supermarket,
        Self::Groundwork,
        Self::Frost,
        Self::Library,
    ];

    /// Moves through the course selector with wraparound.
    pub fn offset(self, step: isize) -> Self {
        let index = Self::ALL.iter().position(|&c| c == self).unwrap();
        Self::ALL[(index as isize + step).rem_euclid(Self::ALL.len() as isize) as usize]
    }

    /// The settings of this course.
    pub fn profile(self) -> Profile {
        macro_rules! profile {
            ($id:literal, $district:literal, $name:literal, $sun:expr, $fog:expr, $grip:expr, $rolling:expr, $relief:expr, $crest:expr) => {
                Profile {
                    id: $id,
                    district: $district,
                    name: $name,
                    route: include_str!(concat!("../../assets/courses/", $id, "/route.txt")),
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

    #[cfg(feature = "bake")]
    /// The course folder under the source or working directory.
    pub fn dir(self, root: &std::path::Path) -> std::path::PathBuf {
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
                let ids = Self::ALL.map(|c| c.profile().id).join(", ");
                format!("Unknown course {s}. Choose from {ids}.")
            })
    }
}

impl fmt::Display for Course {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(self.profile().id)
    }
}
