use std::path::{Path, PathBuf};

const LIBXMP_SOURCES: &[&str] = &[
    "src/virtual.c",
    "src/format.c",
    "src/period.c",
    "src/player.c",
    "src/read_event.c",
    "src/dataio.c",
    "src/misc.c",
    "src/mkstemp.c",
    "src/md5.c",
    "src/lfo.c",
    "src/scan.c",
    "src/control.c",
    "src/far_extras.c",
    "src/med_extras.c",
    "src/filter.c",
    "src/effects.c",
    "src/flow.c",
    "src/mixer.c",
    "src/mix_all.c",
    "src/rng.c",
    "src/load_helpers.c",
    "src/load.c",
    "src/hio.c",
    "src/hmn_extras.c",
    "src/extras.c",
    "src/smix.c",
    "src/filetype.c",
    "src/memio.c",
    "src/tempfile.c",
    "src/mix_paula.c",
    "src/miniz_tinfl.c",
    "src/win32.c",
    "src/loaders/common.c",
    "src/loaders/iff.c",
    "src/loaders/itsex.c",
    "src/loaders/lzw.c",
    "src/loaders/voltable.c",
    "src/loaders/sample.c",
    "src/loaders/vorbis.c",
    "src/loaders/xm_load.c",
    "src/loaders/mod_load.c",
    "src/loaders/s3m_load.c",
    "src/loaders/stm_load.c",
    "src/loaders/669_load.c",
    "src/loaders/far_load.c",
    "src/loaders/mtm_load.c",
    "src/loaders/ptm_load.c",
    "src/loaders/okt_load.c",
    "src/loaders/ult_load.c",
    "src/loaders/mdl_load.c",
    "src/loaders/it_load.c",
    "src/loaders/stx_load.c",
    "src/loaders/pt3_load.c",
    "src/loaders/sfx_load.c",
    "src/loaders/flt_load.c",
    "src/loaders/st_load.c",
    "src/loaders/emod_load.c",
    "src/loaders/imf_load.c",
    "src/loaders/digi_load.c",
    "src/loaders/fnk_load.c",
    "src/loaders/ice_load.c",
    "src/loaders/liq_load.c",
    "src/loaders/ims_load.c",
    "src/loaders/masi_load.c",
    "src/loaders/masi16_load.c",
    "src/loaders/amf_load.c",
    "src/loaders/stim_load.c",
    "src/loaders/mmd_common.c",
    "src/loaders/mmd1_load.c",
    "src/loaders/mmd3_load.c",
    "src/loaders/rtm_load.c",
    "src/loaders/dt_load.c",
    "src/loaders/no_load.c",
    "src/loaders/arch_load.c",
    "src/loaders/sym_load.c",
    "src/loaders/med2_load.c",
    "src/loaders/med3_load.c",
    "src/loaders/med4_load.c",
    "src/loaders/dbm_load.c",
    "src/loaders/umx_load.c",
    "src/loaders/gdm_load.c",
    "src/loaders/pw_load.c",
    "src/loaders/gal5_load.c",
    "src/loaders/gal4_load.c",
    "src/loaders/mfp_load.c",
    "src/loaders/asylum_load.c",
    "src/loaders/muse_load.c",
    "src/loaders/hmn_load.c",
    "src/loaders/mgt_load.c",
    "src/loaders/chip_load.c",
    "src/loaders/abk_load.c",
    "src/loaders/coco_load.c",
    "src/loaders/xmf_load.c",
    // ProWizard
    "src/loaders/prowizard/prowiz.c",
    "src/loaders/prowizard/ptktable.c",
    "src/loaders/prowizard/tuning.c",
    "src/loaders/prowizard/ac1d.c",
    "src/loaders/prowizard/di.c",
    "src/loaders/prowizard/eureka.c",
    "src/loaders/prowizard/fc-m.c",
    "src/loaders/prowizard/fuchs.c",
    "src/loaders/prowizard/fuzzac.c",
    "src/loaders/prowizard/gmc.c",
    "src/loaders/prowizard/heatseek.c",
    "src/loaders/prowizard/ksm.c",
    "src/loaders/prowizard/mp.c",
    "src/loaders/prowizard/np1.c",
    "src/loaders/prowizard/np2.c",
    "src/loaders/prowizard/np3.c",
    "src/loaders/prowizard/p61a.c",
    "src/loaders/prowizard/pm10c.c",
    "src/loaders/prowizard/pm18a.c",
    "src/loaders/prowizard/pha.c",
    "src/loaders/prowizard/prun1.c",
    "src/loaders/prowizard/prun2.c",
    "src/loaders/prowizard/tdd.c",
    "src/loaders/prowizard/unic.c",
    "src/loaders/prowizard/unic2.c",
    "src/loaders/prowizard/wn.c",
    "src/loaders/prowizard/zen.c",
    "src/loaders/prowizard/tp1.c",
    "src/loaders/prowizard/tp3.c",
    "src/loaders/prowizard/p40.c",
    "src/loaders/prowizard/xann.c",
    "src/loaders/prowizard/theplayer.c",
    "src/loaders/prowizard/pp10.c",
    "src/loaders/prowizard/pp21.c",
    "src/loaders/prowizard/starpack.c",
    "src/loaders/prowizard/titanics.c",
    "src/loaders/prowizard/skyt.c",
    "src/loaders/prowizard/novotrade.c",
    "src/loaders/prowizard/hrt.c",
    "src/loaders/prowizard/noiserun.c",
    // Depackers
    "src/depackers/depacker.c",
    "src/depackers/ppdepack.c",
    "src/depackers/unsqsh.c",
    "src/depackers/mmcmp.c",
    "src/depackers/s404_dec.c",
    "src/depackers/arc.c",
    "src/depackers/arcfs.c",
    "src/depackers/arc_unpack.c",
    "src/depackers/lzx.c",
    "src/depackers/lzx_unpack.c",
    "src/depackers/miniz_zip.c",
    "src/depackers/unzip.c",
    "src/depackers/gunzip.c",
    "src/depackers/uncompress.c",
    "src/depackers/bunzip2.c",
    "src/depackers/unlha.c",
    "src/depackers/unxz.c",
    "src/depackers/xz_dec_lzma2.c",
    "src/depackers/xz_dec_stream.c",
    "src/depackers/crc32.c",
    "src/depackers/xfnmatch.c",
    "src/depackers/ptpopen.c",
    "src/depackers/xfd.c",
    "src/depackers/xfd_link.c",
    "src/depackers/lhasa/ext_header.c",
    "src/depackers/lhasa/lha_file_header.c",
    "src/depackers/lhasa/lha_input_stream.c",
    "src/depackers/lhasa/lha_decoder.c",
    "src/depackers/lhasa/lha_reader.c",
    "src/depackers/lhasa/lha_basic_reader.c",
    "src/depackers/lhasa/lh1_decoder.c",
    "src/depackers/lhasa/lh5_decoder.c",
    "src/depackers/lhasa/lh6_decoder.c",
    "src/depackers/lhasa/lh7_decoder.c",
    "src/depackers/lhasa/lhx_decoder.c",
    "src/depackers/lhasa/lk7_decoder.c",
    "src/depackers/lhasa/lz5_decoder.c",
    "src/depackers/lhasa/lzs_decoder.c",
    "src/depackers/lhasa/null_decoder.c",
    "src/depackers/lhasa/pm1_decoder.c",
    "src/depackers/lhasa/pm2_decoder.c",
    "src/depackers/lhasa/macbinary.c",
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
    build.flag_if_supported("-Werror=implicit-function-declaration");
    build.flag_if_supported("-Wimplicit-fallthrough");
    build.flag_if_supported("-Wstrict-prototypes");
    if werror {
        build.flag("-Werror");
    }
}

fn configure_common(build: &mut cc::Build, xmp_root: &Path, is_shim: bool) {
    build
        .include(xmp_root.join("include"))
        .include(xmp_root.join("src"))
        .define("LIBXMP_STATIC", None)
        .define("BUILDING_STATIC", None);

    if std::env::var("CARGO_CFG_TARGET_FAMILY").as_deref() == Ok("unix") {
        build.define("HAVE_MKSTEMP", None);
        build.define("HAVE_FNMATCH", None);
    }

    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        build.define("_USE_MATH_DEFINES", None);
        build.define("_CRT_SECURE_NO_WARNINGS", None);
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
    println!("cargo::rerun-if-changed=src/xmp_shim.c");
    let xmp_root = PathBuf::from("../../third_party/libxmp");
    emit_rerun_tree(&xmp_root.join("include"));
    emit_rerun_tree(&xmp_root.join("src"));

    let mut core = cc::Build::new();
    configure_common(&mut core, &xmp_root, false);
    for src in LIBXMP_SOURCES {
        core.file(xmp_root.join(src));
    }
    core.compile("modtrak_xmp_core");

    let mut shim = cc::Build::new();
    configure_common(&mut shim, &xmp_root, true);
    shim.file("src/xmp_shim.c");
    shim.compile("modtrak_xmp_shim");

    if std::env::var("CARGO_CFG_TARGET_FAMILY").as_deref() == Ok("unix")
        && std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos")
    {
        println!("cargo::rustc-link-lib=m");
    }
}
