//! Stencil placements used by the offline wear pass.

use crate::{
    pavement::{Grid, Placement},
    track::Track,
};
use glam::{Quat, Vec2, Vec3, vec2, vec3};
use orr_pack::AssetId;

/// Texels per meter for the finest level of each mask.
pub const DENSITY: f32 = 1024.;

/// A road marking with its source stencil and wear coordinates.
pub struct Mark {
    /// Pavement projection underneath this marking.
    pub grid: Grid,
    /// Unique material name in the archive.
    pub name: String,
    /// Center in world space.
    pub center: Vec3,
    /// Heading in radians.
    pub yaw: f32,
    /// Projected half-width and half-length in meters.
    pub half: Vec2,
    /// Material template in the shared manifest.
    pub template: &'static str,
}

/// Lay out the grid, lane stripes and chevrons along a route.
pub fn layout(track: &Track) -> Vec<Mark> {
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

/// Store the same projections used for the wear masks, including their draw order.
pub fn placements(marks: &[Mark]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for mark in marks {
        Placement {
            material: AssetId::from_name(&mark.name),
            center: mark.center,
            yaw: mark.yaw,
            half: mark.half,
        }
        .encode(&mut bytes);
    }
    bytes
}

impl Mark {
    /// The projector's positive Y points up the image, toward local -Z.
    pub fn road_uv(&self, pixel: Vec2) -> Vec2 {
        let local = (pixel + Vec2::splat(0.5)) / DENSITY - self.half;
        let world = self.center + Quat::from_rotation_y(self.yaw) * vec3(local.x, 0., local.y);
        self.grid.uv(world)
    }
}
