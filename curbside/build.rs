//! Link the renderer shaders and stage the optional FMOD runtime.

use std::{env, fs, path::PathBuf};

fn main() {
    use orr_shaders::build::{Build, LinkPoint};
    Build::new()
        .expect("Slang toolchain")
        .kernels(PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("shaders"))
        .dep("orr")
        .out_dir(PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("camera"))
        .compile()
        .expect("close focus shader");
    let atmosphere = "orr_atmosphere.atmosphere";
    Build::new()
        .expect("Slang toolchain")
        .dep("orr_atmosphere")
        .link(LinkPoint::Environment, "sky", atmosphere, "AtmosphereSky")
        .link(LinkPoint::Medium, "air", atmosphere, "AtmosphereMedium")
        .compile()
        .expect("atmosphere kernels");

    // `reconstruction`: the target has a backend for ray reconstruction and frame generation.
    println!("cargo::rustc-check-cfg=cfg(dlss)");
    println!("cargo::rustc-check-cfg=cfg(reconstruction)");
    let dlss = env::var_os("DEP_ORR_DLSS").is_some();
    if dlss {
        println!("cargo::rustc-cfg=dlss");
    }
    if dlss || env::var("CARGO_CFG_TARGET_VENDOR").unwrap() == "apple" {
        println!("cargo::rustc-cfg=reconstruction");
    }
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-env-changed=FMOD_SYS_FMOD_DIRECTORY");
    if env::var_os("CARGO_FEATURE_AUDIO").is_none()
        || env::var("CARGO_CFG_TARGET_OS").unwrap() != "windows"
    {
        return;
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let profile = out
        .ancestors()
        .find(|d| d.ends_with("build"))
        .unwrap()
        .parent()
        .unwrap();
    let mut sdk = env::var_os("FMOD_SYS_FMOD_DIRECTORY").map_or_else(
        || PathBuf::from(r"C:\Program Files (x86)\FMOD SoundSystem\FMOD Studio API Windows"),
        PathBuf::from,
    );
    if sdk.join("windows/api").is_dir() {
        sdk.push("windows");
    }
    let arch = match env::var("CARGO_CFG_TARGET_ARCH").unwrap().as_str() {
        "aarch64" => "arm64",
        "x86_64" => "x64",
        _ => "x86",
    };
    let suffix = if cfg!(debug_assertions) { "L" } else { "" };
    for (folder, lib) in [("core", "fmod"), ("studio", "fmodstudio")] {
        let name = format!("{lib}{suffix}.dll");
        let src = sdk.join(format!("api/{folder}/lib/{arch}/{name}"));
        println!("cargo::rerun-if-changed={}", src.display());
        let dest = profile.join(name);
        if !dest.exists() || fs::read(&src).unwrap() != fs::read(&dest).unwrap() {
            fs::copy(&src, &dest)
                .unwrap_or_else(|e| panic!("{} to {}: {e}", src.display(), dest.display()));
        }
    }
}
