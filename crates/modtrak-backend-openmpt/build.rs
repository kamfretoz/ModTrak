use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

const OPENMPT_CPP_DIRS: &[&str] = &[
    "src/openmpt/all",
    "src/openmpt/base",
    "src/openmpt/logging",
    "src/openmpt/random",
    "common",
    "src/openmpt/fileformat_base",
    "src/openmpt/soundbase",
    "src/openmpt/soundfile_data",
    "soundlib",
    "soundlib/plugins",
    "soundlib/plugins/dmo",
    "sounddsp",
    "libopenmpt",
];

const OPENMPT_C_SOURCES: &[&str] = &[
    "include/miniz/miniz.c",
    "include/minimp3/minimp3.c",
    "include/stb_vorbis/stb_vorbis.c",
];

const OPENMPT_RERUN_DIRS: &[&str] = &[
    "build/svn_version",
    "common",
    "soundlib",
    "sounddsp",
    "libopenmpt",
    "src",
    "include/miniz",
    "include/minimp3",
    "include/stb_vorbis",
];

fn emit_rerun_tree(dir: &Path) {
    println!("cargo::rerun-if-changed={}", dir.display());
    if let Ok(entries) = fs::read_dir(dir) {
        let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        paths.sort();
        for path in paths {
            if path.is_dir() {
                emit_rerun_tree(&path);
            } else {
                println!("cargo::rerun-if-changed={}", path.display());
            }
        }
    }
}

fn collect_cpp_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().and_then(|e| e.to_str()) == Some("cpp"))
        .collect();
    files.sort();
    out.extend(files);
}

fn apply_hardening(build: &mut cc::Build) {
    if build.get_compiler().is_like_msvc() {
        build.flag_if_supported("/GS");
        return;
    }
    build.flag_if_supported("-fstack-protector-strong");
    build.flag_if_supported("-fvisibility=hidden");
    let opt_nonzero = env::var("OPT_LEVEL").is_ok_and(|v| v != "0");
    let is_gnu = env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu");
    if opt_nonzero && is_gnu {
        build.define("_FORTIFY_SOURCE", Some("2"));
    }
}

fn configure_common(build: &mut cc::Build, root: &Path) {
    build
        .include(root)
        .include(root.join("src"))
        .include(root.join("common"))
        .include(root.join("include"))
        .define("LIBOPENMPT_BUILD", None)
        .define("MPT_WITH_MINIZ", None)
        .define("MPT_WITH_MINIMP3", None)
        .define("MPT_WITH_STBVORBIS", None)
        .define("STB_VORBIS_NO_PULLDATA_API", None)
        .define("STB_VORBIS_NO_STDIO", None)
        .warnings(false);

    if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        build
            .define("_CRT_SECURE_NO_WARNINGS", None)
            .define("NOMINMAX", None)
            .define("UNICODE", None)
            .define("_UNICODE", None);
    }

    apply_hardening(build);
}

fn link_dynamic(custom_name: Option<&str>, explicit_dir: Option<&str>) {
    if let Some(dir) = explicit_dir {
        println!("cargo::rustc-link-search=native={dir}");
        println!("cargo:rustc-link-lib={}", custom_name.unwrap_or("openmpt"));
        return;
    }

    if env::var("CARGO_CFG_TARGET_FAMILY").as_deref() == Ok("unix")
        && let Ok(output) = Command::new("pkg-config")
            .args(["--libs", "libopenmpt"])
            .output()
        && output.status.success()
    {
        let flags = String::from_utf8_lossy(&output.stdout);
        let mut linked = false;
        for token in flags.split_whitespace() {
            if let Some(path) = token.strip_prefix("-L") {
                if !path.is_empty() {
                    println!("cargo::rustc-link-search=native={path}");
                }
            } else if let Some(lib) = token.strip_prefix("-l")
                && !lib.is_empty()
            {
                println!("cargo::rustc-link-lib={lib}");
                linked = true;
            }
        }
        if linked {
            return;
        }
    }

    println!("cargo:rustc-link-lib={}", custom_name.unwrap_or("openmpt"));
}

fn main() {
    println!("cargo::rustc-check-cfg=cfg(modtrak_openmpt_scopes)");
    println!("cargo::rerun-if-env-changed=LIBOPENMPT_DYNAMIC");
    println!("cargo::rerun-if-env-changed=LIBOPENMPT_LIB_DIR");
    println!("cargo::rerun-if-env-changed=LIBOPENMPT_LIB_NAME");
    println!("cargo::rerun-if-env-changed=PKG_CONFIG_PATH");

    let custom_name = env::var("LIBOPENMPT_LIB_NAME")
        .ok()
        .filter(|value| !value.trim().is_empty());
    let explicit_dir = env::var("LIBOPENMPT_LIB_DIR")
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty());
    let force_dynamic = env::var("LIBOPENMPT_DYNAMIC").as_deref() == Ok("1");

    if force_dynamic || explicit_dir.is_some() {
        link_dynamic(custom_name.as_deref(), explicit_dir.as_deref());
        return;
    }

    println!("cargo::rustc-cfg=modtrak_openmpt_scopes");

    let root = PathBuf::from("../../third_party/libopenmpt");
    for dir in OPENMPT_RERUN_DIRS {
        emit_rerun_tree(&root.join(dir));
    }

    let mut cpp_build = cc::Build::new();
    cpp_build.cpp(true);
    configure_common(&mut cpp_build, &root);
    cpp_build.define("MODTRAK_OPENMPT_SCOPES", Some("1"));
    if cpp_build.get_compiler().is_like_msvc() {
        cpp_build.flag("/std:c++17");
        cpp_build.flag("/EHsc");
    } else {
        cpp_build.flag("-std=c++17");
    }

    let mut cpp_files = Vec::new();
    for dir in OPENMPT_CPP_DIRS {
        collect_cpp_files(&root.join(dir), &mut cpp_files);
    }
    for file in cpp_files {
        cpp_build.file(file);
    }
    // Compile C++ archive before C dependencies (`miniz`, `stb_vorbis`, `minimp3`) so
    // GNU ld resolves `-lmodtrak_openmpt_cpp -> -lmodtrak_openmpt_c` left-to-right.
    cpp_build.compile("modtrak_openmpt_cpp");

    let mut c_build = cc::Build::new();
    configure_common(&mut c_build, &root);
    for src in OPENMPT_C_SOURCES {
        c_build.file(root.join(src));
    }
    c_build.compile("modtrak_openmpt_c");
}
