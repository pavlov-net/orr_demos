use crate::{
    assets,
    gpu::Engine,
    race::{CARS, Car, Race, WHEELS, marks},
};
use anyhow::{Result, bail};
use glam::{Affine3, DVec3, Quat, Vec3, vec3};
use orr::{
    Frame, FrameDesc, SceneWriter,
    lighting::SceneLightingSettings,
    pack::{AffineRows, Archive, AssetId, names},
    scene::{
        Decal, DecalChannels, DecalId, FrameTime, GroupKind, GroupWriter, InstanceFlags,
        InstanceRange, InstancesDesc, Light, LightId, MaterialId, ModelId, MountId, PartitionRef,
        SceneDesc, SceneId, Shaping, TransformGroupDesc, TransformGroupId,
    },
};
use orr_atmosphere::{Atmosphere, AtmosphereState, HeightFog, presets::solar_disc};

const FLAGS: InstanceFlags = InstanceFlags(InstanceFlags::RASTER.0 | InstanceFlags::RAY.0);
const AXLES: usize = WHEELS.len() / 2;
const PER_WHEEL_MODEL: usize = CARS * AXLES;
const MOVING: usize = CARS + assets::WHEELS.len() * PER_WHEEL_MODEL;

enum Density {
    Pending(Box<Archive>),
    Ready(assets::density::Checker),
}

pub(crate) struct World {
    mount: MountId,
    pub id: SceneId,
    pub sky: AtmosphereState,
    pub time: FrameTime,
    checker: Density,
    density: bool,
    cars: Poses,
    spray: Spray,
    lights: Vec<LightId>,
    rubber: MaterialId,
    wet_track: MaterialId,
    snow_track: MaterialId,
    tracks: [Option<(DecalId, marks::Strip)>; marks::COUNT],
}

fn placements(count: u32) -> TransformGroupDesc {
    TransformGroupDesc {
        count,
        writer: GroupWriter::Cpu,
        kind: GroupKind::Placements,
        anchor: DVec3::ZERO,
    }
}

fn instances(
    model: ModelId,
    transforms: TransformGroupId,
    first: u32,
    copies: u32,
) -> InstancesDesc {
    InstancesDesc {
        model,
        transforms,
        first,
        copies,
        pose: None,
        material_set: None,
        flags: FLAGS,
        rt_range: f32::INFINITY,
        animation_range: 0.,
        user_tag: 0,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Motion {
    Hidden,
    Reset,
    Continuous,
}

struct Poses {
    group: TransformGroupId,
    rows: Vec<AffineRows>,
    motion: Vec<Motion>,
}

impl Poses {
    fn new(w: &mut SceneWriter<'_>, count: usize) -> Result<Self> {
        Ok(Self {
            group: w.create_transform_group(&placements(count as u32))?,
            rows: vec![Affine3::IDENTITY.into(); count],
            motion: vec![Motion::Hidden; count],
        })
    }

    fn place(&mut self, i: usize, transform: Affine3, reset: bool) {
        self.rows[i] = transform.into();
        self.motion[i] = if reset {
            Motion::Reset
        } else {
            Motion::Continuous
        };
    }

    fn place_cars(&mut self, race: &Race, teleported: [bool; CARS]) {
        for (i, reset) in teleported.into_iter().enumerate() {
            let car = race.render_car(i);
            let body = Affine3::from_rotation_translation(car.rotation, car.pos);
            self.place(race.shells[i], body, reset);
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
                let tire = CARS + side * PER_WHEEL_MODEL + i * AXLES + axle;
                let rim = tire + 2 * PER_WHEEL_MODEL;
                self.place(tire, mount * scale * spin, reset);
                self.place(rim, mount * spin, reset);
            }
        }
    }

    fn upload(&self, w: &mut SceneWriter<'_>) -> Result<()> {
        let mut offset = 0;
        for run in self.motion.chunk_by(PartialEq::eq) {
            let first = offset as u32;
            let count = run.len() as u32;
            let rows = &self.rows[offset..offset + run.len()];
            offset += run.len();
            let dest = match run[0] {
                Motion::Hidden => continue,
                Motion::Reset => w.transforms_without_motion(self.group, first, count)?,
                Motion::Continuous => w.transforms(self.group, first, count)?,
            };
            dest.copy_from_slice(rows);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Default)]
struct DropSlot {
    born: i32,
    flags: Option<InstanceFlags>,
}

struct Spray {
    poses: Poses,
    ranges: Vec<InstanceRange>,
    slots: Vec<DropSlot>,
}

impl Spray {
    fn new(w: &mut SceneWriter<'_>, models: &[(ModelId, u32)]) -> Result<Self> {
        let count = models.iter().map(|(_, n)| *n).sum::<u32>();
        let poses = Poses::new(w, count as usize)?;
        w.transforms_without_motion(poses.group, 0, count)?
            .copy_from_slice(&poses.rows);
        let mut ranges = Vec::new();
        let mut first = 0;
        for &(model, copies) in models {
            ranges.push(w.add_instances(&InstancesDesc {
                flags: InstanceFlags(0),
                ..instances(model, poses.group, first, copies)
            })?);
            first += copies;
        }
        Ok(Self {
            poses,
            ranges,
            slots: vec![DropSlot::default(); count as usize],
        })
    }

    fn update(&mut self, w: &mut SceneWriter<'_>, race: &Race) -> Result<()> {
        for (i, bead) in race.spray.poses(&race.track).enumerate() {
            let slot = &mut self.slots[i];
            // A recycled slot can change particles without ever going invisible.
            if let Some((born, pose)) = bead {
                self.poses.place(i, pose, born != slot.born);
                slot.flags = (slot.born == 0).then_some(FLAGS);
                slot.born = born;
            } else {
                self.poses.motion[i] = Motion::Hidden;
                slot.flags = (slot.born != 0).then_some(InstanceFlags(0));
                slot.born = 0;
            }
        }
        let mut slots = self.slots.as_slice();
        for range in &self.ranges {
            let (model, rest) = slots.split_at(range.count as usize);
            slots = rest;
            let mut first = range.first;
            for run in model.chunk_by(|a, b| a.flags == b.flags) {
                let count = run.len() as u32;
                if let Some(flags) = run[0].flags {
                    w.set_instance_flags(InstanceRange { first, count }, flags);
                }
                first += count;
            }
        }
        self.poses.upload(w)
    }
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

    pub(crate) fn prepare_checker(&mut self, engine: &Engine) -> Result<()> {
        if let Density::Pending(archive) = &self.checker {
            self.checker = Density::Ready(assets::density::Checker::load(
                archive,
                &engine.renderer,
                &engine.device,
                self.mount,
            )?);
        }
        Ok(())
    }

    pub(crate) fn apply_density(&mut self, frame: &Frame<'_>, enabled: bool) -> Result<()> {
        if enabled != self.density {
            let Density::Ready(checker) = &self.checker else {
                bail!("prepare the density checker before beginning the frame");
            };
            checker.apply(frame.materials(), enabled)?;
            frame.scene(self.id)?.reset_lighting_history();
            self.density = enabled;
        }
        Ok(())
    }

    pub(crate) fn density(&self) -> bool {
        self.density
    }

    pub(crate) fn create(
        engine: &mut Engine,
        mount: MountId,
        archive: Archive,
        race: &Race,
        sun_degrees: f32,
        absolute: f64,
    ) -> Result<Self> {
        let r = &mut engine.renderer;
        let mut time = FrameTime {
            absolute,
            delta: 1. / 60.,
        };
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
        let layout = r.layout(mount, AssetId::from_name(&names::layout("environment")))?;
        let spray_models = race
            .spray
            .models()
            .map(|(name, count)| Ok((r.model(mount, AssetId::from_name(name))?, count as u32)))
            .collect::<orr::Result<Vec<_>>>()?;
        let surface = r.material(mount, AssetId::from_name("surface"))?;
        let paint = race
            .pavement
            .paint
            .iter()
            .map(|mark| {
                let id = r.material(mount, mark.material)?;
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
        let pavement = r.model(mount, AssetId::from_name("pavement"))?;
        let summit = race
            .track
            .has_hills()
            .then(|| r.model(mount, AssetId::from_name("summit")))
            .transpose()?;
        let vehicles = assets::CARS
            .into_iter()
            .map(|name| (name, 1))
            .chain(assets::WHEELS.map(|name| (name, PER_WHEEL_MODEL as u32)))
            .map(|(name, copies)| Ok((r.model(mount, AssetId::from_name(name))?, copies)))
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
        let cars = Poses::new(&mut w, MOVING)?;
        let mut first = 0;
        for (model, copies) in vehicles {
            w.add_instances(&instances(model, cars.group, first, copies))?;
            first += copies;
        }
        let spray = Spray::new(&mut w, &spray_models)?;
        let grid = assets::Grid::new(race.track.course).tiles(&race.track);
        let tile_count = grid.len() as u32;
        let tiles =
            w.create_transform_group(&placements(tile_count + u32::from(summit.is_some())))?;
        w.material_sets(0, 1)?[0] = surface;
        for (t, p) in w.transforms(tiles, 0, tile_count)?.iter_mut().zip(grid) {
            *t = Affine3::from_translation(p).into();
        }
        w.add_instances(&InstancesDesc {
            material_set: Some(0),
            ..instances(pavement, tiles, 0, tile_count)
        })?;
        if let Some(model) = summit {
            w.transforms(tiles, tile_count, 1)?[0] = Affine3::IDENTITY.into();
            w.add_instances(&InstancesDesc {
                material_set: Some(0),
                ..instances(model, tiles, tile_count, 1)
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
        let mut world = Self {
            mount,
            id,
            checker: Density::Pending(Box::new(archive)),
            density: false,
            sky,
            time,
            cars,
            spray,
            lights,
            rubber,
            wet_track,
            snow_track,
            tracks: [None; marks::COUNT],
        };
        world.cars.place_cars(race, [true; CARS]);
        world.cars.upload(&mut w)?;
        drop(w);
        frame.end()?;
        Ok(world)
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

    pub(crate) fn update(
        &mut self,
        mut w: SceneWriter<'_>,
        race: &Race,
        teleported: [bool; CARS],
    ) -> Result<()> {
        self.cars.place_cars(race, teleported);
        self.cars.upload(&mut w)?;
        self.tire_marks(&mut w, &race.marks)?;
        self.spray.update(&mut w, race)?;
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
fn respawn_resets_the_selected_body_and_both_parts_of_each_wheel() {
    let mut race = Race::new(assets::Pavement::uniform(0));
    race.select(1);
    let mut poses = Poses {
        group: TransformGroupId(0),
        rows: vec![Affine3::IDENTITY.into(); MOVING],
        motion: vec![Motion::Hidden; MOVING],
    };
    poses.place_cars(&race, std::array::from_fn(|i| i == 1));
    assert!(!poses.motion.contains(&Motion::Hidden));
    assert!(poses.motion[0] == Motion::Reset);
    let reset = poses
        .rows
        .iter()
        .zip(&poses.motion)
        .filter(|(_, motion)| **motion == Motion::Reset)
        .map(|(&row, _)| Affine3::from(row).translation)
        .collect::<Vec<_>>();
    assert_eq!(reset.len(), 1 + 2 * WHEELS.len());
    for pivot in WHEELS {
        let center = race.cars[1].pos + pivot;
        assert_eq!(reset.iter().filter(|&&p| p == center).count(), 2);
    }
}

#[test]
fn paint_wear_projects_back_to_the_same_texel_on_bends_and_tile_edges() {
    use curbside_course::pavement::Placement;
    use glam::vec2;
    for course in crate::course::Course::ALL {
        let marks = assets::paint::layout(&crate::race::Track::new(course));
        let placements = Placement::decode(&assets::paint::placements(&marks)).unwrap();
        assert_eq!(placements.len(), marks.len());
        for (m, pose) in marks.iter().zip(placements) {
            assert_eq!(pose.material, AssetId::from_name(&m.name));
            let decal = road_decal(
                MaterialId(0),
                pose.center,
                pose.yaw,
                pose.half.x,
                pose.half.y,
            );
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
