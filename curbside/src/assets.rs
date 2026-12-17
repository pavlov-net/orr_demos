use crate::{course::Course, race::Track};
mod audit;
pub(crate) mod density;
pub(crate) mod paint;

use anyhow::{Context, Result, ensure};
use orr::pack::{Archive, AssetId, Class, Target};
use std::sync::Arc;
use std::{
    fs,
    path::{Path, PathBuf},
};

pub(crate) const CARS: [&str; 4] = ["Manta07", "Manta24", "Manta58", "Manta90"];
pub(crate) const WHEELS: [&str; 4] = ["LeftTire", "RightTire", "LeftRim", "RightRim"];

pub(crate) fn cache() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/curbside")
}

fn sources(dir: &Path, hasher: &mut blake3::Hasher) -> Result<()> {
    let mut entries = fs::read_dir(dir)?.collect::<std::io::Result<Vec<_>>>()?;
    entries.sort_by_key(fs::DirEntry::file_name);
    for f in entries {
        hasher.update(f.file_name().as_encoded_bytes());
        if f.file_type()?.is_dir() {
            sources(&f.path(), hasher)?;
        } else {
            hasher.update(blake3::hash(&fs::read(f.path())?).as_bytes());
        }
    }
    Ok(())
}

fn checked_route(course: Course, dir: &Path) -> Result<String> {
    let signature = Track::signature(course);
    let layer = if course == Course::Pier07 {
        "Harbor.usda"
    } else {
        "World.usda"
    };
    let stage = fs::read_to_string(dir.join(layer))?;
    let exported = stage
        .lines()
        .nth(1)
        .and_then(|s| s.strip_prefix("# route "));
    ensure!(
        exported == Some(signature.as_str()),
        "{course}: {layer} has route {}, expected {signature}. Re-export the circuit after changing the layout.",
        exported.unwrap_or("<missing>")
    );
    Ok(signature)
}

pub(crate) fn prepare(course: Course, force: bool) -> Result<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets");
    let dir = course.dir(&root);
    let shared = root.join("shared");
    let cache = cache();
    let work = course.dir(&cache);
    fs::create_dir_all(&work)?;
    let mut spec = orr_cook::Manifest::load(&dir.join("course.toml"))?;
    let mut common = orr_cook::Manifest::load(&root.join("curbside.toml"))?;
    let [archive] = spec.archives.as_mut_slice() else {
        anyhow::bail!("expected a single archive for {course}")
    };
    archive.assets.append(&mut common.archives[0].assets);
    let Target::File(path) = archive.output.clone() else {
        unreachable!()
    };
    let signature = checked_route(course, &dir)?;
    let stamp = work.join("sources.hash");
    let mut h = blake3::Hasher::new();
    h.update(include_bytes!("../../Cargo.lock"));
    h.update(signature.as_bytes());
    h.update(&PAVEMENT_SCHEMA.to_le_bytes());
    h.update(include_bytes!("assets/paint.rs"));
    h.update(include_bytes!("race/track.rs"));
    h.update(include_bytes!("assets.rs"));
    h.update(include_bytes!("course.rs"));
    h.update(&fs::read(root.join("curbside.toml"))?);
    sources(&shared, &mut h)?;
    sources(&root.join("vehicles"), &mut h)?;
    sources(&dir, &mut h)?;
    let key = h.finalize().to_hex().to_string();
    if force || !path.exists() || !stamp.exists() || fs::read_to_string(&stamp)? != key {
        let track = Track::new(course);
        log::info!("Cooking {course} and the grid from USD and MaterialX…");
        paint::bake(
            &mut archive.assets,
            &track,
            &shared,
            &dir,
            &work.join("paint"),
        )?;
        let mut bytes = Pavement::pack(&dir)?;
        bytes.extend(signature.as_bytes());
        bytes.extend(course.profile().id.as_bytes());
        archive.assets.push(orr_cook::AssetSpec {
            name: PAVEMENT_NAME.to_string(),
            source: orr_cook::Source::User {
                class: Class::USER_FIRST,
                schema: PAVEMENT_SCHEMA,
                version: u32::from(PAVEMENT_SCHEMA),
                bytes,
            },
        });
        let result = orr_cook::cook(
            &spec,
            &orr_cook::CookOptions {
                cache: Some(cache.join("cook")),
                force,
                ..Default::default()
            },
        )
        .with_context(|| format!("cooking {course}"))?;
        for asset in &result.report.assets {
            if force && asset.name == "pavement" {
                for entry in &asset.entries {
                    if let Some(mesh) = &entry.mesh {
                        let levels = mesh.levels.iter().map(|l| l.triangles).collect::<Vec<_>>();
                        log::info!("{} triangles per detail level {levels:?}", entry.name);
                    }
                }
            }
            for warning in &asset.warnings {
                log::warn!("{}: {warning}", asset.name);
            }
        }
        if force {
            audit::report(&path, &track)?;
        }
        fs::write(stamp, key)?;
        log::info!("Cooked {} in {:.2}s", path.display(), result.report.seconds);
    }
    Ok(path)
}

const PAVEMENT_NAME: &str = "pavement/contact";
const PAVEMENT_SCHEMA: u16 = 3;
const RES: usize = 256;
#[derive(Clone, Copy)]
pub(crate) struct Grid {
    pub tile: f32,
    pub phase: f32,
    relief: f32,
}
impl Grid {
    pub(crate) fn new(course: Course) -> Self {
        let (tile, phase) = if course == Course::Pier07 {
            (6., 16.4)
        } else {
            (3., 0.)
        };
        Self {
            tile,
            phase,
            relief: course.profile().relief,
        }
    }

    pub(crate) fn uv(self, point: glam::Vec3) -> glam::Vec2 {
        glam::vec2(point.x, point.z - self.phase) / self.tile
    }

    pub(crate) fn tiles(self, track: &Track) -> Vec<glam::Vec3> {
        let (left, top, columns, rows) = if track.course == Course::Pier07 {
            (-8, 0, 21, 18)
        } else {
            let (min, max) = track.bounds();
            let lower = self.uv(min).floor().as_ivec2() - glam::IVec2::splat(10);
            let upper = self.uv(max).ceil().as_ivec2() + glam::IVec2::splat(10);
            (lower.x, upper.y, upper.x - lower.x, upper.y - lower.y)
        };
        (0..rows)
            .flat_map(|z| {
                (0..columns).map(move |x| {
                    glam::vec3(
                        (left + x) as f32 * self.tile,
                        0.,
                        self.phase + (top - z) as f32 * self.tile,
                    )
                })
            })
            .collect()
    }
}

#[derive(Clone)]
pub(crate) struct Pavement {
    pub course: Course,
    layers: Arc<[u8]>,
}

impl Pavement {
    fn pack(dir: &Path) -> Result<Vec<u8>> {
        let mut layers = Self::sample_texture(&dir.join("water.png"))?;
        layers.extend(Self::sample_texture(&dir.join("depth.png"))?);
        Ok(layers)
    }

    // One texel spans approximately one tire width.
    fn sample_texture(path: &Path) -> Result<Vec<u8>> {
        let mut input =
            png::Decoder::new(std::io::BufReader::new(fs::File::open(path)?)).read_info()?;
        let mut pixels = vec![
            0;
            input
                .output_buffer_size()
                .context("road texture too large")?
        ];
        let info = input.next_frame(&mut pixels)?;
        let n = info.width as usize;
        ensure!(
            info.width == info.height
                && n.is_multiple_of(RES)
                && info.bit_depth == png::BitDepth::Eight,
            "{} must be square, 8 bit and a multiple of {RES} pixels",
            path.display()
        );
        let channels = match info.color_type {
            png::ColorType::Rgb => 3,
            png::ColorType::Grayscale => 1,
            _ => anyhow::bail!("expected grayscale or RGB road texture"),
        };
        let stride = n / RES;
        let mut sums = vec![0_u64; RES * RES];
        for (i, px) in pixels.chunks_exact(channels).enumerate() {
            let row = i / n / stride;
            let col = i % n / stride;
            sums[row * RES + col] += u64::from(px[0]);
        }
        Ok(sums
            .into_iter()
            .map(|s| (s / (stride * stride) as u64) as u8)
            .collect())
    }

    pub(crate) fn load(path: &Path) -> Result<Self> {
        let archive = Archive::open(path)?;
        let entry = archive.expect(
            AssetId::from_name(PAVEMENT_NAME),
            Class::USER_FIRST,
            PAVEMENT_SCHEMA,
        )?;
        let data = audit::blob(&archive, entry, 0)?;
        let size = RES * RES * 2;
        ensure!(data.len() > size + 64, "missing course identity");
        let (layers, info) = data.split_at(size);
        let course: Course = std::str::from_utf8(&info[64..])?.parse()?;
        ensure!(
            &info[..64] == Track::signature(course).as_bytes(),
            "{course}: stale route in {}. Rebuild with --course {course} --cook.",
            path.display()
        );
        Ok(Self {
            course,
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
            layers: Self::pack(&dir).unwrap().into(),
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
fn exported_routes_match_all_courses() -> Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets");
    for course in Course::ALL {
        checked_route(course, &course.dir(&root))?;
    }
    Ok(())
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
