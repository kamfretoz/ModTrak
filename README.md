# ModTrak

Just a fancy-looking TUI tracker and MIDI player written in Rust with Ratatui.

> [!NOTE]  
> AI was involved in the making of this software.

## Installing

Prebuilt Linux packages (`.deb` for Debian/Ubuntu, `.rpm` for Fedora, `.pkg.tar.zst` for Arch) are attached to each [GitHub Release](https://github.com/kamfretoz/ModTrak/releases). Windows and macOS archives are provided as **experimental** builds. Arch users can also build from `packaging/aur/PKGBUILD`.

## Building

ModTrak targets Rust `1.101.0` (`edition = "2024"`). It compiles and statically links `libopenmpt`, `libxmp`, `replayers`, `rustysynth-ext`, and `ymfmidi` crates by default and requires ALSA development headers (`alsa-sys`) on Linux.

```sh
cargo build --locked
```

To opt into linking an external/system `libopenmpt` dynamically instead, set `LIBOPENMPT_DYNAMIC=1` (via `pkg-config --libs libopenmpt` or `-lopenmpt`) or `LIBOPENMPT_LIB_DIR` (with optional `LIBOPENMPT_LIB_NAME`, defaulting to `openmpt`).

### Windows (experimental)

On native Windows (Windows PowerShell 5.1 or PowerShell 7+, with Visual Studio C++ Build Tools and Rust `1.101.0` installed), run:

```powershell
powershell -ExecutionPolicy Bypass -File .\scripts\build-windows.ps1
```

## Usage

```sh
modtrak [OPTIONS] [--] [paths...]
modtrak <COMMAND>
```
