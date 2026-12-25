#!/usr/bin/env bash
set -euo pipefail

usage() {
    cat <<'EOF'
Usage: scripts/build-windows.sh [OPTIONS] [-- CARGO_ARGS...]

Cross-compiles ModTrak for x86_64-pc-windows-msvc on Linux using LLVM
(clang-cl, lld-link, llvm-lib) and a pre-installed xwin Windows SDK.

Options:
  --debug            Build the debug profile instead of release
  --check            Run `cargo check` instead of `cargo build`
  --without-openmpt  Disable backend-openmpt
  -h, --help         Show this help message

Environment:
  XWIN_DIR             Path to xwin CRT/SDK directory (default: "$HOME/.xwin")
  LIBOPENMPT_LIB_DIR   Optional directory containing external openmpt.lib
EOF
}

if [[ -d "$HOME/.cargo/bin" ]]; then
    export PATH="$HOME/.cargo/bin:$PATH"
fi

profile="release"
mode="build"
with_openmpt="1"
extra_args=()

while (($# > 0)); do
    case "$1" in
        --debug)
            profile="debug"
            shift
            ;;
        --check)
            mode="check"
            shift
            ;;
        --with-openmpt)
            with_openmpt="1"
            shift
            ;;
        --without-openmpt)
            with_openmpt=""
            shift
            ;;
        -h|--help)
            usage
            exit 0
            ;;
        --)
            shift
            extra_args+=("$@")
            break
            ;;
        *)
            extra_args+=("$1")
            shift
            ;;
    esac
done

XWIN_DIR="${XWIN_DIR:-$HOME/.xwin}"
TARGET="x86_64-pc-windows-msvc"

for tool in cargo clang-cl lld-link llvm-lib; do
    if ! command -v "$tool" >/dev/null 2>&1; then
        printf 'error: required tool `%s` not found in PATH\n' "$tool" >&2
        exit 1
    fi
done

for required_dir in \
    "$XWIN_DIR/crt/include" \
    "$XWIN_DIR/crt/lib/x86_64" \
    "$XWIN_DIR/sdk/include/ucrt" \
    "$XWIN_DIR/sdk/include/um" \
    "$XWIN_DIR/sdk/include/shared" \
    "$XWIN_DIR/sdk/lib/ucrt/x86_64" \
    "$XWIN_DIR/sdk/lib/um/x86_64"; do
    if [[ ! -d "$required_dir" ]]; then
        printf 'error: missing xwin SDK directory: %s\n' "$required_dir" >&2
        printf 'Set XWIN_DIR or install the Windows SDK with `xwin --accept-license splat --output "$HOME/.xwin"`.\n' >&2
        exit 1
    fi
done

if command -v rustup >/dev/null 2>&1; then
    if ! rustup target list --installed | grep -Fxq "$TARGET"; then
        printf 'error: Rust target `%s` is not installed; run `rustup target add %s`\n' "$TARGET" "$TARGET" >&2
        exit 1
    fi
fi

export CC_x86_64_pc_windows_msvc="clang-cl"
export CXX_x86_64_pc_windows_msvc="clang-cl"
export AR_x86_64_pc_windows_msvc="llvm-lib"

xwin_cflags="--target=x86_64-pc-windows-msvc -Wno-unused-command-line-argument /imsvc $XWIN_DIR/crt/include /imsvc $XWIN_DIR/sdk/include/ucrt /imsvc $XWIN_DIR/sdk/include/um /imsvc $XWIN_DIR/sdk/include/shared"
export CFLAGS_x86_64_pc_windows_msvc="$xwin_cflags${CFLAGS_x86_64_pc_windows_msvc:+ $CFLAGS_x86_64_pc_windows_msvc}"
export CXXFLAGS_x86_64_pc_windows_msvc="$xwin_cflags /EHsc${CXXFLAGS_x86_64_pc_windows_msvc:+ $CXXFLAGS_x86_64_pc_windows_msvc}"

export CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER="lld-link"
xwin_rustflags="-L native=$XWIN_DIR/crt/lib/x86_64 -L native=$XWIN_DIR/sdk/lib/um/x86_64 -L native=$XWIN_DIR/sdk/lib/ucrt/x86_64 -C target-feature=+crt-static"
export CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS="$xwin_rustflags${CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS:+ $CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS}"

cargo_args=(
    "$mode"
    --locked
    --target "$TARGET"
    --bin modtrak
)

if [[ "$profile" == "release" ]]; then
    cargo_args+=(--release)
fi

if [[ -z "$with_openmpt" ]]; then
    cargo_args+=(
        --no-default-features
        --features backend-xmp,backend-replayers,backend-soundfont,backend-ymfmidi
    )
fi

if ((${#extra_args[@]} > 0)); then
    cargo_args+=("${extra_args[@]}")
fi

repo_root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$repo_root"

cargo "${cargo_args[@]}"

if [[ "$mode" == "build" ]]; then
    out_exe="target/$TARGET/$profile/modtrak.exe"
    printf 'Built %s\n' "$out_exe"
fi
