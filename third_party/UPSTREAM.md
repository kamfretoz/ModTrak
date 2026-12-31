# Vendored Third-Party Engines

All third-party C/C++ and Rust sources under `third_party/` are kept in-tree
(without git submodules) so `cargo build --locked --offline` and source archive
builds work self-contained with local `MODTRAK_PATCH` hooks.

| Directory | Upstream | Version / Commit | License | Pruned / Local Notes |
| --- | --- | --- | --- | --- |
| `libopenmpt/` | <https://github.com/OpenMPT/openmpt> | `1.32.12.00` (versionNumber.h) | `BSD-3-Clause` (`miniz` MIT, `minimp3` CC0-1.0, `stb_vorbis` Public Domain) | Minimal core + bundled codecs |
| `libxmp/` | <https://github.com/libxmp/libxmp> | `libxmp-4.6.2` | `MIT` | Removed `test-dev/`, `test/`, `examples/`, `lite/`, `src/bitrot/`, build/doc extras; kept `include/`, `src/`, `docs/COPYING`, `README`; carries `MODTRAK_PATCH` hooks |
| `pt2-clone/` | <https://github.com/8bitbubsy/pt2-clone> | Headless replayer subset | `BSD-3-Clause` | Carries `MODTRAK_PATCH` hooks |
| `ft2play/` | <https://github.com/8bitbubsy/ft2play> | Headless replayer subset | `BSD-3-Clause` | Carries `MODTRAK_PATCH` hooks |
| `st3play/` | <https://github.com/8bitbubsy/st3play> | Headless replayer subset | `BSD-3-Clause` | Includes Opal-derived `opl2/opl2.c`; carries `MODTRAK_PATCH` hooks |
| `it2play/` | <https://github.com/8bitbubsy/it2play> | Headless replayer subset | `BSD-3-Clause` | Carries `MODTRAK_PATCH` hooks |
| `ymfm/` | <https://github.com/aaronsgiles/ymfm> | `e57300f728c36a7dd7036deb166a404fe7f0201e` | `BSD-3-Clause` | Removed `examples/`, dotfiles; shared by `modtrak-backend-ymfmidi` and `modtrak-backend-chip` |
| `ymfmidi/` | <https://github.com/devinacker/ymfmidi> | `94b0ab10f901c2208ffe8c28f7373e56a782dde7` | `BSD-3-Clause` (`GENMIDI*.wopl` DMXOPL: `MIT`) | Removed `Makefile`, `CHANGES.txt`, `src/{main,console}.*`, `.gitmodules`; carries `MODTRAK_PATCH` hooks for real-time voice lifecycle and CC 120/123 |
| `ym2149-sndh-replayer/` | <https://crates.io/crates/ym2149-sndh-replayer> | `0.9.1` | `MIT` | Removed `.cargo-ok`, `.cargo_vcs_info.json`, `Cargo.lock`, `Cargo.toml.orig`; patched for Rust 1.98 |
| `oxideav-nsf/` | <https://crates.io/crates/oxideav-nsf> | `0.0.6` | `MIT` | Removed `tests/`, `registry.rs`, `Cargo.lock`, `Cargo.toml.orig`, `oxideav-core` optional dep; carries `MODTRAK_PATCH` hooks for per-voice mutes, scopes, and telemetry |
