use std::{collections::BTreeMap, path::Path};

use super::paint;
use crate::race::{Track, marks};
use anyhow::{Context, Result, ensure};
use glam::{DMat2, DVec2, DVec3};
use orr::pack::{
    Archive, AssetId, Class, Entry,
    material::{Material, slot},
    mesh::{self, MeshHeader, MeshInfo, PageView},
    model::ModelInfo,
    texture::TextureInfo,
};

pub(super) fn blob(pack: &Archive, entry: &Entry, index: usize) -> Result<Vec<u8>> {
    let b = pack.blobs(entry).get(index).context("missing asset blob")?;
    let mut data = vec![0; b.raw_len as usize];
    pack.read(b, &mut data)?;
    Ok(data)
}

#[derive(Default)]
struct Coverage {
    surface: f64,
    mapped: f64,
    texels: f64,
    stretched: f64,
    samples: Vec<(f64, f64)>,
}

impl Coverage {
    fn triangle(
        &mut self,
        [a, b, c]: [DVec3; 3],
        maps: &[(usize, DMat2)],
        uv: impl Fn(usize) -> [DVec2; 3],
    ) {
        let (x, y) = (b - a, c - a);
        let twice = x.cross(y).length();
        let area = 0.5 * twice;
        self.surface += area;
        if maps.is_empty() || area == 0. {
            return;
        }
        // Measure each map in an orthonormal basis of the triangle. Count the
        // surface once, with the finest map that contributes detail there.
        let mut best = 0.;
        let mut stretched = true;
        let length = x.length();
        for &(set, transform) in maps {
            let [a, b, c] = uv(set);
            let dx = transform * (b - a) / length;
            let dy = (transform * (c - a) * length - dx * x.dot(y)) / twice;
            let density = dx.perp_dot(dy).abs();
            if density > best {
                best = density;
                // Squared Frobenius norm / determinant = axis ratio + its reciprocal.
                stretched = dx.length_squared() + dy.length_squared() > 2.5 * density;
            }
        }
        self.mapped += area;
        self.texels += best * area;
        self.samples.push((best.sqrt(), area));
        if stretched {
            self.stretched += area;
        }
    }

    fn print(mut self, label: &str) {
        self.samples.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        let percentile = |q: f64| {
            let mut remaining = q * self.mapped;
            for &(density, area) in &self.samples {
                remaining -= area;
                if remaining <= 0. {
                    return density;
                }
            }
            unreachable!()
        };
        log::info!(
            "  {label:<14} {:>7.0}   {:>5.0}–{:<5.0}    {:>5.1}%    {:>5.1}%",
            (self.texels / self.mapped).sqrt(),
            percentile(0.1),
            percentile(0.9),
            self.mapped / self.surface * 100.,
            self.stretched / self.mapped * 100.
        );
    }
}

fn decals(pack: &Archive, track: &Track) -> Result<()> {
    let list = paint::layout(track);
    let mut counts = BTreeMap::new();
    let stamps = list
        .iter()
        .map(|m| (m.template, m.name.as_str(), m.half * 2.))
        .chain([
            ("rubber", "rubber", glam::vec2(marks::WIDTH, marks::LENGTH)),
            (
                "wet-track",
                "wet-track",
                glam::vec2(marks::TREAD_WIDTH, marks::TREAD_LENGTH),
            ),
            (
                "snow-track",
                "snow-track",
                glam::vec2(marks::TREAD_WIDTH, marks::TREAD_LENGTH),
            ),
        ]);
    for (kind, name, size) in stamps {
        let entry = pack
            .find(AssetId::from_name(name))
            .context("missing road paint")?;
        let material = Material::from_bytes(&blob(pack, entry, 0)?)?;
        for slot in [slot::OPACITY, slot::BASE_COLOR, slot::NORMAL] {
            let id = material.textures[slot].texture;
            if id == AssetId::NONE && slot != slot::OPACITY {
                continue;
            }
            let texture = pack.find(id).context("missing stencil texture")?;
            let h = TextureInfo::parse(&blob(pack, texture, 0)?)?.header;
            let pixels = glam::vec2(h.width as f32, h.height as f32);
            let [a, b, _, d, e, _] = material.uv_transforms[slot];
            let x = pixels * glam::vec2(1. + a, d) / size.x;
            let y = pixels * glam::vec2(b, 1. + e) / size.y;
            ensure!(
                (x.length() - paint::DENSITY).abs() < 0.5
                    && (y.length() - paint::DENSITY).abs() < 0.5
                    && x.dot(y).abs() < 0.5 * paint::DENSITY,
                "distorted decal {name}, measured {x} and {y} texels/m"
            );
        }
        *counts.entry(kind).or_insert(0) += 1;
    }
    log::info!(
        "  Decal masks at {} texels/m   {}",
        paint::DENSITY,
        counts
            .iter()
            .map(|(name, n)| format!("{name} ×{n}"))
            .collect::<Vec<_>>()
            .join(", ")
    );
    Ok(())
}

pub(super) fn report(path: &Path, track: &Track) -> Result<()> {
    let pack = Archive::open(path)?;
    let mut groups = BTreeMap::<&str, Coverage>::new();
    let find = |id| pack.find(id).with_context(|| format!("missing asset {id}"));
    for entry in pack
        .entries()
        .iter()
        .filter(|e| e.class == Class::Model as u16)
    {
        let name = pack.name(entry);
        let model = ModelInfo::parse(&blob(&pack, entry, 0)?)?;
        if model.header.mesh == AssetId::NONE {
            continue;
        }
        let mesh = find(model.header.mesh)?;
        let info = MeshInfo::parse(&blob(&pack, mesh, 0)?)?;
        let mut sections = Vec::new();
        for section in &info.sections {
            let id = if name == "pavement" || name == "summit" {
                AssetId::from_name("surface")
            } else {
                *model
                    .materials
                    .get(section.material_slot as usize)
                    .context("missing section material")?
            };
            let source = find(id)?;
            let group = match name {
                "environment" => pack.name(source).split("%2F").nth(2).unwrap_or(name),
                n if super::CARS.contains(&n) => "Manta bodies",
                "LeftTire" | "RightTire" => "Tires",
                "LeftRim" | "RightRim" => "Rims",
                _ => name,
            };
            let material = Material::from_bytes(&blob(&pack, source, 0)?)?;
            let mut maps = Vec::new();
            for (binding, matrix) in material.textures.iter().zip(material.uv_transforms) {
                if binding.texture == AssetId::NONE {
                    continue;
                }
                let texture = find(binding.texture)?;
                let h = TextureInfo::parse(&blob(&pack, texture, 0)?)?.header;
                let scale = DVec2::new(h.width.into(), h.height.into());
                let [a, b, _, d, e, _] = matrix.map(f64::from);
                let transform =
                    DMat2::from_cols(scale * DVec2::new(a + 1., d), scale * DVec2::new(b, e + 1.));
                let set = usize::from(binding.uv_set);
                ensure!(
                    set == 0 || (set == 1 && info.header.attributes & MeshHeader::UV1 != 0),
                    "missing UV set {set} in {name}"
                );
                if !maps.contains(&(set, transform)) {
                    maps.push((set, transform));
                }
            }
            sections.push((group, maps));
        }
        let mut first = 0;
        for page in &info.pages {
            let mut bytes = vec![0; page.resident_len as usize];
            mesh::decode_page(&blob(&pack, mesh, page.blob as usize)?, &mut bytes)?;
            let view = PageView::new(&bytes, &info.header)?;
            for i in 0..view.cluster_count() {
                let c = view.cluster(i);
                let finest = match info.levels.first() {
                    Some(level) => {
                        let span = level.clusters;
                        (span.first..span.first + span.count).contains(&(first + i))
                    }
                    None => mesh::in_cut(
                        c.self_error,
                        c.parent_error,
                        c.flags,
                        0.,
                        info.header.merge_error,
                    ),
                };
                if !finest {
                    continue;
                }
                let (label, maps) = sections
                    .get(c.section as usize)
                    .context("missing mesh section")?;
                let coverage = groups.entry(*label).or_default();
                for t in 0..u32::from(c.tri_count) {
                    let tri = view.triangle(&c, t).map(u32::from);
                    let points =
                        tri.map(|v| DVec3::from_array(view.position(&c, v).map(f64::from)));
                    coverage.triangle(points, maps, |set| {
                        tri.map(|v| DVec2::from_array(view.uv(&c, v, set).map(f64::from)))
                    });
                }
            }
            first += view.cluster_count();
        }
    }
    log::info!("Finest texture per triangle, weighted by surface area");
    log::info!("  Asset          texels/m     P10–P90      mapped   UV >2:1");
    let mut flat = Vec::new();
    for (label, coverage) in groups {
        if coverage.mapped == 0. {
            flat.push(label);
        } else {
            coverage.print(label);
        }
    }
    if !flat.is_empty() {
        log::info!("  Untextured    {}", flat.join(", "));
    }
    decals(&pack, track)
}
