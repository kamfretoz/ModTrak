# ModTrak Features & Functionality

**ModTrak** is a terminal-based tracker module, chiptune, and Standard MIDI music player written in Rust (`1.100.0`, `edition = "2024"`) with Ratatui. Audio decoding, library/playlist/archive I/O, FFT analysis, and terminal rendering run on separate threads so disk and decoder work do not stall playback or UI updates.

---

## 1. Supported Formats & Audio Engines

- **Tracker Modules (6 engines):** Plays `MOD`, `XM`, `S3M`, `IT`, and 68+ extended tracker formats (plus Amiga prefix naming like `mod.*`, `xm.*`, `fc.*`) using `libopenmpt`, `libxmp`, or standalone `pt2`/`ft2`/`st3`/`it2` replayers, with live engine hot-swapping (`Alt+E`) and A/B engine comparison (`Alt+A`).
- **Compressed & Browsable Archives:** Depacks single-module compressed files (`.gz`, `.bz2`, `.xz`, `.mdz`, `.xmz`, `.s3z`, `.itz`, `.pp`, MMCMP-packed `.it`) and browses multi-file retro archives (`.zip`, `.tar`, `.7z`, `.rar`, `.lha`/`.lzh`, `.lzx`, `.arj`, `.zoo`, `.arc`, `.adf`, `.d64`/`.t64`, `.atr`) directly inside `Files`.
- **Standard MIDI (Types 0 & 1):** Synthesized via `rustysynth-ext` (`.sf2` / `.sf3` SoundFonts) or `ymfmidi` (OPL3 FM), plus hardware MIDI input/output port routing via `midir`.
- **Chiptunes & Retro Consoles (`modtrak-backend-chip`):**
  - C64 SID (`PSID`/`RSID` + HVSC songlengths and silence timeout)
  - Amiga AHX / HivelyTracker (`.ahx`, `.hvl`)
  - PC / AdLib OPL2/OPL3 (`.dro`, `.cmf`, `.hsc`, `.rad`, `.wlf`, `.imf`)
  - Sega Mega Drive / Genesis & Master System (`.vgm`, `.vgz`, with English/Japanese GD3 tags)
  - NES / Famicom (`.nsf`, `.nsfe`)
  - SNES (`.spc`, `.rsn` sets)
  - Atari ST (`.ym`, `.sndh`)
- **Subsongs & Seeking:** Multi-subsong support (with optional short-subsong auto-skip) and exact `(order, row)` seeking across tracker backends.

---

## 2. Terminal User Interface (TUI)

- **Four-Tab Layout:**
  1. **Library:** `Files` / `Library`, `Queue`, and `Playlists` sub-views with dual-list split mode (`Files <-> Queue` or `Playlists <-> Queue` via `w`), inline filtering (`/`), SQLite-backed library sources, favorites (`*`), and grouping (`All`/`Format`/`Favs`/`Recent`).
  2. **Visualizer:** Real-time audio visualizations.
  3. **Patterns:** Live tracker pattern/order grid, MIDI piano roll/notes, chip register monitor, and sample/instrument inspector.
  4. **Settings:** Themes, layout/density, output device, DSP/loudness, MIDI ports, and accessibility options.
- **Pinned Header Deck:** Braille/ASCII/pixel XY stereo phase scope, active track metadata, and logo on terminals `>= 80x22` (`d` toggles).
- **Graphics, Themes & Accessibility:** Kitty, Sixel, and iTerm2 inline graphics with half-block/Braille/ASCII fallbacks; four built-in themes (`Classic`, `RetroWave`, `Vaporwave`, `Cyberpunk`) plus custom TOML palettes; transparent background, ANSI256, Safe Glyphs, reduced motion, clickable mouse UI, and configurable `keymap` bindings.
- **Overlays:** Track Info modal / docked File Info (`i`/`I`), Help (`?`), Logs (`F12`), Bookmarks & Loops, SoundFont picker (`b`), and Export dialog (`E`).

---

## 3. Real-Time Audio Visuals

Driven by a shared 2048-point Hann FFT / 1024-hop analyzer, per-channel PCM ring taps, and engine telemetry:
- `Oscilloscope` (`t` trigger toggle, `S` scale 1x/2x/4x, `c`/`C`/`0` channel isolation)
- `Spectrum` (`Up`/`Down` frequency range, `c`/`C`/`0` channel isolation)
- `Spectrogram` (same channel source)
- `Levels`
- `Phase` (circular waveform)
- `NoteDots` (live pitch activity across tracker, chip, and MIDI)

Channel isolation and note lanes appear only when the active engine reports real per-channel data.

---

## 4. Live Mixing, DSP & Pattern Tools

- **Channel Controls:** Per-channel Mute, Solo, and Unmute (`M`/`S`/`U`, `Alt+1..8`, or mouse click).
- **Tracker DSP:** Stereo separation, interpolation/resampler mode, Amiga Paula/LED filter, PAL/NTSC timing, and volume ramping.
- **Master DSP & Loudness:** EBU-style loudness normalization (cached in SQLite `cache.db`), 3-band Master EQ, Master Reverb, and Master Chorus.
- **Live Tempo, Pitch & Loops:** Tempo/pitch controls (`Alt+[`/`]`/`-`/`+`/`0`), A-B loop (`{`/`}`/`\`), pattern/order loop (`Alt+L`), and persisted bookmarks/loop regions (`data.db`).
- **Inspector & Audition:** `F6` cycles Pattern, Samples, Instruments, and Message views (or MIDI Roll/Notes) with QWERTY piano auditioning, pattern density cycling (`F`), `GLOBAL` command lane, and live active-instrument pane.

---

## 5. CLI, Remote Control, Export & OS Integration

- **Remote IPC Control:** `play`, `pause`, `stop`, `next`, `prev`, `seek`, `volume`, `mute`, `repeat`, `shuffle`, `subsong`, `enqueue`, `status [--json]`, `quit`.
- **Offline Rendering & Ripping:**
  - `modtrak render`: Single-file, batch/recursive (`--jobs`), stdout raw PCM (`-o -`), and `--stems` export to **WAV (16-bit PCM / 32-bit float)**, **FLAC**, **Ogg Vorbis**, **Opus (48 kHz)**, or **Raw PCM**.
  - `modtrak rip`: Extract embedded module samples to `.wav`.
- **Diagnostics & Shell Integration:** `info`, `probe`, `playlist <list|show|rename|delete|import|export>` (`.m3u`/`.m3u8`/`.pls`), `paths`, `devices`, and shell `completions` (`bash`, `zsh`, `fish`, `powershell`, `elvish`).
- **System Integration:** Linux MPRIS, Windows SMTC, macOS Now Playing, desktop alerts, sleep timer, and pause-when-unfocused.
