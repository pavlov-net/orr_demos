use crate::course::Course;
use anyhow::Result;
use curbside_course::{
    pack::{CONTACT, PAINT, decode_contact},
    pavement::{Placement, RES},
};
use orr::pack::Archive;
use std::sync::Arc;
#[cfg(test)]
use std::{fs, path::Path};

pub(crate) mod density;
#[cfg(test)]
pub(crate) use curbside_course::paint;
pub(crate) use curbside_course::{CARS, pack::blob, pavement::Grid};

pub(crate) const WHEELS: [&str; 4] = ["LeftTire", "RightTire", "LeftRim", "RightRim"];

#[derive(Clone)]
pub(crate) struct Pavement {
    pub course: Course,
    layers: Arc<[u8]>,
    pub paint: Arc<[Placement]>,
}

impl Pavement {
    pub(crate) fn load(archive: &Archive) -> Result<Self> {
        let contact = CONTACT.read(archive)?;
        let (course, layers) = decode_contact(&contact)?;
        Ok(Self {
            course,
            paint: Placement::decode(&PAINT.read(archive)?)?.into(),
            layers: layers.into(),
        })
    }

    #[cfg(test)]
    pub(crate) fn uniform(value: u8) -> Self {
        let mut layers = vec![value; RES * RES];
        layers.resize(2 * RES * RES, 77);
        Self {
            course: Default::default(),
            layers: layers.into(),
            paint: Arc::default(),
        }
    }

    #[cfg(test)]
    pub(crate) fn split() -> Self {
        let mut layers = vec![0; RES * RES];
        for row in layers.as_chunks_mut::<RES>().0 {
            row[..RES / 2].fill(255);
        }
        layers.resize(2 * RES * RES, 77);
        Self {
            course: Default::default(),
            layers: layers.into(),
            paint: Arc::default(),
        }
    }

    #[cfg(test)]
    pub(crate) fn source() -> Self {
        Self::for_course(Course::Pier07)
    }

    #[cfg(test)]
    pub(crate) fn for_course(course: Course) -> Self {
        let dir = course.dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("assets"));
        Self {
            course,
            layers: curbside_course::pavement::contact_maps(&dir)
                .unwrap()
                .into(),
            paint: Arc::default(),
        }
    }

    pub(crate) fn sample(&self, point: glam::Vec3) -> (f32, f32) {
        // USD v points toward -Z. The decoded image starts on the opposite edge.
        let p = Grid::new(self.course).uv(point) * RES as f32 - glam::Vec2::splat(0.5);
        let cell = p.floor().as_ivec2();
        let f = p - p.floor();
        let read = |dx, dz| {
            let wrap = |i: i32| i.rem_euclid(RES as i32) as usize;
            let i = wrap(cell.y + dz) * RES + wrap(cell.x + dx);
            glam::vec2(
                f32::from(self.layers[i]),
                f32::from(self.layers[i + RES * RES]),
            )
        };
        let row = |z| read(0, z).lerp(read(1, z), f.x);
        let layer = row(0).lerp(row(1), f.y) / 255.;
        let profile = self.course.profile();
        (layer.x, profile.crest - layer.y * profile.relief)
    }
}

#[test]
fn usd_displacement_matches_tire_contact() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets");
    for course in Course::ALL {
        let layer = if course == Course::Pier07 {
            "pier.usda"
        } else {
            "Floor.usda"
        };
        let stage = fs::read_to_string(course.dir(&root).join(layer)).unwrap();
        let red = |field: &str| {
            stage
                .lines()
                .find(|line| line.contains(field))
                .unwrap()
                .split_once('(')
                .unwrap()
                .1
                .split_once(',')
                .unwrap()
                .0
                .trim()
                .parse::<f32>()
                .unwrap()
        };
        let profile = course.profile();
        assert_eq!(red("inputs:scale"), -profile.relief, "{course}");
        assert_eq!(red("inputs:bias"), profile.crest, "{course}");
    }
}
