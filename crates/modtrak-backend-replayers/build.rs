use std::{
    env,
    path::{Path, PathBuf},
};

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
    let is_msvc = build.get_compiler().is_like_msvc();
    if is_msvc {
        build.flag_if_supported("/GS");
        return;
    }
    build.flag_if_supported("-fstack-protector-strong");
    build.flag_if_supported("-ftrivial-auto-var-init=zero");
    build.flag_if_supported("-fvisibility=hidden");
    let opt_nonzero = env::var("OPT_LEVEL").is_ok_and(|v| v != "0");
    let is_gnu = env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu");
    if opt_nonzero && is_gnu {
        build.define("_FORTIFY_SOURCE", Some("2"));
    }
}

fn apply_shim_warnings(build: &mut cc::Build) {
    let werror = env::var_os("CI").is_some() || env::var("MODTRAK_WERROR").as_deref() == Ok("1");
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
    build.flag_if_supported("-Werror=implicit-function-declaration");
    build.flag_if_supported("-Wimplicit-fallthrough");
    build.flag_if_supported("-Wstrict-prototypes");
    if werror {
        build.flag("-Werror");
    }
}

fn configure_common(build: &mut cc::Build, prefix_header: &Path, csrc_dir: &Path, is_shim: bool) {
    build.include(csrc_dir);
    let is_msvc = build.get_compiler().is_like_msvc();
    if is_msvc {
        build.define("_CRT_SECURE_NO_WARNINGS", None);
        build.flag(format!("/FI{}", prefix_header.display()));
    } else {
        build.flag("-include");
        build.flag(prefix_header.display().to_string());
    }
    apply_hardening(build);
    if is_shim {
        apply_shim_warnings(build);
    } else {
        build.warnings(false);
        build.flag_if_supported("-Wno-unused-parameter");
    }
}

fn compile_engine(
    name: &str,
    src_dir: &Path,
    prefix: &Path,
    csrc_dir: &Path,
    files: &[&str],
    shim: &str,
    extra_include: Option<&Path>,
) {
    let mut core = cc::Build::new();
    configure_common(&mut core, prefix, csrc_dir, false);
    core.include(src_dir);
    if let Some(inc) = extra_include {
        core.include(inc);
    }
    if !core.get_compiler().is_like_msvc() {
        core.flag_if_supported("-fno-strict-aliasing");
    }
    for rel in files {
        core.file(src_dir.join(rel));
    }
    let mut shim_build = cc::Build::new();
    configure_common(&mut shim_build, prefix, csrc_dir, true);
    shim_build.include(src_dir);
    if let Some(inc) = extra_include {
        shim_build.include(inc);
    }
    shim_build.file(csrc_dir.join(shim));
    // The shim references symbols in the core; GNU ld resolves static libs in order, so link shim first.
    shim_build.compile(&format!("modtrak_{name}_shim"));
    core.compile(&format!("modtrak_{name}_core"));
}

fn compile_pt2(repo_root: &Path, csrc_dir: &Path) {
    let pt2_src = repo_root.join("third_party/pt2-clone/src");
    let sdl_stub = csrc_dir.join("pt2_sdl_stub");
    let prefix = csrc_dir.join("pt2_prefix.h");
    compile_engine(
        "pt2",
        &pt2_src,
        &prefix,
        csrc_dir,
        &[
            "pt2_blep.c",
            "pt2_downsample2x.c",
            "pt2_paula.c",
            "pt2_rcfilters.c",
            "pt2_replayer.c",
            "pt2_tables.c",
            "modloaders/pt2_load_mod15.c",
            "modloaders/pt2_load_mod31.c",
        ],
        "pt2_shim.c",
        Some(&sdl_stub),
    );
}

fn compile_ft2(repo_root: &Path, csrc_dir: &Path) {
    let ft2_src = repo_root.join("third_party/ft2play");
    let prefix = csrc_dir.join("ft2_prefix.h");
    compile_engine(
        "ft2",
        &ft2_src,
        &prefix,
        csrc_dir,
        &[
            "pmplay.c",
            "pmp_main.c",
            "pmp_mix.c",
            "snd_masm.c",
            "tables.c",
        ],
        "ft2_shim.c",
        None,
    );
}

fn compile_st3(repo_root: &Path, csrc_dir: &Path) {
    let st3_src = repo_root.join("third_party/st3play");
    let prefix = csrc_dir.join("st3_prefix.h");
    compile_engine(
        "st3",
        &st3_src,
        &prefix,
        csrc_dir,
        &[
            "dig.c",
            "dig_gus.c",
            "digadl.c",
            "digamg.c",
            "digcmd.c",
            "digdata.c",
            "digread.c",
            "load.c",
            "mixer/gus_gf1.c",
            "mixer/sbpro.c",
            "mixer/sinc.c",
            "opl2/opl2.c",
        ],
        "st3_shim.c",
        None,
    );
}

fn compile_it2(repo_root: &Path, csrc_dir: &Path) {
    let it2_src = repo_root.join("third_party/it2play");
    let prefix = csrc_dir.join("it2_prefix.h");
    compile_engine(
        "it2",
        &it2_src,
        &prefix,
        csrc_dir,
        &[
            "it_d_rm.c",
            "it_m_eff.c",
            "it_music.c",
            "it_structs.c",
            "it_tables.c",
            "loaders/it.c",
            "loaders/s3m.c",
            "loaders/mmcmp/mmcmp.c",
            "it2drivers/hq.c",
            "it2drivers/hq_fixsample.c",
            "it2drivers/hq_m.c",
            "it2drivers/sb16.c",
            "it2drivers/sb16_m.c",
            "it2drivers/sb16mmx.c",
            "it2drivers/sb16mmx_m.c",
            "it2drivers/wavwriter.c",
            "it2drivers/wavwriter_m.c",
            "it2drivers/zerovol.c",
        ],
        "it2_shim.c",
        None,
    );
}

fn main() {
    println!("cargo::rerun-if-env-changed=MODTRAK_WERROR");
    println!("cargo::rerun-if-env-changed=CI");
    let manifest_dir =
        PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| ".".to_owned()));
    let repo_root = manifest_dir
        .parent()
        .and_then(Path::parent)
        .unwrap_or(&manifest_dir)
        .to_path_buf();
    let csrc_dir = manifest_dir.join("csrc");

    emit_rerun_tree(&csrc_dir);
    emit_rerun_tree(&repo_root.join("third_party/pt2-clone"));
    emit_rerun_tree(&repo_root.join("third_party/ft2play"));
    emit_rerun_tree(&repo_root.join("third_party/st3play"));
    emit_rerun_tree(&repo_root.join("third_party/it2play"));

    compile_pt2(&repo_root, &csrc_dir);
    compile_ft2(&repo_root, &csrc_dir);
    compile_st3(&repo_root, &csrc_dir);
    compile_it2(&repo_root, &csrc_dir);

    if env::var("CARGO_CFG_TARGET_FAMILY").as_deref() == Ok("unix") {
        println!("cargo::rustc-link-lib=m");
    }
}
