//! Cook Curbside packs or export route geometry for scene authoring.

mod audit;
mod paint;

use anyhow::{Context, Result, bail, ensure};
use curbside_course::{
    Course,
    pack::{CONTACT, PAINT, UserEntry, encode_contact},
    track::Track,
};
use orr_cook::{AssetSpec, CookOptions, Manifest, Source};
use orr_pack::Target;
use std::{
    env, fs,
    path::{Path, PathBuf},
};

const USAGE: &str = "cargo xtask cook [--course ID] [--out DIR] [--force] [--audit]
cargo xtask export-routes [--course ID] [--out DIR]";

fn main() -> Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn"))
        .filter_module("xtask", log::LevelFilter::Info)
        .init();
    let mut args = env::args().skip(1);
    let cook = match args.next().as_deref() {
        Some("cook") => true,
        Some("export-routes") => false,
        Some("--help" | "-h") | None => {
            use std::io::Write;
            writeln!(std::io::stdout().lock(), "{USAGE}")?;
            return Ok(());
        }
        Some(command) => bail!("Unknown command {command}\n{USAGE}"),
    };
    let mut selected = None;
    let mut out = None::<PathBuf>;
    let mut force = false;
    let mut audit = false;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--course" => {
                selected = Some(
                    args.next()
                        .context("--course needs an ID")?
                        .parse::<Course>()?,
                );
            }
            "--out" => out = Some(args.next().context("--out needs a directory")?.into()),
            "--force" if cook => force = true,
            "--audit" if cook => audit = true,
            _ => bail!("Unexpected argument {arg}\n{USAGE}"),
        }
    }
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let root = workspace.join("curbside/assets");
    let work = workspace.join("target/curbside");
    let output = out.unwrap_or_else(|| {
        if cook {
            work.clone()
        } else {
            work.join("layouts")
        }
    });
    fs::create_dir_all(&output)?;
    let options = CookOptions {
        cache: Some(work.join("cook")),
        force,
        ..Default::default()
    };
    for course in Course::ALL {
        if selected.is_some_and(|id| id != course) {
            continue;
        }
        let track = Track::new(course);
        if cook {
            cook_course(&track, &root, &work, &output, &options, audit)
                .with_context(|| format!("cooking {course}"))?;
        } else {
            let path = output.join(format!("{course}.txt"));
            fs::write(
                &path,
                format!("hash {}\n{}", Track::signature(course), track.layout()),
            )?;
            log::info!("Exported {}", path.display());
        }
    }
    Ok(())
}

fn checked_route(course: Course, dir: &Path) -> Result<()> {
    let signature = Track::signature(course);
    let layer = if course == Course::Pier07 {
        "Harbor.usda"
    } else {
        "World.usda"
    };
    let stage = fs::read_to_string(dir.join(layer))?;
    let exported = stage.lines().find_map(|s| s.strip_prefix("# route "));
    ensure!(
        exported == Some(signature.as_str()),
        "{course}: {layer} has route {}, expected {signature}. Re-export the circuit after changing the layout.",
        exported.unwrap_or("<missing>")
    );
    Ok(())
}

fn user_asset(entry: UserEntry, bytes: Vec<u8>) -> AssetSpec {
    let UserEntry {
        name,
        class,
        schema,
    } = entry;
    AssetSpec {
        name: name.into(),
        source: Source::User {
            class,
            schema,
            version: u32::from(schema),
            bytes,
        },
    }
}

fn cook_course(
    track: &Track,
    root: &Path,
    work: &Path,
    output: &Path,
    options: &CookOptions,
    audit: bool,
) -> Result<()> {
    let course = track.course;
    let dir = course.dir(root);
    checked_route(course, &dir)?;
    let mut spec = Manifest::load(&dir.join("course.toml"))?;
    let mut common = Manifest::load(&root.join("curbside.toml"))?;
    let [archive] = spec.archives.as_mut_slice() else {
        bail!("expected one course archive for {course}")
    };
    let [shared] = common.archives.as_mut_slice() else {
        bail!("expected one shared archive")
    };
    let path = output.join(format!("{course}.orr"));
    archive.output = Target::File(path.clone());
    archive.assets.append(&mut shared.assets);

    log::info!("Cooking {course}…");
    let marks = curbside_course::paint::layout(track);
    paint::bake(
        &mut archive.assets,
        &marks,
        &root.join("shared"),
        &dir,
        &course.dir(work).join("paint"),
    )?;
    archive
        .assets
        .push(user_asset(CONTACT, encode_contact(course, &dir)?));
    archive.assets.push(user_asset(
        PAINT,
        curbside_course::paint::placements(&marks),
    ));

    let cooked = orr_cook::cook(&spec, options)?;
    for asset in &cooked.report.assets {
        for warning in &asset.warnings {
            log::warn!("{}: {warning}", asset.name);
        }
        for entry in &asset.entries {
            for warning in &entry.warnings {
                log::warn!("{}: {warning}", entry.name);
            }
            if audit
                && asset.name == "pavement"
                && let Some(mesh) = &entry.mesh
            {
                let levels = mesh.levels.iter().map(|l| l.triangles).collect::<Vec<_>>();
                log::info!("{} triangles per detail level {levels:?}", entry.name);
            }
        }
    }
    if audit {
        audit::report(&path, &marks)?;
    }
    let state = if cooked.report.archives[0].written {
        "Wrote"
    } else {
        "Reused"
    };
    log::info!("{state} {}", path.display());
    Ok(())
}

#[test]
fn exported_routes_match_all_courses() -> Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../curbside/assets");
    for course in Course::ALL {
        checked_route(course, &course.dir(&root))?;
    }
    Ok(())
}
