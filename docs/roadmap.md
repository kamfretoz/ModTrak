# ModTrak Feature Roadmap

A 6-tier roadmap ordered from easiest to hardest. All work preserves ModTrak's multi-threaded zero-stall architecture, lock-free audio callback, strict workspace lints (`unwrap_used = "deny"`, `expect_used = "deny"`), and permissive licensing (`deny.toml`).

## Confirmed Architecture Decisions

1. **Licensing (Tier 6 engines):** Strict MIT/BSD for all in-tree and Cargo dependencies. Furnace (`.fur`), TFMX, Future Composer, AY, SAP, and HES use clean-room permissive implementations; UADE (`uade123`) and Roland MT-32 (`libmt32emu`) are supported only via optional external runtime bridges when installed on the host.
2. **Online integrations (Discord RPC, ListenBrainz/Last.fm scrobbling):** Compiled into the default build, disabled by default in `settings.toml` until the user turns them on.
3. **Database migrations (batched):**
   - `data.db` `v2 -> v3`: add `play_count`, `total_listen_secs`, `content_hash` to `track_user_data`, plus `track_tags`, `track_mute_presets`, `smart_playlists`, and `midi_cc_bindings`.
   - `cache.db` `v5 -> v6`: add `library_track_meta` + FTS5 `library_fts` (author, chip, tracker, sample names, song message) and `track_waveforms` (compact 128-bin peak envelopes).

---

## Tier 1 — Quick Wins (Items 1–11)

- [x] **1. Output Dithering & Live Loop Count / Fadeout Duration** (`dither` ctl + 16-bit TPDF export dither; configurable live loop count and fadeout seconds in `TrackerDspConfig`)
- [x] **2. Amiga Panning Presets & Quick L/R Swap** (`stereo_swap` in `MasterDspChain` + Amiga separation/panning presets)
- [x] **3. Hex vs. Decimal Row Numbers & Custom Beat/Bar Highlighting** (toggle hex/decimal row labels and configurable rows-per-beat / rows-per-measure in pattern grid)
- [x] **4. Embedded Channel Names & Pattern Names** (`openmpt_module_get_channel_name` / `get_pattern_name` displayed in pattern headers and order banner)
- [x] **5. True Stereo Per-Channel VU Meters (L/R)** (`openmpt_module_get_current_channel_vu_left` / `_right` rendered as L/R sidebar meters)
- [x] **6. External OPL / FM Patch Banks (`.wopl`, `.op2`, `.ad`, `.opl`, `.tmb`)** (user-selected patch bank path loaded into `OPLPlayer::loadPatches`)
- [x] **7. `modtrak render --all-subsongs` & Custom Mix Export** (batch render every subsong; optional `--mute-mask` and TUI export toggle honoring active mutes)
- [x] **8. CLI Pattern Dump (`modtrak dump-patterns`) & Module Diagnostics** (plain text/JSON pattern dump; unused pattern/sample/instrument detection and loop target reporting)
- [x] **9. `modtrak rip --sfz`** (emit DAW-ready `.sfz` instrument mappings alongside ripped `.wav` samples)
- [x] **10. `.nfo` / `file_id.diz` Sidecar & Archive Art Viewer** (CP437 ANSI/ASCII release notes from folders and archives in Track Info)
- [x] **11. PNG "Track Card" / VFD Postcard Snapshot** (zero-dep RGBA PNG encoder using `flate2` + `crc32fast` exporting VFD/track postcard via `tiny-skia`)

## Tier 2 — Audio DSP, Hardware Tweaks & Streaming Pipelines (Items 12–18)

- [x] **12. BS2B Headphone Crossfeed** (2-filter Bauer crossfeed presets in `MasterDspChain`)
- [x] **13. Retro Output Color Profiles** (Cassette/VHS wow+flutter+saturation, 8-bit Sound Blaster ZOH bitcrusher, CRT TV / Game Boy speaker biquad filters)
- [x] **14. Tape Varispeed & Vinyl Brake** (master output fractional resampler `0.5x..=2.0x` across all formats + spin-down deceleration on Pause/Stop)
- [x] **15. Per-Chip Hardware Overrides** (SID 6581/8580 + clock + filter + DigiBoost; SNES Gaussian BRR + Echo mute; NES clock + expansion mix)
- [x] **16. Event-Streaming IPC (`modtrak watch --json`)** (persistent push-based JSON-lines IPC stream for Waybar/Polybar/tmux/OBS)
- [x] **17. Mixtape / Album Export with CUE Sheet** (gapless playlist render to single FLAC/WAV/Opus with `.cue` sheet and chapters)
- [x] **18. Live Mixdown Recording (`REC` Toggle + VFD Lamp)** (lock-free post-DSP ring tap to background WAV/FLAC writer + VFD `REC` indicator)

## Tier 3 — UX Overlays, Power-User Navigation & Interactive Modes (Items 19–26)

- [x] **19. Command Palette (`Ctrl+P` / `:`)** (fuzzy action, theme, visual, playlist, bookmark, and track launcher)
- [x] **20. Mini-Player / Compact Pane Mode** (3–5 row minimal shell mode for small splits)
- [x] **21. Hidden / Unused Pattern Browser & Pattern-Wide Search** (raw Pattern ID view + `/` search across notes, instruments, and effects)
- [x] **22. Order-List Structure Map, Queue Next Order & Single-Row Stepping** (clickable order strip, row-0 queued jump, paused single-row audition)
- [x] **23. MIDI Synth A/B Compare & Live Patch Browser / Channel Re-Voicing** (extend `Alt+A` to SoundFont A / SoundFont B / OPL3; preset audition and per-channel program override)
- [x] **24. Archive "Discovery Radio" (Timed Sampler Mode)** (timed clip window with intro skip, smooth fades, and one-key Keep/Star)
- [x] **25. "I'm Feeling Lucky" Random Picker & Blind ABX Test Mode** (one-key random track picker from library/queue + blind `A`/`B`/`X` comparison with binomial p-value)
- [x] **26. USB MIDI Controller Mapping ("MIDI Learn")** (bind MIDI CC knobs/faders/pads to volume, EQ, FX, transport, and mutes)

## Tier 4 — Deep Visualizers, Mixer & Library Intelligence (Items 27–34)

- [x] **27. Channel Mixer Subview & Saved Mute Presets** (per-channel volume/pan/finetune faders using existing `openmpt_ffi` hooks + `data.db` presets)
- [x] **28. Live 88-Key Piano / Synth Keyboard Strip** (channel-colored keyboard across trackers, MIDI, and chips with click-to-audition)
- [x] **29. Live Chromagram & Chord/Key Detector** (12-pitch-class wheel + real-time chord and key recognition)
- [x] **30. Vintage Hi-Fi & Demoscene Visualizers** (1970s Analog Glass VU needles, Nixie + EM84 Magic-Eye tube, beat-synced copperbars/plasma/Lissajous)
- [x] **31. Waveform Scrubber Bar** (cached peak-envelope progress bar with loop and bookmark pins)
- [x] **32. Deep Metadata & Embedded Text Indexing (`cache.db` v6 + FTS5)** (structured search: `chip:`, `author:`, `ch:`, `sample:`, `msg:`)
- [x] **33. Play Counts, Tags, Stats, Smart Playlists & Duplicate Finder (`data.db` v3)** (listening stats overlay, `#tags`, dynamic playlists, hash dedup)
- [x] **34. Optional Discord Rich Presence & ListenBrainz / Last.fm Scrobbling** (compiled in default build, off by default in settings, offline scrobble queue)

## Tier 5 — Deep Engine Instrumentation, Diffing & Export Pipelines (Items 35–40)

- [x] **35. Live Sample Playhead, Envelope Cursors & Active NNA Virtual Voices** (`MODTRAK_PATCH` telemetry hooks animating waveform playheads, envelope dots, and IT virtual voices)
- [x] **36. Sample/Instrument Inspector Beyond LibXmp + Full Instrument Audition** (OpenMPT asset extraction + SNES BRR samples + `interactive.play_note` keymap audition)
- [x] **37. Gapless Playback & Optional Crossfade** (pre-warmed next-track worker slot + equal-power crossfade)
- [x] **38. Engine Null-Test (`A - B` Diff Mode & CLI `modtrak diff`)** (lockstep dual-engine comparison with live difference audio and CLI divergence report)
- [x] **39. Tracker / Chip to Standard MIDI (`.mid`) Export** (Type-1 SMF export via `midly`)
- [x] **40. Headless Oscilloscope / VFD Video Export** (`modtrak render-video` piping frame-locked `tiny-skia` RGBA + PCM to `ffmpeg`)

## Tier 6 — New Format Parsers, Emulators & Major Backends (Items 41–46)

- [x] **41. Classic DOS Game MIDI Containers & Karaoke (`.mus`, `.xmi`, `.hmi`, `.hmp`, `.kar`)** (pure-Rust SMF converters + synced `.kar` lyrics)
- [x] **42. ZX Spectrum / Amstrad CPC AY Formats (`.ay`, `.pt3`, `.vtx`, `.psg`)** (built on in-tree `ym2149-common`)
- [x] **43. Atari 8-bit POKEY (`.sap`)** (pure-Rust POKEY emulator on in-tree `mos6510`)
- [x] **44. PC Engine / TurboGrafx-16 (`.hes`)** (HuC6280 CPU + 6-channel wavetable PSG)
- [x] **45. Furnace Tracker (`.fur`)** (clean-room MIT parser + sequencer driving in-tree chip cores)
- [x] **46. Amiga 68k Custom Formats (TFMX, Future Composer…) & Roland MT-32** (standalone MIT/BSD TFMX/FC replayers + optional runtime bridges to system `uade123` / `libmt32emu`)
