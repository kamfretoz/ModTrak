pub mod midi {
    //! Read-only MIDI key-held spans. Sustain, SF2 release and reverb are not note bars.

    use std::{collections::VecDeque, path::Path};

    use midly::{MetaMessage, MidiMessage, TrackEventKind};
    use thiserror::Error;

    use crate::{
        audio::midi::smf::{self, MIDI_LIMIT, SmfError},
        audio::read,
    };

    const NOTE_LIMIT: usize = 200_000;
    const META_EVENT_LIMIT: usize = 16_384;
    const BAR_LINE_LIMIT: usize = 16_384;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum MidiMode {
        Gm,
        Gs,
        Xg,
    }

    impl MidiMode {
        pub const fn label(self) -> &'static str {
            match self {
                Self::Gm => "GM",
                Self::Gs => "GS",
                Self::Xg => "XG",
            }
        }
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct TempoPoint {
        pub seconds: f64,
        pub bpm: f64,
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct TimeSigPoint {
        pub seconds: f64,
        pub num: u8,
        pub denom: u8,
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct ProgramChangePoint {
        pub seconds: f64,
        pub channel: u8,
        pub program: u8,
        pub bank_msb: u8,
        pub bank_lsb: u8,
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct CcPoint {
        pub seconds: f64,
        pub channel: u8,
        pub cc: u8,
        pub value: u8,
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct PitchBendPoint {
        pub seconds: f64,
        pub channel: u8,
        pub bend: i16,
    }

    #[derive(Clone, Debug, PartialEq)]
    pub struct SysExEventPoint {
        pub seconds: f64,
        pub description: String,
    }

    #[derive(Clone, Debug, PartialEq)]
    pub struct TextEventPoint {
        pub seconds: f64,
        pub text: String,
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct BarLine {
        pub seconds: f64,
        pub bar: u32,
        pub is_bar: bool,
    }

    #[derive(Debug, Error)]
    pub enum TimelineError {
        #[error(transparent)]
        File(#[from] read::FileError),
        #[error("invalid MIDI header or timing")]
        InvalidHeader,
        #[error("unsupported MIDI format {0}; only SMF 0/1 are supported")]
        UnsupportedFormat(u16),
        #[error("unsupported MIDI SMPTE timing; positive PPQN is required")]
        UnsupportedTiming,
        #[error("MIDI parser: {0}")]
        Parse(#[from] midly::Error),
        #[error("MIDI timeline indexing cancelled")]
        Cancelled,
    }

    impl From<SmfError> for TimelineError {
        fn from(error: SmfError) -> Self {
            match error {
                SmfError::InvalidHeader => Self::InvalidHeader,
                SmfError::UnsupportedFormat(format) => Self::UnsupportedFormat(format),
                SmfError::UnsupportedTiming => Self::UnsupportedTiming,
                SmfError::Parse(err) => Self::Parse(err),
                SmfError::Cancelled => Self::Cancelled,
            }
        }
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Note {
        pub start_seconds: f64,
        pub end_seconds: f64,
        pub pitch: u8,
        /// MIDI channel 0..=15; display as channel + 1.
        pub channel: u8,
        pub velocity: u8,
    }

    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Diagnostics {
        pub truncated: bool,
        pub unmatched_note_offs: u64,
        pub dangling_notes: u64,
    }

    /// Immutable, onset-sorted index. Build off the UI and audio callback threads.
    pub struct MidiTimeline {
        notes: Vec<Note>,
        max_end_prefix: Vec<f64>,
        duration_seconds: f64,
        diagnostics: Diagnostics,
        tempos: Vec<TempoPoint>,
        time_sigs: Vec<TimeSigPoint>,
        programs: Vec<ProgramChangePoint>,
        ccs: Vec<CcPoint>,
        pitch_bends: Vec<PitchBendPoint>,
        sysex_events: Vec<SysExEventPoint>,
        lyrics: Vec<TextEventPoint>,
        track_names: Vec<(usize, String)>,
        bars: Vec<BarLine>,
        midi_mode: Option<MidiMode>,
        loop_points: Option<smf::MidiLoopPointsSeconds>,
        channel_used_mask: u16,
        pitch_range: Option<(u8, u8)>,
    }

    impl MidiTimeline {
        /// Load the same bounded regular-file contract as MIDI playback.
        pub fn open(
            path: &Path,
            continue_indexing: impl FnMut() -> bool,
        ) -> Result<Self, TimelineError> {
            let bytes = read::read_bounded_regular(path, MIDI_LIMIT)?;
            Self::parse(&bytes, continue_indexing)
        }

        /// Parse SMF type 0/1 with positive PPQN; callback may cancel obsolete indexing.
        pub fn parse(
            bytes: &[u8],
            mut continue_indexing: impl FnMut() -> bool,
        ) -> Result<Self, TimelineError> {
            let normalized = crate::audio::midi::containers::normalize_to_smf(bytes);
            let parsed = smf::parse_smf(&normalized, &mut continue_indexing)?;
            let mut active: Vec<VecDeque<usize>> = (0..16 * 128).map(|_| VecDeque::new()).collect();
            let mut notes = Vec::<Note>::new();
            let mut diagnostics = Diagnostics::default();
            let mut tempos = vec![TempoPoint {
                seconds: 0.0,
                bpm: 120.0,
            }];
            let mut time_sigs = vec![TimeSigPoint {
                seconds: 0.0,
                num: 4,
                denom: 4,
            }];
            let mut programs = Vec::<ProgramChangePoint>::new();
            let mut ccs = Vec::<CcPoint>::new();
            let mut pitch_bends = Vec::<PitchBendPoint>::new();
            let mut sysex_events = Vec::<SysExEventPoint>::new();
            let mut lyrics = Vec::<TextEventPoint>::new();
            let mut track_names = Vec::<(usize, String)>::new();
            let mut bank_msb = [0_u8; 16];
            let mut bank_lsb = [0_u8; 16];
            let mut midi_mode = None;
            let mut loop_scanner = smf::MidiLoopScanner::default();
            let mut channel_used_mask = 0_u16;
            let mut raw_tempo_changes: Vec<(u64, f64, u32)> = Vec::new();
            let mut raw_time_sigs: Vec<(u64, u8, u8)> = Vec::new();

            let duration_seconds =
                smf::walk_timed_events_with_meta(&parsed, &mut continue_indexing, |ev| {
                    let seconds = ev.seconds;
                    loop_scanner.feed(seconds, &ev.kind);
                    match ev.kind {
                        TrackEventKind::Midi { channel, message } => {
                            let ch = channel.as_int();
                            match message {
                                MidiMessage::NoteOn { key, vel } => {
                                    let velocity = vel.as_int();
                                    let pitch = key.as_int();
                                    let queue =
                                        &mut active[usize::from(ch) * 128 + usize::from(pitch)];
                                    if velocity != 0 {
                                        channel_used_mask |= 1_u16 << (ch & 0x0F);
                                        if notes.len() == NOTE_LIMIT {
                                            diagnostics.truncated = true;
                                        } else {
                                            queue.push_back(notes.len());
                                            notes.push(Note {
                                                start_seconds: seconds,
                                                end_seconds: seconds,
                                                pitch,
                                                channel: ch,
                                                velocity,
                                            });
                                        }
                                    } else if let Some(note_index) = queue.pop_front() {
                                        notes[note_index].end_seconds = seconds;
                                    } else {
                                        diagnostics.unmatched_note_offs += 1;
                                    }
                                }
                                MidiMessage::NoteOff { key, .. } => {
                                    let queue = &mut active
                                        [usize::from(ch) * 128 + usize::from(key.as_int())];
                                    if let Some(note_index) = queue.pop_front() {
                                        notes[note_index].end_seconds = seconds;
                                    } else {
                                        diagnostics.unmatched_note_offs += 1;
                                    }
                                }
                                MidiMessage::ProgramChange { program } => {
                                    if programs.len() < META_EVENT_LIMIT {
                                        let idx = usize::from(ch & 0x0F);
                                        programs.push(ProgramChangePoint {
                                            seconds,
                                            channel: ch,
                                            program: program.as_int(),
                                            bank_msb: bank_msb[idx],
                                            bank_lsb: bank_lsb[idx],
                                        });
                                    }
                                }
                                MidiMessage::Controller { controller, value } => {
                                    let cc = controller.as_int();
                                    let val = value.as_int();
                                    let idx = usize::from(ch & 0x0F);
                                    if cc == 0 {
                                        bank_msb[idx] = val;
                                    } else if cc == 32 {
                                        bank_lsb[idx] = val;
                                    } else if matches!(cc, 1 | 7 | 10 | 11 | 64 | 71 | 74 | 91 | 93)
                                        && ccs.len() < META_EVENT_LIMIT
                                    {
                                        ccs.push(CcPoint {
                                            seconds,
                                            channel: ch,
                                            cc,
                                            value: val,
                                        });
                                    }
                                }
                                MidiMessage::PitchBend { bend }
                                    if pitch_bends.len() < META_EVENT_LIMIT =>
                                {
                                    let centered = (i32::from(bend.0.as_int()) - 8192) as i16;
                                    pitch_bends.push(PitchBendPoint {
                                        seconds,
                                        channel: ch,
                                        bend: centered,
                                    });
                                }
                                _ => {}
                            }
                        }
                        TrackEventKind::Meta(meta) => match meta {
                            MetaMessage::Tempo(val) => {
                                let us = val.as_int().max(1);
                                let bpm = 60_000_000.0 / f64::from(us);
                                if tempos.len() < META_EVENT_LIMIT {
                                    tempos.push(TempoPoint { seconds, bpm });
                                }
                                if raw_tempo_changes.len() < META_EVENT_LIMIT {
                                    raw_tempo_changes.push((ev.tick, seconds, us));
                                }
                            }
                            MetaMessage::TimeSignature(num, den_pow, _, _) => {
                                let denom =
                                    1_u8.checked_shl(u32::from(den_pow)).unwrap_or(4).max(1);
                                let num = num.max(1);
                                if time_sigs.len() < META_EVENT_LIMIT {
                                    time_sigs.push(TimeSigPoint {
                                        seconds,
                                        num,
                                        denom,
                                    });
                                }
                                if raw_time_sigs.len() < META_EVENT_LIMIT {
                                    raw_time_sigs.push((ev.tick, num, denom));
                                }
                            }
                            MetaMessage::Lyric(raw)
                            | MetaMessage::Marker(raw)
                            | MetaMessage::Text(raw)
                                if lyrics.len() < META_EVENT_LIMIT =>
                            {
                                let text = String::from_utf8_lossy(raw)
                                    .trim_start_matches(['/', '\\'])
                                    .trim()
                                    .to_owned();
                                if !text.is_empty() && !text.starts_with('@') {
                                    lyrics.push(TextEventPoint { seconds, text });
                                }
                            }
                            MetaMessage::TrackName(raw) if track_names.len() < 128 => {
                                let name = String::from_utf8_lossy(raw).trim().to_owned();
                                if !name.is_empty()
                                    && !track_names.iter().any(|(t, _)| *t == ev.track)
                                {
                                    track_names.push((ev.track, name));
                                }
                            }
                            _ => {}
                        },
                        TrackEventKind::SysEx(data) => {
                            if let Some(mode) = detect_sysex_mode(data) {
                                midi_mode = Some(mode);
                            }
                            if sysex_events.len() < META_EVENT_LIMIT {
                                sysex_events.push(SysExEventPoint {
                                    seconds,
                                    description: describe_sysex(data),
                                });
                            }
                        }
                        TrackEventKind::Escape(_) => {}
                    }
                })?;
            // Dangling key presses close at the global score end, including trailing silent tracks.
            for queue in active {
                for index in queue {
                    notes[index].end_seconds = duration_seconds;
                    diagnostics.dangling_notes += 1;
                }
            }
            debug_assert!(
                notes
                    .windows(2)
                    .all(|w| w[0].start_seconds <= w[1].start_seconds)
            );
            let mut max_end_prefix = Vec::with_capacity(notes.len());
            let mut max_end = 0.0_f64;
            let mut melodic_hist = [0u32; 128];
            let mut melodic_total = 0u32;
            let mut any_range: Option<(u8, u8)> = None;
            for note in &notes {
                max_end = max_end.max(note.end_seconds);
                max_end_prefix.push(max_end);
                any_range = Some(match any_range {
                    Some((lo, hi)) => (lo.min(note.pitch), hi.max(note.pitch)),
                    None => (note.pitch, note.pitch),
                });
                if note.channel != 9 {
                    melodic_hist[usize::from(note.pitch & 0x7F)] += 1;
                    melodic_total += 1;
                }
            }
            let pitch_range = percentile_pitch_range(&melodic_hist, melodic_total).or(any_range);
            let bars = build_bar_lines(&tempos, &time_sigs, duration_seconds);
            let loop_points = loop_scanner.finish(duration_seconds);
            Ok(Self {
                notes,
                max_end_prefix,
                duration_seconds,
                diagnostics,
                tempos,
                time_sigs,
                programs,
                ccs,
                pitch_bends,
                sysex_events,
                lyrics,
                track_names,
                bars,
                midi_mode,
                loop_points,
                channel_used_mask,
                pitch_range,
            })
        }

        pub fn notes(&self) -> &[Note] {
            &self.notes
        }
        pub const fn duration_seconds(&self) -> f64 {
            self.duration_seconds
        }
        pub const fn diagnostics(&self) -> Diagnostics {
            self.diagnostics
        }
        pub const fn midi_mode(&self) -> Option<MidiMode> {
            self.midi_mode
        }
        pub const fn loop_points(&self) -> Option<smf::MidiLoopPointsSeconds> {
            self.loop_points
        }
        pub const fn channel_used_mask(&self) -> u16 {
            self.channel_used_mask
        }
        pub const fn pitch_range(&self) -> Option<(u8, u8)> {
            self.pitch_range
        }

        /// Builds a fast full-track velocity-energy envelope (`0..=255`) for the transport seekbar.
        pub fn waveform_envelope(&self, buckets: usize) -> Vec<u8> {
            let mut out = vec![0_u8; buckets];
            if buckets == 0
                || !self.duration_seconds.is_finite()
                || self.duration_seconds <= 0.0
                || self.notes.is_empty()
            {
                return out;
            }
            let mut energy = vec![0.0_f32; buckets];
            let inv_dur = buckets as f64 / self.duration_seconds;
            let mut max_e = 0.0_f32;
            for note in &self.notes {
                let s = note.start_seconds.max(0.0);
                let e = note.end_seconds.max(s).min(self.duration_seconds);
                let b0 = ((s * inv_dur).floor() as usize).min(buckets - 1);
                let b1 = ((e * inv_dur).floor() as usize).min(buckets - 1);
                let v = f32::from(note.velocity.max(1)) / 127.0;
                for slot in &mut energy[b0..=b1] {
                    *slot += v;
                    if *slot > max_e {
                        max_e = *slot;
                    }
                }
            }
            if max_e <= 1e-6 {
                return out;
            }
            // Mild sqrt compression so quiet passages stay visible alongside dense chords.
            let inv_max = 1.0 / max_e;
            for (dst, val) in out.iter_mut().zip(energy) {
                if val > 0.0 {
                    *dst = (((val * inv_max).sqrt().clamp(0.0, 1.0)) * 255.0).round() as u8;
                }
            }
            out
        }

        pub fn tempo_at(&self, seconds: f64) -> f64 {
            let idx = self.tempos.partition_point(|t| t.seconds <= seconds);
            self.tempos[idx.saturating_sub(1)].bpm
        }

        pub fn time_sig_at(&self, seconds: f64) -> (u8, u8) {
            let idx = self.time_sigs.partition_point(|t| t.seconds <= seconds);
            let ts = self.time_sigs[idx.saturating_sub(1)];
            (ts.num, ts.denom)
        }

        pub fn channel_program_at(&self, channel: u8, seconds: f64) -> Option<(u8, u8, u8)> {
            let upto = self.programs.partition_point(|p| p.seconds <= seconds);
            self.programs[..upto]
                .iter()
                .rev()
                .find(|p| p.channel == channel)
                .map(|p| (p.program, p.bank_msb, p.bank_lsb))
        }

        pub fn channel_cc_at(&self, channel: u8, cc: u8, seconds: f64) -> Option<u8> {
            let upto = self.ccs.partition_point(|c| c.seconds <= seconds);
            self.ccs[..upto]
                .iter()
                .rev()
                .find(|c| c.channel == channel && c.cc == cc)
                .map(|c| c.value)
        }

        pub fn channel_pitch_bend_at(&self, channel: u8, seconds: f64) -> i16 {
            let upto = self.pitch_bends.partition_point(|p| p.seconds <= seconds);
            self.pitch_bends[..upto]
                .iter()
                .rev()
                .find(|p| p.channel == channel)
                .map_or(0, |p| p.bend)
        }

        pub fn ccs(&self) -> &[CcPoint] {
            &self.ccs
        }

        pub fn sysex_events(&self) -> &[SysExEventPoint] {
            &self.sysex_events
        }

        pub fn active_polyphony_at(&self, seconds: f64) -> usize {
            self.viewport(seconds, seconds + 1e-6)
                .filter(|n| n.start_seconds <= seconds && seconds < n.end_seconds)
                .count()
        }

        pub fn lyric_at(&self, seconds: f64) -> Option<&str> {
            let upto = self.lyrics.partition_point(|l| l.seconds <= seconds);
            let last = upto.checked_sub(1).and_then(|i| self.lyrics.get(i))?;
            (seconds - last.seconds <= 8.0).then_some(last.text.as_str())
        }

        pub fn lyrics(&self) -> &[TextEventPoint] {
            &self.lyrics
        }

        pub fn track_names(&self) -> &[(usize, String)] {
            &self.track_names
        }

        pub fn bars_in(&self, start: f64, end: f64) -> impl Iterator<Item = &BarLine> {
            let from = self.bars.partition_point(|b| b.seconds < start);
            self.bars[from..]
                .iter()
                .take_while(move |b| b.seconds <= end)
        }

        /// Half-open viewport; zero-duration notes are returned when their onset is in view.
        pub fn viewport(&self, start: f64, end: f64) -> impl Iterator<Item = &Note> {
            let from = self.max_end_prefix.partition_point(|value| *value < start);
            // Note: a single long note can make this scan many earlier notes;
            // add an interval index only if measured viewport latency warrants it.
            self.notes[from..]
                .iter()
                .take_while(move |note| note.start_seconds < end)
                .filter(move |note| note.end_seconds > start || note.start_seconds == start)
        }
    }

    fn percentile_pitch_range(hist: &[u32; 128], total: u32) -> Option<(u8, u8)> {
        if total == 0 {
            return None;
        }
        // Trim the extreme 5% tails on normal-length tracks so a handful of high bell/glock
        // notes or sub-bass hits don't push the main melody and bassline off-screen.
        let trim = if total >= 20 { total / 20 } else { 0 };
        let lo_target = trim;
        let hi_target = total.saturating_sub(1 + trim);
        let mut seen = 0u32;
        let mut lo = 0u8;
        let mut hi = 127u8;
        let mut found_lo = false;
        for (pitch, &count) in hist.iter().enumerate() {
            if count == 0 {
                continue;
            }
            let next_seen = seen + count;
            if !found_lo && next_seen > lo_target {
                lo = pitch as u8;
                found_lo = true;
            }
            if next_seen > hi_target {
                hi = pitch as u8;
                break;
            }
            seen = next_seen;
        }
        Some((lo, hi.max(lo)))
    }

    fn detect_sysex_mode(data: &[u8]) -> Option<MidiMode> {
        if data.len() >= 4 && data[0] == 0x7E && data[2] == 0x09 && data[3] == 0x01 {
            return Some(MidiMode::Gm);
        }
        if data.len() >= 8
            && data[0] == 0x41
            && data[2] == 0x42
            && data[3] == 0x12
            && data[4] == 0x40
            && data[6] == 0x7F
        {
            return Some(MidiMode::Gs);
        }
        if data.len() >= 7 && data[0] == 0x43 && data[2] == 0x4C && data[5] == 0x7E {
            return Some(MidiMode::Xg);
        }
        None
    }

    fn describe_sysex(data: &[u8]) -> String {
        if let Some(mode) = detect_sysex_mode(data) {
            return format!("{} System On/Reset", mode.label());
        }
        if data.len() >= 7 && data[0] == 0x7F && data[2] == 0x04 && data[3] == 0x01 {
            let coarse = i32::from(data[5] & 0x7F);
            return format!("Master Volume {coarse}/127");
        }
        let hex: Vec<String> = data.iter().take(8).map(|b| format!("{b:02X}")).collect();
        let suffix = if data.len() > 8 { " .." } else { "" };
        format!("SysEx F0 {}{suffix}", hex.join(" "))
    }

    fn build_bar_lines(
        tempos: &[TempoPoint],
        time_sigs: &[TimeSigPoint],
        duration: f64,
    ) -> Vec<BarLine> {
        if duration <= 0.0 || !duration.is_finite() {
            return Vec::new();
        }
        let mut out = Vec::new();
        let mut t = 0.0_f64;
        let mut bar = 1_u32;
        let mut beat_in_bar = 0_u8;
        while t <= duration && out.len() < BAR_LINE_LIMIT {
            let t_idx = tempos.partition_point(|p| p.seconds <= t);
            let bpm = tempos[t_idx.saturating_sub(1)].bpm.clamp(20.0, 400.0);
            let s_idx = time_sigs.partition_point(|p| p.seconds <= t);
            let ts = time_sigs[s_idx.saturating_sub(1)];
            let beat_secs = (60.0 / bpm) * (4.0 / f64::from(ts.denom.max(1)));
            out.push(BarLine {
                seconds: t,
                bar,
                is_bar: beat_in_bar == 0,
            });
            beat_in_bar += 1;
            if beat_in_bar >= ts.num.max(1) {
                beat_in_bar = 0;
                bar += 1;
            }
            t += beat_secs.max(0.05);
        }
        out
    }

    pub fn gm_program_name(program: u8) -> &'static str {
        const NAMES: [&str; 128] = [
            "Acoustic Grand",
            "Bright Piano",
            "Elec Grand",
            "Honky-Tonk",
            "E.Piano 1",
            "E.Piano 2",
            "Harpsichord",
            "Clavi",
            "Celesta",
            "Glockenspiel",
            "Music Box",
            "Vibraphone",
            "Marimba",
            "Xylophone",
            "Tubular Bells",
            "Dulcimer",
            "Drawbar Organ",
            "Perc Organ",
            "Rock Organ",
            "Church Organ",
            "Reed Organ",
            "Accordion",
            "Harmonica",
            "Tango Acc.",
            "Nylon Guitar",
            "Steel Guitar",
            "Jazz Guitar",
            "Clean Guitar",
            "Muted Guitar",
            "Overdrive Gtr",
            "Distortion Gtr",
            "Gtr Harmonics",
            "Acoustic Bass",
            "Finger Bass",
            "Pick Bass",
            "Fretless Bass",
            "Slap Bass 1",
            "Slap Bass 2",
            "Synth Bass 1",
            "Synth Bass 2",
            "Violin",
            "Viola",
            "Cello",
            "Contrabass",
            "Tremolo Str",
            "Pizzicato Str",
            "Harp",
            "Timpani",
            "Strings 1",
            "Strings 2",
            "Synth Str 1",
            "Synth Str 2",
            "Choir Aahs",
            "Voice Oohs",
            "Synth Choir",
            "Orch Hit",
            "Trumpet",
            "Trombone",
            "Tuba",
            "Muted Trp",
            "French Horn",
            "Brass Sect",
            "Synth Brass 1",
            "Synth Brass 2",
            "Soprano Sax",
            "Alto Sax",
            "Tenor Sax",
            "Baritone Sax",
            "Oboe",
            "English Horn",
            "Bassoon",
            "Clarinet",
            "Piccolo",
            "Flute",
            "Recorder",
            "Pan Flute",
            "Blown Bottle",
            "Shakuhachi",
            "Whistle",
            "Ocarina",
            "Square Lead",
            "Saw Lead",
            "Calliope Lead",
            "Chiff Lead",
            "Charang Lead",
            "Voice Lead",
            "Fifths Lead",
            "Bass + Lead",
            "New Age Pad",
            "Warm Pad",
            "Polysynth Pad",
            "Choir Pad",
            "Bowed Pad",
            "Metallic Pad",
            "Halo Pad",
            "Sweep Pad",
            "FX Rain",
            "FX Soundtrack",
            "FX Crystal",
            "FX Atmosphere",
            "FX Brightness",
            "FX Goblins",
            "FX Echoes",
            "FX Sci-Fi",
            "Sitar",
            "Banjo",
            "Shamisen",
            "Koto",
            "Kalimba",
            "Bagpipe",
            "Fiddle",
            "Shanai",
            "Tinkle Bell",
            "Agogo",
            "Steel Drums",
            "Woodblock",
            "Taiko Drum",
            "Melodic Tom",
            "Synth Drum",
            "Reverse Cym",
            "Gtr Fret Noise",
            "Breath Noise",
            "Seashore",
            "Bird Tweet",
            "Telephone",
            "Helicopter",
            "Applause",
            "Gunshot",
        ];
        NAMES
            .get(usize::from(program))
            .copied()
            .unwrap_or("Unknown")
    }
}
