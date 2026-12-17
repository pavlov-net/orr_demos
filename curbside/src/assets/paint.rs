use super::Grid;
use crate::race::Track;
use anyhow::{Context, Result, ensure};
use glam::{Quat, Vec2, Vec3, vec2, vec3};
use orr_cook::{AssetSpec, Source};
use std::{
    fs,
    io::{BufReader, BufWriter},
    path::Path,
};

pub(crate) const DENSITY: f32 = 1024.;

pub(crate) struct Mark {
    pub grid: Grid,
    pub name: String,
    pub center: Vec3,
    pub yaw: f32,
    pub half: Vec2,
    pub(super) template: &'static str,
}

pub(crate) fn layout(track: &Track) -> Vec<Mark> {
    let grid = Grid::new(track.course);
    let mut marks = vec![Mark {
        grid,
        name: "grid".into(),
        center: vec3(0., 0., 0.75),
        yaw: 0.,
        half: vec2(1584., 1056.) / DENSITY,
        template: "grid",
    }];
    let count = (track.length / 2.4).floor() as usize;
    for i in 0..count {
        let s = i as f32 * track.length / count as f32;
        let section = track.sample(s);
        if s < 2.
            || track
                .ramps
                .iter()
                .any(|r| r.pos.distance(section.pos) < 1.3)
        {
            continue;
        }
        let inset = section.half_width - 0.264;
        for (side, offset) in [("left", -inset), ("right", inset)] {
            marks.push(Mark {
                grid,
                name: format!("stripe-{i}-{side}"),
                center: section.pos + section.right * offset,
                yaw: section.yaw,
                half: vec2(32., 400.) / DENSITY,
                template: "stripe",
            });
        }
        if (track.sample(s + 1.3).forward - section.forward).length() > 0.2 {
            marks.push(Mark {
                grid,
                name: format!("chevron-{i}"),
                center: section.pos,
                yaw: section.yaw,
                half: vec2(300., 200.) / DENSITY,
                template: "chevron",
            });
        }
    }
    marks
}

struct Gray {
    width: usize,
    height: usize,
    data: Vec<u8>,
}

impl Gray {
    fn read(path: &Path) -> Result<Self> {
        let mut reader = png::Decoder::new(BufReader::new(fs::File::open(path)?)).read_info()?;
        let mut data = vec![0; reader.output_buffer_size().context("map too large")?];
        let info = reader.next_frame(&mut data)?;
        ensure!(
            info.color_type == png::ColorType::Grayscale && info.bit_depth == png::BitDepth::Eight,
            "{} must be an 8-bit grayscale map",
            path.display()
        );
        Ok(Self {
            width: info.width as usize,
            height: info.height as usize,
            data,
        })
    }

    fn sample(&self, uv: Vec2) -> f32 {
        let p = uv * vec2(self.width as f32, self.height as f32) - Vec2::splat(0.5);
        let cell = p.floor().as_ivec2();
        let t = p - p.floor();
        let row = |dy: i32| {
            let y = (cell.y + dy).rem_euclid(self.height as i32) as usize;
            let at = |x: i32| {
                f32::from(self.data[y * self.width + x.rem_euclid(self.width as i32) as usize])
            };
            at(cell.x) * (1. - t.x) + at(cell.x + 1) * t.x
        };
        row(0) * (1. - t.y) + row(1) * t.y
    }
}

impl Mark {
    // The projector's positive Y points up the image, toward local -Z.
    pub(crate) fn road_uv(&self, pixel: Vec2) -> Vec2 {
        let local = (pixel + Vec2::splat(0.5)) / DENSITY - self.half;
        let world = self.center + Quat::from_rotation_y(self.yaw) * vec3(local.x, 0., local.y);
        self.grid.uv(world)
    }

    fn wear(&self, output: &Path, mask: &Gray, depth: &Gray, rough: &Gray) -> Result<()> {
        let size = [mask.width as u32, mask.height as u32];
        ensure!(
            self.half * (2. * DENSITY) == Vec2::new(size[0] as f32, size[1] as f32),
            "unexpected resolution for {}",
            self.name
        );
        let mut pixels = mask.data.clone();
        for (i, alpha) in pixels.iter_mut().enumerate() {
            if *alpha == 0 {
                continue;
            }
            let uv = self.road_uv(vec2((i % mask.width) as f32, (i / mask.width) as f32));
            // Recesses break the film and polished peaks wear through it.
            let du = Vec2::X / depth.width as f32;
            let dv = Vec2::Y / depth.height as f32;
            let average = (depth.sample(uv + du)
                + depth.sample(uv - du)
                + depth.sample(uv + dv)
                + depth.sample(uv - dv))
                * 0.25;
            let z = depth.sample(uv);
            let mm = self.grid.relief * 1000. / 255.;
            let crevice = ((z * mm - 1.57) / 1.10).clamp(0., 1.);
            let peak = ((average - z) * mm / 0.49).clamp(0., 1.);
            let p = Vec2::splat(0.003 / self.grid.tile);
            let polish =
                ((0.5 * (rough.sample(uv + p) + rough.sample(uv - p)) - rough.sample(uv) - 3.)
                    / 23.)
                    .clamp(0., 1.);
            let worn = (0.83 * polish + 0.38 * peak).min(1.);
            *alpha = (f32::from(*alpha) * (1. - crevice) * (1. - worn)).round() as u8;
        }
        let mut enc =
            png::Encoder::new(BufWriter::new(fs::File::create(output)?), size[0], size[1]);
        enc.set_color(png::ColorType::Grayscale);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header()?;
        writer.write_image_data(&pixels)?;
        writer.finish()?;
        Ok(())
    }
}

pub(crate) fn bake(
    assets: &mut Vec<AssetSpec>,
    track: &Track,
    dir: &Path,
    surface: &Path,
    out: &Path,
) -> Result<()> {
    fs::create_dir_all(out)?;
    let depth = Gray::read(&surface.join("depth.png"))?;
    let rough = Gray::read(&surface.join("roughness.png"))?;
    let marks = layout(track);
    // paint.mtlx also contains the other stencil's unmodified material.
    for file in ["grid.png", "stripe.png", "chevron.png"] {
        fs::copy(dir.join(file), out.join(file))?;
    }
    for (name, file) in [
        ("grid", "grid-mask.png"),
        ("stripe", "stripe.png"),
        ("chevron", "chevron.png"),
    ] {
        let index = assets
            .iter()
            .position(|s| s.name == name)
            .context("missing paint asset")?;
        let template = assets.remove(index);
        let Source::MaterialX {
            path,
            material,
            textures,
        } = template.source
        else {
            anyhow::bail!("{name} requires a MaterialX surface");
        };
        let xml = fs::read_to_string(path)?;
        let mask = Gray::read(&dir.join(file))?;
        ensure!(xml.contains(file), "missing mask in {name} material");
        for mark in marks.iter().filter(|m| m.template == name) {
            let image = format!("{}-wear.png", mark.name);
            mark.wear(&out.join(&image), &mask, &depth, &rough)?;
            let path = out.join(format!("{}.mtlx", mark.name));
            fs::write(&path, xml.replace(file, &image))?;
            assets.push(AssetSpec {
                name: mark.name.clone(),
                source: Source::MaterialX {
                    path,
                    material: material.clone(),
                    textures: textures.clone(),
                },
            });
        }
    }
    Ok(())
}
