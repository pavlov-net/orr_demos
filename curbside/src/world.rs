use crate::{
    assets,
    gpu::Engine,
    race::{CARS, Car, Race, WHEELS, marks},
};
use anyhow::{Result, bail};
use glam::{Affine3, DVec3, Quat, Vec3, vec3};
use orr::{
    FrameDesc, SceneWriter,
    lighting::SceneLightingSettings,
    pack::AssetId,
    scene::{
        Decal, DecalChannels, DecalId, FrameTime, GroupKind, GroupWriter, InstanceFlags,
        InstanceRange, InstancesDesc, Light, LightId, LoadState, MaterialId, MountId, PackSource,
        PartitionRef, SceneDesc, SceneId, Shaping, TransformGroupDesc, TransformGroupId,
    },
};
use orr_atmosphere::{Atmosphere, AtmosphereState, HeightFog, presets::solar_disc};
use std::{path::PathBuf, time::Duration};

const FLAGS: InstanceFlags = InstanceFlags(InstanceFlags::RASTER.0 | InstanceFlags::RAY.0);
const MOVING: u32 = (CARS * (1 + assets::WHEELS.len() * 2)) as u32;

pub(crate) struct World {
    mount: MountId,
    pub id: SceneId,
    pub sky: AtmosphereState,
    pub time: FrameTime,
    pub checker: assets::density::Checker,
    cars: TransformGroupId,
    spray: TransformGroupId,
    drops: Vec<(u32, i32)>,
    lights: Vec<LightId>,
    rubber: MaterialId,
    wet_track: MaterialId,
    snow_track: MaterialId,
    tracks: [Option<(DecalId, marks::Strip)>; marks::COUNT],
}

fn road_decal(
    material: MaterialId,
    center: Vec3,
    yaw: f32,
    half_width: f32,
    half_length: f32,
) -> Decal {
    Decal {
        center: center.as_dvec3(),
        rotation: Quat::from_rotation_y(yaw) * Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2),
        // Keep the projector vertical so wear stays registered to the tiled
        // road UVs, including across a change of grade or crossfall.
        half_extent: vec3(
            half_width,
            half_length,
            if center.y > 0.004 {
                0.004 + 0.34 * half_width.hypot(half_length)
            } else {
                0.004
            },
        ),
        material,
        channels: DecalChannels::BASE_COLOR | DecalChannels::ROUGHNESS,
        opacity: 1.,
        fade_angles: [0.35, 0.9],
        depth_fade: 0.1,
        order: 0,
    }
}

fn headlamps(car: &Car, brake: bool) -> [Light; 3] {
    let head = |x| Light::Sphere {
        position: (car.pos + car.rotation * vec3(x, 0.065, -0.227)).as_dvec3(),
        intensity: vec3(1.9, 2.1, 2.3),
        radius: 0.009,
        shaping: Some(Shaping {
            axis: car.rotation * vec3(0., -0.16, -1.).normalize(),
            cone_angle: 0.55,
            cone_softness: 0.77,
            focus: 3.,
            focus_tint: Vec3::ZERO,
        }),
        shadows: true,
    };
    [
        head(-0.061),
        head(0.061),
        Light::Sphere {
            position: (car.pos + car.rotation * vec3(0., 0.057, 0.224)).as_dvec3(),
            intensity: vec3(0.72, 0.023, 0.008) * if brake { 0.65 } else { 0.045 },
            radius: 0.022,
            shaping: None,
            shadows: true,
        },
    ]
}

impl World {
    pub(crate) fn unload(self, engine: &mut Engine) {
        engine.renderer.destroy_scene(self.id);
        engine.renderer.unmount(self.mount);
    }

    pub(crate) fn load(
        engine: &mut Engine,
        path: PathBuf,
        race: &Race,
        sun_degrees: f32,
        absolute: f64,
    ) -> Result<Self> {
        let r = &mut engine.renderer;
        let mount = r.mount(PackSource::File(path.clone()));
        let mut time = FrameTime {
            absolute,
            delta: 1. / 60.,
        };
        loop {
            match r.mount_state(mount) {
                LoadState::Ready => break,
                LoadState::Failed(e) => bail!("mounting course: {e}"),
                LoadState::Pending => {
                    time.absolute += f64::from(time.delta);
                    r.begin_frame(FrameDesc {
                        time,
                        scenes: &[],
                        display: None,
                    })?
                    .end()?;
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
        }
        let atmosphere = Atmosphere {
            height_fog: Some(HeightFog {
                density: race.track.course.profile().fog,
                falloff_height: 3.2,
                base_height: 1.04,
                albedo: vec3(0.88, 0.94, 0.98),
                droplet_diameter: 12.,
            }),
            ..Atmosphere::earth(DVec3::new(0., -1.04, 0.), Vec3::Y)
        };
        let mut sky = AtmosphereState::new(&engine.device, &atmosphere, 0)?;
        sky.skip_fades();
        let mut settings = SceneLightingSettings::default();
        settings.world_cache.base_cell_log2 = -6;
        settings.world_cache.lod_scale = 2.;
        settings.caustics.base_cell_log2 = -7;
        settings.caustics.capacity_log2 = 21;
        settings.caustics.cell_lifetime = 16;
        settings.caustics.max_temporal_samples = 8.;
        let id = r.create_scene(&SceneDesc::default(), &settings)?;
        let checker = assets::density::Checker::load(&path, r, &engine.device, mount)?;
        let layout = r.layout(mount, AssetId::from_name("environment/layout"))?;
        let spray_models = race
            .spray
            .models()
            .map(|(name, count)| Ok((r.model(mount, AssetId::from_name(name))?, count as u32)))
            .collect::<orr::Result<Vec<_>>>()?;
        let surface = r.material(mount, AssetId::from_name("surface"))?;
        let paint = assets::paint::layout(&race.track)
            .into_iter()
            .map(|mark| {
                let id = r.material(mount, AssetId::from_name(&mark.name))?;
                Ok(road_decal(
                    id,
                    mark.center,
                    mark.yaw,
                    mark.half.x,
                    mark.half.y,
                ))
            })
            .collect::<orr::Result<Vec<_>>>()?;
        let rubber = r.material(mount, AssetId::from_name("rubber"))?;
        let wet_track = r.material(mount, AssetId::from_name("wet-track"))?;
        let snow_track = r.material(mount, AssetId::from_name("snow-track"))?;
        let summit = race.track.has_hills();
        let models = assets::CARS
            .into_iter()
            .chain(assets::WHEELS)
            .chain(["pavement"])
            .chain(summit.then_some("summit"))
            .map(|name| r.model(mount, AssetId::from_name(name)))
            .collect::<orr::Result<Vec<_>>>()?;
        time.absolute += f64::from(time.delta);
        let scenes = [id];
        let frame = r.begin_frame(FrameDesc {
            time,
            scenes: &scenes,
            display: None,
        })?;
        let mut w = frame.scene(id)?;
        for decal in paint {
            w.add_decal(&decal)?;
        }
        for partition in 0..layout.partitions.len() {
            w.add_partition(&PartitionRef {
                layout: &layout,
                partition,
                flags: FLAGS,
                rt_range: f32::INFINITY,
                animation_range: 0.,
                user_tag: 0,
            })?;
        }
        let desc = |count| TransformGroupDesc {
            count,
            writer: GroupWriter::Cpu,
            kind: GroupKind::Placements,
            anchor: DVec3::ZERO,
        };
        let cars = w.create_transform_group(&desc(MOVING))?;
        let grid = assets::Grid::new(race.track.course).tiles(&race.track);
        let tile_count = grid.len() as u32;
        let tiles = w.create_transform_group(&desc(tile_count + u32::from(summit)))?;
        let count = spray_models.iter().map(|(_, n)| n).sum();
        let spray = w.create_transform_group(&desc(count))?;
        w.transforms_without_motion(spray, 0, count)?
            .fill(Affine3::IDENTITY.into());
        let mut drops = Vec::with_capacity(count as usize);
        for (model, copies) in spray_models {
            let range = w.add_instances(&InstancesDesc {
                model,
                copies,
                transforms: spray,
                first: drops.len() as u32,
                pose: None,
                material_set: None,
                flags: InstanceFlags(0),
                rt_range: f32::INFINITY,
                animation_range: 0.,
                user_tag: 0,
            })?;
            drops.extend((0..copies).map(|i| (range.first + i, 0)));
        }
        w.material_sets(0, 1)?[0] = surface;
        if summit {
            w.transforms(tiles, tile_count, 1)?[0] = Affine3::IDENTITY.into();
        }
        for (t, p) in w.transforms(tiles, 0, tile_count)?.iter_mut().zip(grid) {
            *t = Affine3::from_translation(p).into();
        }
        for (i, &model) in models.iter().enumerate() {
            let floor = CARS + assets::WHEELS.len();
            let ground = i >= floor;
            let (first, copies) = if i > floor {
                (tile_count, 1)
            } else if ground {
                (0, tile_count)
            } else if i < CARS {
                (i as u32, 1)
            } else {
                ((CARS + (i - CARS) * CARS * 2) as u32, (CARS * 2) as u32)
            };
            w.add_instances(&InstancesDesc {
                model,
                copies,
                transforms: if ground { tiles } else { cars },
                first,
                pose: None,
                material_set: ground.then_some(0),
                flags: FLAGS,
                rt_range: f32::INFINITY,
                animation_range: 0.,
                user_tag: 0,
            })?;
        }
        let (y, c) = sun_degrees.to_radians().sin_cos();
        let sun = solar_disc(vec3(0.6 * c, y, 0.8 * c));
        sky.set_lights(&[w.add_light(&Light::Directional(sun))?]);
        w.set_environment(sky.data());
        w.set_medium(sky.data());
        let mut lights = Vec::new();
        for car in &race.cars {
            for l in headlamps(car, false) {
                lights.push(w.add_light(&l)?);
            }
        }
        let world = Self {
            mount,
            id,
            checker,
            sky,
            time,
            cars,
            spray,
            drops,
            lights,
            rubber,
            wet_track,
            snow_track,
            tracks: [None; marks::COUNT],
        };
        world.poses(&mut w, race, true)?;
        drop(w);
        frame.end()?;
        Ok(world)
    }

    fn poses(&self, w: &mut SceneWriter<'_>, race: &Race, cut: bool) -> Result<()> {
        let transforms = if cut {
            w.transforms_without_motion(self.cars, 0, MOVING)?
        } else {
            w.transforms(self.cars, 0, MOVING)?
        };
        for i in 0..CARS {
            let car = race.render_car(i);
            let body = Affine3::from_rotation_translation(car.rotation, car.pos);
            transforms[race.shells[i]] = body.into();
            for (j, pivot) in WHEELS.iter().enumerate() {
                let mount = body
                    * Affine3::from_rotation_translation(
                        Quat::from_rotation_y(car.steer[j]),
                        *pivot + Vec3::Y * car.suspension[j],
                    );
                let spin = Affine3::from_rotation_x(car.spin[j]);
                let compression = car.squash[j] / crate::race::WHEEL_RADIUS;
                let scale =
                    Affine3::from_scale(vec3(1. + 0.35 * compression, 1. - compression, 1.));
                let axle = j / 2;
                let side = j % 2;
                let tire = CARS + side * CARS * 2 + i * 2 + axle;
                transforms[tire] = (mount * scale * spin).into();
                transforms[tire + CARS * WHEELS.len()] = (mount * spin).into();
            }
        }
        Ok(())
    }

    fn tire_marks(&mut self, w: &mut SceneWriter<'_>, marks: &marks::Marks) -> Result<()> {
        for (slot, strip) in self.tracks.iter_mut().zip(marks.visible()) {
            let Some(strip) = strip else {
                if let Some((id, _)) = slot.take() {
                    w.remove_decal(id)?;
                }
                continue;
            };
            if slot.is_some_and(|(_, last)| last == strip) {
                continue;
            }
            let axis = strip.b - strip.a;
            let (material, width) = match strip.kind {
                marks::Kind::Rubber => (self.rubber, marks::WIDTH),
                marks::Kind::Wet => (self.wet_track, marks::TREAD_WIDTH),
                marks::Kind::Snow => (self.snow_track, marks::TREAD_WIDTH),
            };
            let mut decal = Decal {
                opacity: strip.opacity,
                order: 1,
                ..road_decal(
                    material,
                    (strip.a + strip.b) * 0.5,
                    (-axis.x).atan2(-axis.z),
                    width * 0.5,
                    (axis.with_y(0.).length() + marks::OVERLAP) * 0.5,
                )
            };
            decal.channels = match strip.kind {
                marks::Kind::Wet => DecalChannels::ROUGHNESS,
                marks::Kind::Snow => decal.channels | DecalChannels::NORMAL,
                marks::Kind::Rubber => decal.channels,
            };
            let id = if let Some((id, _)) = *slot {
                w.set_decal(id, &decal)?;
                id
            } else {
                w.add_decal(&decal)?
            };
            *slot = Some((id, strip));
        }
        Ok(())
    }

    pub(crate) fn update(&mut self, mut w: SceneWriter<'_>, race: &Race, cut: bool) -> Result<()> {
        self.poses(&mut w, race, cut)?;
        self.tire_marks(&mut w, &race.marks)?;
        for (i, bead) in race.spray.poses(&race.track).enumerate() {
            let born = bead.map_or(0, |(born, _)| born);
            let (first, previous) = &mut self.drops[i];
            let last = std::mem::replace(previous, born);
            if (born == 0) != (last == 0) {
                w.set_instance_flags(
                    InstanceRange {
                        first: *first,
                        count: 1,
                    },
                    if born == 0 { InstanceFlags(0) } else { FLAGS },
                );
            }
            if let Some((_, pose)) = bead {
                let rows = if born != last || cut {
                    w.transforms_without_motion(self.spray, i as u32, 1)?
                } else {
                    w.transforms(self.spray, i as u32, 1)?
                };
                rows[0] = pose.into();
            }
        }
        for i in 0..CARS {
            let car = race.render_car(i);
            for (k, l) in headlamps(&car, car.braking).iter().enumerate() {
                w.set_light(self.lights[3 * i + k], l)?;
            }
        }
        Ok(())
    }
}

#[test]
fn paint_wear_projects_back_to_the_same_texel_on_bends_and_tile_edges() {
    use glam::vec2;
    for course in crate::course::Course::ALL {
        for m in assets::paint::layout(&crate::race::Track::new(course)) {
            let decal = road_decal(MaterialId(0), m.center, m.yaw, m.half.x, m.half.y);
            let pixels = m.half * (2. * assets::paint::DENSITY);
            for p in [vec2(2., 7.), pixels - vec2(1., 3.)] {
                let uv = m.road_uv(p);
                let point = vec3(uv.x * m.grid.tile, 0., uv.y * m.grid.tile + m.grid.phase);
                let local =
                    decal.rotation.inverse() * (point - decal.center.as_vec3()) / decal.half_extent;
                let projected = (vec2(local.x, -local.y) + 1.) * 0.5 * pixels;
                assert!(
                    projected.distance(p + 0.5) < 0.02,
                    "{} at {p} became {projected}",
                    m.name
                );
            }
        }
    }
}
