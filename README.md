# orr demos

Standalone games using [orr 0.0.2](https://crates.io/crates/orr/0.0.2). Each game owns its simulation, renderer setup and assets.

## Curbside

Race a 44 cm RC car through a full-size night market, greenhouse, supermarket, construction site, snow village or library. Each three-lap race puts you up against three drivers who take different lines through the turns.

![Four RC cars on the starting grid at Pier 07](curbside/grid.png)

### Run on Windows

The tested setup uses an x86-64-v3 CPU, an orr-compatible Vulkan ray tracing GPU, Rust 1.100 or newer with MSVC, CMake and LLVM. SDL3 builds from source. The repository includes the meshes and textures for all six courses.

1. Install Vulkan SDK 1.4.370.0 and point `VULKAN_SDK` at its root. Orr requires the included Slang 2026.23.1. A separate `SLANG_DIR` takes precedence.
2. For ray reconstruction on supported NVIDIA GPUs, set `DLSS_SDK` to the root of the [DLSS SDK](https://github.com/NVIDIA/DLSS) before building. Without reconstruction the path-traced frames will look noisy.
3. For sound, install the FMOD Studio API for Windows in the default location or set `FMOD_SYS_FMOD_DIRECTORY` to the folder containing `api`. The build copies the required DLLs beside the executable. Use `--no-default-features` to skip the FMOD dependency.

From the workspace root, cook the six courses once. Repeat this after updating the assets or pulling changes to the course data.

```sh
cargo xtask cook
```

Start the game with the first command below, or use the second to build without FMOD.

```sh
cargo run --release --locked -p curbside
cargo run --release --locked -p curbside --no-default-features
```

The game mounts cooked packs from `target/curbside`. The first run compiles path tracing kernels and saves them under the SDL user preferences directory. Use `--cache DIR` to choose a different writable location. The default SDL window size is 1920 × 1080. `--size WIDTHxHEIGHT` sets the window dimensions directly. High-density displays can render more pixels.

If you have several Vulkan SDKs installed, you can point just this checkout at the required compiler. Put the following in `.cargo/local.toml` and adjust the path to your installation. Git ignores this file.

```toml
[env]
SLANG_DIR = { value = 'C:\VulkanSDK\1.4.370.0', force = true }
```

### Race or watch

On the grid, choose a course with `[` or `]`, pick a car with **Q** or **E** and press **Enter** to race. **Tab** lets autopilot show you the line through a turn or jump. Press it again to take over. Press **F2** to return to the grid.

The four cars share a chassis and handling model. Pick the **07** Manta GT, **24** rally hatch, **58** Baja pickup or **90** prototype with `--car`. Use `--demo` to race on autopilot with the HUD visible, `--showcase` for cinematic views or `--tour 30` for a 30-second showcase of each course.

```sh
cargo run --release --locked -p curbside -- --list-courses
cargo run --release --locked -p curbside -- --course groundwork --car 58
cargo run --release --locked -p curbside -- --course glasshouse --demo
cargo run --release --locked -p curbside -- --course frost --showcase
cargo run --release --locked -p curbside -- --tour 30
```

| Course ID | Course | Length | Jumps | Typical lap | Surface and landmarks |
| --- | --- | ---: | ---: | ---: | --- |
| `pier07` | Night Market | 426 m | 4 | 62 s | Wet asphalt, quay repairs and a narrow passage between fish crates |
| `glasshouse` | Glasshouse | 425 m | 4 | 57 s | Damp terracotta, narrow bends and a planter slalom |
| `supermarket` | After Hours | 424 m | 4 | 56 s | Polished tile, stocked baskets and tight cross-aisles |
| `groundwork` | Groundwork | 477 m | 5 | 62 s | Four banked dirt climbs and staggered traffic drums |
| `frost` | First Frost | 455 m | 4 | 58 s | Plowed snowbanks, two banked climbs and flagged gift boxes |
| `library` | Grand Library | 410 m | 3 | 52 s | Wood floors, book carts and a bottleneck in the stacks |

Lap times are rounded averages across all four autopilot cars over three laps. Each course has its own grip, rolling resistance, sun elevation, fog and soundscape.

### Controls

| Action | Keyboard | Gamepad | DualSense Edge |
| --- | --- | --- | --- |
| Choose course on grid | `[` / `]` | D-pad left / right | D-pad left / right |
| Choose car on grid | Q / E | LB / RB | L1 / R1 |
| Return to grid | F2 | D-pad up | D-pad up |
| Start or restart | Enter | A | Cross |
| Accelerate, brake or reverse | W / S or ↑ / ↓ | RT / LT | R2 / L2 |
| Steer | A / D or ← / → | Left stick | Left stick |
| Rear handbrake | Space | B | Circle |
| Recover at last gate | R | Y | Triangle |
| Change camera | C | X | Square |
| Toggle autopilot | Tab | Back | Create |
| Pause and controls | P | Start | Options |
| Toggle showcase | V | | |
| Wheel telemetry | T | | |
| Texture density | F6 | | |
| HUD, fullscreen, quit | H, F11, Esc | | |

Move the left stick slightly for fine corrections. Steering adapts to speed and measured turn rate. The controller eases off motor power at the grip limit. Hold the handbrake to lock the rear axle and slide.

Hold the throttle steady over a ramp to coast in flight and ease back onto power at touchdown. Move the trigger in the air to adjust pitch. Accelerating lifts the nose and braking brings it down.

### How it works

* [Course setup](curbside/course/src/lib.rs) pairs each route with its lighting, grip and road profile. The [track builder](curbside/course/src/track.rs) uses it to place collision walls, banks, ramps and gates. The USD stage and cooked archive carry the same signature of the route inputs and geometry version. This catches stale layouts across platforms without relying on identical floating-point transforms.
* The [cook command](xtask/src/main.rs) combines each course manifest with the [shared manifest](curbside/assets/curbside.toml) and calls `orr_cook`. [Pier 07](curbside/assets/courses/pier07/Harbor.usda) shows how to compose USD layers. Its [asphalt material](curbside/assets/courses/pier07/rain.mtlx) uses OpenPBR for the aggregate and water coat. The [paint pass](xtask/src/paint.rs) wears the road markings using local depth and roughness. The cooker stores the decal placements and tire contact data as [versioned user assets](curbside/course/src/pack.rs) in the same archive.
* [Race](curbside/src/race.rs) steps Rapier at 480 Hz. Each racer owns its vehicle controller and timing state. AI drivers read the same snapshot at each tick. The [controller](curbside/src/race/physics.rs) drives the same Ackermann steering angles for tire forces and visible wheels. The [camera](curbside/src/camera.rs) follows road height and damps aim separately from position.
* Each tire samples the road independently. Wet patches reduce grip and throw [spray](curbside/src/race/spray.rs). On snow the tires leave [compacted tracks](curbside/src/race/marks.rs). [FMOD](curbside/src/audio.rs) plays [synthesized sounds](curbside/src/audio/synth.rs) driven by the motor, tire contacts and course.
* [Rendering](curbside/src/render.rs) uses orr’s spectral sky, sun and fog, a [macro lens shader](curbside/shaders/macro_lens.slang) and an [egui HUD](curbside/src/hud.rs). The [GPU setup](curbside/src/gpu.rs) shares the reconstruction backend with the display for frame generation where supported.

### Cooking and deployment

`cargo xtask cook` uses the `orr_cook` SDK with its default compression settings. Orr tracks source dependencies in each archive’s `.cookstate` and reuses unchanged entries. Use `--course ID` for one pack, `--force` for a full rebuild, or `--audit` for the [texture density report](xtask/src/audit.rs). To export track layouts for scene authoring, use `cargo xtask export-routes`.

Each course produces one self-contained `<id>.orr`. To run outside the checkout, put the executable and required runtime libraries together and put the packs in a `packs` directory beside them. You can also pass `--packs DIR` or choose a specific file with `--pack FILE`. The grid cycles through installed courses. `--tour` and `--gallery` require all six packs. Only cooking needs the USD, MaterialX and texture sources.

### Inspect and capture

```sh
cargo xtask cook --course library --audit
cargo run --release --locked -p curbside -- --pack target/curbside/library.orr
cargo run --release --locked -p curbside -- --gallery target/gallery
cargo run --release --locked -p curbside -- --course frost --photo target/jump.png --at 4.65 --camera wide
```

* **F6** toggles a [texture density checker](curbside/src/assets/density.rs). Each square represents 32 × 32 texels in the finest map. Cyan marks meshes and orange marks decals.
* **T** shows steering commands, wheel angles, load, slip speed, rpm, suspension travel and wetness.
* `--gallery` renders a still of each course. `--photo` captures one offscreen view. `--window-photo` includes the HUD. Use `--at` to seek in seconds from the start of the countdown. Run with `--help` for camera, sequence and audio capture options.

### Scene assets

The supplied USD layers, MaterialX graphs and textures are the inputs to the cook. Five courses use indexed normals and texture coordinates to reduce USDC size without changing the triangles. The plant models come from [game-trees](https://github.com/stuartparmenter/game-trees). Some surfaces use image-generated color maps with relief estimated by MoGe2 in Houdini. You can run and cook all courses without the authoring tools.

### Fonts and third-party notices

* The HUD embeds [Fira Mono Medium](curbside/assets/fonts/FiraMono-Medium.ttf) under the [SIL Open Font License 1.1](curbside/assets/fonts/OFL.txt).
* SDL3 uses HIDAPI for gamepad support. Curbside selects the [BSD-3-Clause terms](curbside/licenses/HIDAPI-BSD.txt) from the [licenses offered by HIDAPI](https://github.com/libsdl-org/SDL/blob/release-3.4.22/src/hidapi/LICENSE.txt).
* The USD cooker uses `openusd` and `openusd-schemas`. Their Rust code is MIT-licensed, with separate terms for the OpenUSD schema definitions and generated core schemas. See the [Tomorrow Open Source Technology License 1.0](curbside/licenses/OpenUSD-LICENSE.txt) and [Pixar notice](curbside/licenses/OpenUSD-NOTICE.txt).

### Tests and hooks

```sh
cargo test --workspace --release --locked
cargo test --release --locked -p curbside -- --ignored --nocapture --test-threads=1
```

The CPU tests exercise full autopilot races, camera framing, steering, wet handling, airborne rotation and landing rebound. The second command prints handling measurements and per-driver race summaries. Add `--no-default-features` to the Cargo options to test without FMOD.

Install [prek](https://prek.j178.dev/) and [typos](https://github.com/crate-ci/typos) with rustfmt and Clippy available. Run `prek install` and `prek run --all-files` from the workspace root to use the hooks in [Cargo.toml](Cargo.toml).
