use std::path::{Path, PathBuf};

const YMFM_CPP_SOURCES: &[&str] = &["src/ymfm_adpcm.cpp", "src/ymfm_opl.cpp", "src/ymfm_pcm.cpp"];

const YMFMIDI_CPP_SOURCES: &[&str] = &[
    "src/patches.cpp",
    "src/patchnames.cpp",
    "src/player.cpp",
    "src/sequence.cpp",
    "src/sequence_hmi.cpp",
    "src/sequence_hmp.cpp",
    "src/sequence_mid.cpp",
    "src/sequence_mus.cpp",
    "src/sequence_xmi.cpp",
];

fn emit_rerun_tree(dir: &Path) {
    println!("cargo::rerun-if-changed={}", dir.display());
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                emit_rerun_tree(&path);
            } else {
                println!("cargo::rerun-if-changed={}", path.display());
            }
        }
    }
}

fn apply_hardening(build: &mut cc::Build) {
    if build.get_compiler().is_like_msvc() {
        build.flag_if_supported("/GS");
        return;
    }
    build.flag_if_supported("-fstack-protector-strong");
    build.flag_if_supported("-ftrivial-auto-var-init=zero");
    build.flag_if_supported("-fvisibility=hidden");
    let opt_nonzero = std::env::var("OPT_LEVEL").is_ok_and(|v| v != "0");
    let is_gnu = std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu");
    if opt_nonzero && is_gnu {
        build.define("_FORTIFY_SOURCE", Some("2"));
    }
}

fn apply_shim_warnings(build: &mut cc::Build) {
    let werror =
        std::env::var_os("CI").is_some() || std::env::var("MODTRAK_WERROR").as_deref() == Ok("1");
    if build.get_compiler().is_like_msvc() {
        build.flag("/W4");
        if werror {
            build.flag("/WX");
        }
        return;
    }
    build.warnings(true);
    build.flag("-Wall");
    build.flag("-Wextra");
    build.flag_if_supported("-Wshadow");
    build.flag_if_supported("-Wformat=2");
    build.flag_if_supported("-Wformat-security");
    build.flag_if_supported("-Werror=format-security");
    build.flag_if_supported("-Wimplicit-fallthrough");
    if werror {
        build.flag("-Werror");
    }
}

fn configure_common(build: &mut cc::Build, ymfm_root: &Path, ymfmidi_root: &Path, is_shim: bool) {
    let ymfm_inc = ymfm_root.join("src");
    let ymfmidi_inc = ymfmidi_root.join("src");
    let is_msvc = std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    build.cpp(true);
    if is_msvc && is_shim {
        build.flag("/external:W0");
        build.flag("/external:templates-");
        build.flag(format!("/external:I{}", ymfm_inc.display()));
        build.flag(format!("/external:I{}", ymfmidi_inc.display()));
    } else {
        build.include(&ymfm_inc).include(&ymfmidi_inc);
    }
    if is_msvc {
        build.define("_CRT_SECURE_NO_WARNINGS", None);
        build.flag("/std:c++17");
        build.flag("/EHsc");
        build.flag("/GR-");
    } else {
        build.flag_if_supported("-std=c++17");
        build.flag_if_supported("-fno-rtti");
    }
    apply_hardening(build);
    if is_shim {
        apply_shim_warnings(build);
    } else {
        build.warnings(false);
    }
}

fn main() {
    println!("cargo::rerun-if-env-changed=MODTRAK_WERROR");
    println!("cargo::rerun-if-env-changed=CI");
    println!("cargo::rerun-if-changed=src/ymfmidi_shim.cpp");
    let ymfm_root = PathBuf::from("../../third_party/ymfm");
    let ymfmidi_root = PathBuf::from("../../third_party/ymfmidi");
    emit_rerun_tree(&ymfm_root.join("src"));
    emit_rerun_tree(&ymfmidi_root.join("src"));
    println!(
        "cargo::rerun-if-changed={}",
        ymfmidi_root.join("GENMIDI.wopl").display()
    );
    println!(
        "cargo::rerun-if-changed={}",
        ymfmidi_root.join("GENMIDI(XG).wopl").display()
    );

    let mut engine_build = cc::Build::new();
    configure_common(&mut engine_build, &ymfm_root, &ymfmidi_root, false);
    for src in YMFM_CPP_SOURCES {
        engine_build.file(ymfm_root.join(src));
    }
    for src in YMFMIDI_CPP_SOURCES {
        engine_build.file(ymfmidi_root.join(src));
    }
    engine_build.compile("modtrak_ymfmidi");

    let mut shim_build = cc::Build::new();
    configure_common(&mut shim_build, &ymfm_root, &ymfmidi_root, true);
    shim_build.file("src/ymfmidi_shim.cpp");
    shim_build.compile("modtrak_ymfmidi_shim");
}
