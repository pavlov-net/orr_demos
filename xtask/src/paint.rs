use anyhow::{Context, Result, ensure};
use curbside_course::paint::{DENSITY, Mark};
use glam::{Vec2, vec2};
use orr_cook::{AssetSpec, Source};
use std::{
    fs,
    io::{BufReader, ErrorKind},
    path::Path,
};

// Preserve the input timestamps that orr_cook uses for unchanged generated sources.
fn write_changed(path: &Path, bytes: &[u8]) -> Result<()> {
    match fs::read(path) {
        Ok(old) if old == bytes => return Ok(()),
        Err(err) if err.kind() != ErrorKind::NotFound => return Err(err.into()),
        _ => {}
    }
    fs::write(path, bytes)?;
    Ok(())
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

fn wear(mark: &Mark, output: &Path, mask: &Gray, depth: &Gray, rough: &Gray) -> Result<()> {
    let size = [mask.width as u32, mask.height as u32];
    ensure!(
        mark.half * (2. * DENSITY) == Vec2::new(size[0] as f32, size[1] as f32),
        "unexpected resolution for {}",
        mark.name
    );
    let mut pixels = mask.data.clone();
    for (i, alpha) in pixels.iter_mut().enumerate() {
        if *alpha == 0 {
            continue;
        }
        let uv = mark.road_uv(vec2((i % mask.width) as f32, (i / mask.width) as f32));
        // Recesses break the film and polished peaks wear through it.
        let du = Vec2::X / depth.width as f32;
        let dv = Vec2::Y / depth.height as f32;
        let average = (depth.sample(uv + du)
            + depth.sample(uv - du)
            + depth.sample(uv + dv)
            + depth.sample(uv - dv))
            * 0.25;
        let z = depth.sample(uv);
        let mm = mark.grid.relief * 1000. / 255.;
        let crevice = ((z * mm - 1.57) / 1.10).clamp(0., 1.);
        let peak = ((average - z) * mm / 0.49).clamp(0., 1.);
        let p = Vec2::splat(0.003 / mark.grid.tile);
        let polish =
            ((0.5 * (rough.sample(uv + p) + rough.sample(uv - p)) - rough.sample(uv) - 3.) / 23.)
                .clamp(0., 1.);
        let worn = (0.83 * polish + 0.38 * peak).min(1.);
        *alpha = (f32::from(*alpha) * (1. - crevice) * (1. - worn)).round() as u8;
    }
    let mut bytes = Vec::new();
    let mut enc = png::Encoder::new(&mut bytes, size[0], size[1]);
    enc.set_color(png::ColorType::Grayscale);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header()?;
    writer.write_image_data(&pixels)?;
    writer.finish()?;
    write_changed(output, &bytes)
}

pub(crate) fn bake(
    assets: &mut Vec<AssetSpec>,
    marks: &[Mark],
    dir: &Path,
    surface: &Path,
    out: &Path,
) -> Result<()> {
    fs::create_dir_all(out)?;
    let depth = Gray::read(&surface.join("depth.png"))?;
    let rough = Gray::read(&surface.join("roughness.png"))?;
    // paint.mtlx also contains the other stencil's unmodified material.
    for file in ["grid.png", "stripe.png", "chevron.png"] {
        write_changed(&out.join(file), &fs::read(dir.join(file))?)?;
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
            wear(mark, &out.join(&image), &mask, &depth, &rough)?;
            let path = out.join(format!("{}.mtlx", mark.name));
            write_changed(&path, xml.replace(file, &image).as_bytes())?;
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
