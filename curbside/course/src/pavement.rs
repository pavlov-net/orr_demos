//! Pavement tile coordinates and the user entries in a cooked archive.

use crate::{Course, track::Track};
use anyhow::{Result, ensure};
use glam::{Vec2, Vec3};
use orr_pack::AssetId;

#[cfg(feature = "bake")]
use {
    anyhow::Context,
    std::{fs, path::Path},
};

/// Contact samples along each side of a tile.
pub const RES: usize = 256;
/// Coordinates shared by road rendering, paint baking and tire contact.
#[derive(Clone, Copy)]
pub struct Grid {
    /// Tile side in meters.
    pub tile: f32,
    /// Z coordinate of the tile origin.
    pub phase: f32,
    /// Peak-to-valley height of the surface in meters.
    pub relief: f32,
}
impl Grid {
    /// Tile size and alignment of the authored surface.
    pub fn new(course: Course) -> Self {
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

    /// Unwrapped image coordinates at a world position.
    pub fn uv(self, point: Vec3) -> Vec2 {
        glam::vec2(point.x, point.z - self.phase) / self.tile
    }

    /// Origins for the pavement instances covering a route.
    pub fn tiles(self, track: &Track) -> Vec<Vec3> {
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

/// One static road marking with its baked material.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    /// Worn material in the same archive.
    pub material: AssetId,
    /// Center of the decal projection in world space.
    pub center: Vec3,
    /// Heading in radians.
    pub yaw: f32,
    /// Projected half-width and half-length in meters.
    pub half: Vec2,
}

impl Placement {
    /// Decode the material id and six little-endian floats per placement.
    pub fn decode(bytes: &[u8]) -> Result<Vec<Self>> {
        let (records, tail) = bytes.as_chunks::<40>();
        ensure!(tail.is_empty(), "incomplete pavement paint record");
        Ok(records
            .iter()
            .map(|record| {
                let (id, floats) = record.split_first_chunk::<16>().unwrap();
                let values = floats.as_chunks::<4>().0;
                let [x, y, z, yaw, width, length] =
                    std::array::from_fn(|i| f32::from_le_bytes(values[i]));
                Self {
                    material: AssetId(*id),
                    center: Vec3::new(x, y, z),
                    yaw,
                    half: Vec2::new(width, length),
                }
            })
            .collect())
    }

    /// Append one placement to the cooked road paint entry.
    #[cfg(feature = "bake")]
    pub(crate) fn encode(self, bytes: &mut Vec<u8>) {
        bytes.extend(self.material.0);
        for value in [
            self.center.x,
            self.center.y,
            self.center.z,
            self.yaw,
            self.half.x,
            self.half.y,
        ] {
            bytes.extend(value.to_le_bytes());
        }
    }
}

/// Downsample the water and depth maps for tire contact.
#[cfg(feature = "bake")]
pub fn contact_maps(dir: &Path) -> Result<Vec<u8>> {
    let mut layers = sample_texture(&dir.join("water.png"))?;
    layers.extend(sample_texture(&dir.join("depth.png"))?);
    Ok(layers)
}

// One texel spans approximately one tire width.
#[cfg(feature = "bake")]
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
