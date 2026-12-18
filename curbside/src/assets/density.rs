use super::blob;
use anyhow::{Context, Result};
use orr::{
    Renderer,
    gpu::Device,
    pack::{
        Archive, AssetId, Class,
        material::{Material, slot},
        texture::{TextureHeader, TextureInfo},
    },
    scene::{BoundTexture, MaterialGpu, MaterialId, MaterialWriter, MountId, binding_sampler},
};
use std::collections::HashMap;

fn header(pack: &Archive, id: AssetId) -> Result<TextureHeader> {
    let entry = pack.find(id).context("missing density texture")?;
    Ok(TextureInfo::parse(&blob(pack, entry, 0)?)?.header)
}

struct Pair {
    id: MaterialId,
    surface: MaterialGpu,
    checks: MaterialGpu,
}

pub(crate) struct Checker(Vec<Pair>);

impl Checker {
    pub(crate) fn load(
        pack: &Archive,
        renderer: &Renderer,
        device: &Device,
        mount: MountId,
    ) -> Result<Self> {
        let checker = AssetId::from_name("density");
        let tile = header(pack, checker)?;
        let texture = renderer.texture(mount, checker)?;
        let mut headers = HashMap::new();
        let mut pairs = Vec::new();
        for entry in pack
            .entries()
            .iter()
            .filter(|e| e.class == Class::Material as u16)
        {
            let m = Material::from_bytes(&blob(pack, entry, 0)?)?;
            let mut bound = [BoundTexture::NONE; slot::COUNT];
            let mut finest = None;
            let mut max_area = 0.;
            for (slot, binding) in m.textures.iter().enumerate() {
                if binding.texture == AssetId::NONE {
                    continue;
                }
                let t = if let Some(&t) = headers.get(&binding.texture) {
                    t
                } else {
                    let t = header(pack, binding.texture)?;
                    headers.insert(binding.texture, t);
                    t
                };
                bound[slot] = BoundTexture {
                    index: renderer.texture(mount, binding.texture)?,
                    primaries: t.primaries,
                    sampler: device.sampler(&binding_sampler(binding))?,
                    ..BoundTexture::NONE
                };
                let [a, b, _, d, e, _] = m.uv_transforms[slot];
                let area = ((1. + a) * (1. + e) - b * d).abs() * t.width as f32 * t.height as f32;
                if area > max_area {
                    max_area = area;
                    finest = Some((slot, t));
                }
            }
            let Some((index, t)) = finest else { continue };
            let mut test = Material {
                double_sided: m.double_sided,
                geometry_opacity: m.geometry_opacity,
                base_color: if bound[slot::OPACITY] != BoundTexture::NONE {
                    [1., 0.42, 0.052]
                } else {
                    [0.23, 0.82, 0.96]
                },
                specular_weight: 0.,
                ..Default::default()
            };
            let mut maps = [BoundTexture::NONE; slot::COUNT];
            // Keep the projected stencil visible and exchange only its pigment.
            test.textures[slot::OPACITY] = m.textures[slot::OPACITY];
            test.uv_transforms[slot::OPACITY] = m.uv_transforms[slot::OPACITY];
            maps[slot::OPACITY] = bound[slot::OPACITY];
            let color = &mut test.textures[slot::BASE_COLOR];
            color.texture = checker;
            color.uv_set = m.textures[index].uv_set;
            maps[slot::BASE_COLOR] = BoundTexture {
                index: texture,
                sampler: device.sampler(&binding_sampler(color))?,
                primaries: tile.primaries,
                ..BoundTexture::NONE
            };
            let x = t.width as f32 / tile.width as f32;
            let y = t.height as f32 / tile.height as f32;
            let [a, b, c, d, e, f] = m.uv_transforms[index];
            test.uv_transforms[slot::BASE_COLOR] = [
                x * (1. + a) - 1.,
                x * b,
                x * c,
                y * d,
                y * (1. + e) - 1.,
                y * f,
            ];
            pairs.push(Pair {
                id: renderer.material(mount, entry.id)?,
                surface: MaterialGpu::new(&m, &bound),
                checks: MaterialGpu::new(&test, &maps),
            });
        }
        Ok(Self(pairs))
    }

    pub(crate) fn apply(&self, mut materials: MaterialWriter<'_>, enabled: bool) -> Result<()> {
        for p in &self.0 {
            materials.update(p.id, if enabled { &p.checks } else { &p.surface })?;
        }
        Ok(())
    }
}
