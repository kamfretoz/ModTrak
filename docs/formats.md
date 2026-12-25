# Format Support and Limits

## Tracker modules

`Tracker` (`src/audio/tracker.rs`) dispatches MOD, XM, S3M, IT, and extended tracker formats across six engines (`OpenMPT`, `LibXmp`, `PT2`, `FT2`, `ST3`, `IT2`) via `src/audio/registry.rs`. User media under `samples/` is local and not redistributable; adapter PCM captures decoder output rather than physical audio hardware.

Tracker file reads enforce a 64 MiB regular-file cap in `src/audio/read.rs`. Invalid files and seek positions return typed errors. Seeking supports exact `(order, row)` jumps across all 6 tracker backends as well as `seek(seconds)`. Order, pattern row grids, and per-channel `Est VU` come from the active tracker backend. See `src/audio/{read,tracker,registry}.rs`.

## Compressed Archives & Amiga Naming

ModTrak detects 68+ tracker extensions (`.oxm`, `.mptm`, `.stm`, `.mtm`, `.med`, `.okt`, `.669`, `.far`, `.ult`, `.ptm`, `.amf`, `.ams`, `.dbm`, `.dmf`, `.dsm`, `.mdl`, `.mo3`, `.psm`, `.umx`, etc.), Amiga prefix conventions (`mod.*`, `xm.*`, `s3m.*`, `it.*`, `med.*`, `okt.*`, `fc.*`), and compressed/archived modules (`.zip`, `.gz`, `.bz2`, `.xz`, `.lha`, `.lzh`, `.mdz`, `.xmz`, `.s3z`, `.itz`, `.pp`, plus MMCMP-packed `.it`), depacked in bounded memory (`<= 64 MiB`) via `libxmp`'s built-in depackers.

## MIDI and SoundFont

MIDI playback uses `midly` and `rustysynth-ext` with a user-supplied `.sf2`/`.sf3` SoundFont (`src/audio/midi/mod.rs`, `src/audio/midi/smf.rs`); no SoundFont is bundled or downloaded. Playing a `.mid`/`.midi` entry without a selected bank opens the Browse/Path SoundFont picker (`b` opens it anytime).

- Picker directory listings show directories and case-insensitive `.sf2` files only, starting from the accepted bank's parent, else Library cwd, else process cwd.
- Path input tries literal path relative to displayed base, trimmed input, `~/` home expansion, and stripping one matching outer quote pair before failing. No shell or glob expansion occurs.
- Validating on the playback worker preserves any previously accepted bank if validation fails or `Esc` cancels. Switching banks mid-MIDI hot-swaps in place while preserving playback position and play/pause state. Pressing `F2` in the picker inspects the MIDI score in Patterns (`Roll` / `Notes`) without playback.

SMF preflight (`src/audio/midi/smf.rs`) accepts types 0 and 1 with positive PPQN timing only (type 0 must have one track; type 2, SMPTE division, zero PPQN, and corrupt headers return `SmfError`). Limits are 64 MiB for MIDI files and 512 MiB for SF2 banks (file limits, not peak synthesizer RAM).

Playback includes up to a 2-second release tail (`TAIL_SECONDS = 2`) with a linear fade over the final 10 ms (`FADE_SECONDS = 0.01`). Displayed MIDI note bars represent key-held note-on/off intervals, not SF2 sustain or release energy. Common channel messages (notes, program/bank changes, controllers, sustain, pitch bend) go through RustySynth; SysEx and device-specific extensions are unsupported.

## MIDI seeking

`MidiPlayback::seek` advances `FastForwardState` (channel controller/program/pitch/bank state) without audio rendering up to `target - 2s` (`PREROLL_SECONDS = 2`), then renders only the final 2-second pre-roll through RustySynth before resuming output, checking cancellation every 1024 events or frames.

## Game Consoles and Chiptunes (`crates/modtrak-backend-chip`)

ModTrak plays classic 8-bit/16-bit computer and Big 3 console chiptunes with live register telemetry, real per-voice muting, and per-voice oscilloscope taps:

- **Sega Mega Drive / Genesis & Master System (`.vgm`, `.vgz`):** Emulates `YM2612` (OPN2 4-op FM + DAC) and `YM2413` (OPLL) via vendored `ymfm` alongside a pure-Rust `SN76489` PSG with Game Gear stereo (`0x4F`), `flate2` gzip decompression for `.vgz`, native loop tags, and English/Japanese GD3 metadata (`Alt+G` toggle when Japanese tags exist).
- **NES / Famicom (`.nsf`, `.nsfe`):** Executes `NSF`/`NSFe` 6502 drivers on `mos6510` with an in-tree 2A03 APU (Pulse 1 & 2 with sweep, Triangle, LFSR Noise, AC-coupled DMC), bankswitching, expansion detection, and NSFe track labels + per-subsong durations (`< 4.0s` auto-skip support).
- **SNES (`.spc`, `.rsn`):** Emulates the Sony S-SMP / S-DSP (`snes-apu`) at 32 kHz with linear resampling to output rate, ID666 + `xid6` metadata and fade tags, BRR per-voice mute/scopes, echo-bus telemetry, and `.rsn` RAR set browsing via `unarc-rs`.
