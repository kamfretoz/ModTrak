# Packaging and Releases

Toolchain: see `rust-toolchain.toml`; dependencies are pinned in `Cargo.lock`.

## Release workflow

Pushing a tag like `v0.1.0` runs `.github/workflows/release.yml`:

- **Linux** (`ubuntu:20.04` container, for an old glibc baseline): builds one release binary, then uses [nfpm](https://nfpm.goreleaser.com/) with `packaging/nfpm/nfpm.yaml` to produce `.deb` (Debian/Ubuntu), `.rpm` (Fedora) and `.pkg.tar.zst` (Arch) packages. libstdc++ is linked statically; the only runtime dependency is ALSA.
- **macOS (arm64) and Windows (x64)**: experimental, built on GitHub-hosted runners with `continue-on-error`; archives are named `modtrak-experimental-*`.
- All artifacts are attached to a GitHub Release. Linux packaging failures block the release; experimental failures do not.

## Native build notes

`libopenmpt`, `libxmp` and the other engines are statically linked from `third_party/`. Linux builds need ALSA headers (`libasound2-dev` / `alsa-lib-devel`) and `pkg-config`. Windows builds statically link the CRT; see `scripts/build-windows.ps1` / `scripts/build-windows.sh`. SoundFonts are never bundled.

`packaging/aur/PKGBUILD` builds `modtrak-git` from source for Arch/AUR users.
