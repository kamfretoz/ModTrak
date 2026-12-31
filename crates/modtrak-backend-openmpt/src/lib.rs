//! Worker-thread-owned libopenmpt backend.
#![cfg_attr(debug_assertions, deny(warnings))]

mod openmpt_ffi;

use std::{marker::PhantomData, rc::Rc};

use modtrak_audio_core::{
    AmigaFilterMode, CHUNK_FRAMES, InterpolationMode, LoopEndPolicy, TimingMode, TrackerBackendId,
    format_info, sanitize_stereo_pcm,
    tracker::{
        CHANNEL_SCOPE_SAMPLES, ChannelTelemetry, LiveMixState, MAX_TRACKER_CHANNELS, OrderRef,
        OrderRow, RowTrigger, RowTriggerSummary, TrackerBackend, TrackerBackendError,
        TrackerExtraMetadata, TrackerMetadata, TrackerPosition, TrackerRequest, TrackerViewport,
        validate_tracker_sample_rate,
    },
};

/// Whether OpenMPT was compiled statically with `MODTRAK_PATCH` per-channel PCM taps.
pub const SUPPORTS_PER_CHANNEL_PCM: bool = cfg!(modtrak_openmpt_scopes);
use openmpt_ffi::{
    COMMAND_INSTRUMENT, COMMAND_NOTE, OpenMptModule, RENDER_INTERPOLATIONFILTER_LENGTH,
    RENDER_STEREOSEPARATION_PERCENT, RENDER_VOLUMERAMPING_STRENGTH,
};

/// Extract tracker metadata without decompressing sample PCM or loading plugins.
pub fn probe_metadata_memory(bytes: &[u8]) -> Option<TrackerMetadata> {
    let mut module = OpenMptModule::create_metadata_only(bytes)?;
    let mut format = module.metadata(c"type_long");
    if format.is_empty() {
        format = module.metadata(c"type");
    }
    let duration = module.duration_seconds();
    let duration_seconds = (duration.is_finite() && duration > 0.0).then_some(duration);
    let mut extra = TrackerExtraMetadata {
        format_short: module.metadata(c"type").to_ascii_uppercase(),
        duration_seconds,
        ..TrackerExtraMetadata::default()
    };
    if let Some(parsed) = format_info::parse_tracker_headers(bytes) {
        format_info::merge_extra(&mut extra, parsed.extra);
    }
    Some(TrackerMetadata {
        engine: TrackerBackendId::OpenMpt,
        title: module.metadata(c"title"),
        format,
        channels: usize::try_from(module.num_channels()).unwrap_or(0),
        samples: Vec::new(),
        instruments: Vec::new(),
        subsongs: Vec::new(),
        channel_names: Vec::new(),
        pattern_names: Vec::new(),
        patterns: usize::try_from(module.num_patterns()).unwrap_or(0),
        orders: usize::try_from(module.num_orders()).unwrap_or(0),
        extra,
    })
}

/// Decode up to `max_frames` stereo frames from in-memory tracker bytes for CLI/test probing.
pub fn probe_memory(
    bytes: &[u8],
    sample_rate: u32,
    max_frames: usize,
) -> Result<usize, TrackerBackendError> {
    let sample_rate = validate_tracker_sample_rate(sample_rate)?;
    let mut module =
        OpenMptModule::create_from_memory(bytes).ok_or(TrackerBackendError::InvalidModule)?;
    let count = max_frames.min(CHUNK_FRAMES * 4);
    let mut left = vec![0.0_f32; count];
    let mut right = vec![0.0_f32; count];
    Ok(module.read_float_stereo(sample_rate, &mut left, &mut right))
}

/// Construct, use, and drop on the same playback worker thread.
pub struct OpenMptBackend {
    module: OpenMptModule,
    metadata: TrackerMetadata,
    sample_rate: i32,
    ended: bool,
    last_mix: Option<LiveMixState>,
    _owner_thread: PhantomData<Rc<()>>,
}

impl OpenMptBackend {
    pub fn from_bytes(bytes: &[u8], sample_rate: u32) -> Result<Self, TrackerBackendError> {
        let sample_rate = validate_tracker_sample_rate(sample_rate)?;
        let mut module =
            OpenMptModule::create_from_memory(bytes).ok_or(TrackerBackendError::InvalidModule)?;
        if !module.set_repeat_count(0) {
            return Err(TrackerBackendError::RepeatConfiguration);
        }
        let samples = (0..module.num_samples())
            .map(|index| module.sample_name(index))
            .collect();
        let instruments = (0..module.num_instruments())
            .map(|index| module.instrument_name(index))
            .collect();
        let subsongs = (0..module.num_subsongs())
            .map(|index| module.subsong_name(index))
            .collect();
        let channel_names = (0..module.num_channels())
            .map(|index| module.channel_name(index))
            .collect();
        let pattern_names = (0..module.num_patterns())
            .map(|index| module.pattern_name(index))
            .collect();
        let mut format = module.metadata(c"type_long");
        if format.is_empty() {
            format = module.metadata(c"type");
        }
        let duration = module.duration_seconds();
        let duration_seconds = (duration.is_finite() && duration > 0.0).then_some(duration);
        let mut message = module.metadata(c"message_raw");
        if message.is_empty() {
            message = module.metadata(c"message");
        }
        let mut extra = TrackerExtraMetadata {
            format_short: module.metadata(c"type").to_ascii_uppercase(),
            original_format: module.metadata(c"originaltype_long"),
            container: module.metadata(c"container_long"),
            tracker: module.metadata(c"tracker"),
            artist: module.metadata(c"artist"),
            date: module.metadata(c"date"),
            message: message.replace('\r', "\n").trim_end().to_owned(),
            warnings: module.metadata(c"warnings"),
            duration_seconds,
            ..TrackerExtraMetadata::default()
        };
        if let Some(parsed) = format_info::parse_tracker_headers(bytes) {
            format_info::merge_extra(&mut extra, parsed.extra);
        }
        let metadata = TrackerMetadata {
            engine: TrackerBackendId::OpenMpt,
            title: module.metadata(c"title"),
            format,
            channels: usize::try_from(module.num_channels()).unwrap_or(0),
            samples,
            instruments,
            subsongs,
            channel_names,
            pattern_names,
            patterns: usize::try_from(module.num_patterns()).unwrap_or(0),
            orders: usize::try_from(module.num_orders()).unwrap_or(0),
            extra,
        };
        Ok(Self {
            module,
            metadata,
            sample_rate,
            ended: false,
            last_mix: None,
            _owner_thread: PhantomData,
        })
    }
}

impl TrackerBackend for OpenMptBackend {
    fn backend_id(&self) -> TrackerBackendId {
        TrackerBackendId::OpenMpt
    }

    fn metadata(&self) -> &TrackerMetadata {
        &self.metadata
    }

    fn render(&mut self, left: &mut [f32; CHUNK_FRAMES], right: &mut [f32; CHUNK_FRAMES]) -> usize {
        if self.ended {
            return 0;
        }
        let frames = self.module.read_float_stereo(self.sample_rate, left, right);
        let count = frames.min(CHUNK_FRAMES);
        sanitize_stereo_pcm(&mut left[..count], &mut right[..count]);
        self.ended = frames == 0 || frames < CHUNK_FRAMES;
        count
    }

    fn seek(
        &mut self,
        seconds: f64,
        _progress: &mut dyn FnMut(u64, u64) -> bool,
    ) -> Result<f64, TrackerBackendError> {
        if !seconds.is_finite() || seconds < 0.0 {
            return Err(TrackerBackendError::InvalidSeek);
        }
        let actual = self.module.set_position_seconds(seconds);
        self.ended = false;
        Ok(actual)
    }

    fn select_subsong(&mut self, index: usize) -> Result<f64, TrackerBackendError> {
        let number =
            i32::try_from(index).map_err(|_| TrackerBackendError::InvalidSubsong(index))?;
        if index >= self.metadata.subsongs.len() || !self.module.select_subsong(number) {
            return Err(TrackerBackendError::InvalidSubsong(index));
        }
        self.ended = false;
        self.metadata.orders = usize::try_from(self.module.num_orders()).unwrap_or(0);
        Ok(self.module.set_position_seconds(0.0))
    }

    fn duration_seconds(&mut self) -> Option<f64> {
        let duration = self.module.duration_seconds();
        (duration.is_finite() && duration >= 0.0).then_some(duration)
    }

    fn position(&mut self) -> TrackerPosition {
        let mut channel_vu = [0_u8; 64];
        let mut channel_vu_left = [0_u8; 64];
        let mut channel_vu_right = [0_u8; 64];
        let len = self.metadata.channels.min(channel_vu.len());
        let to_u8 = |raw: f32| {
            if raw.is_finite() {
                (raw.clamp(0.0, 1.0) * 255.0).round() as u8
            } else {
                0
            }
        };
        for channel in 0..len {
            let idx = i32::try_from(channel).unwrap_or(i32::MAX);
            channel_vu[channel] = to_u8(self.module.current_channel_vu_mono(idx));
            channel_vu_left[channel] = to_u8(self.module.current_channel_vu_left(idx));
            channel_vu_right[channel] = to_u8(self.module.current_channel_vu_right(idx));
        }
        TrackerPosition {
            seconds: self.module.position_seconds(),
            order: self.module.current_order(),
            pattern: self.module.current_pattern(),
            row: self.module.current_row(),
            speed: self.module.current_speed(),
            tempo: self.module.current_tempo(),
            playing_channels: self.module.current_playing_channels(),
            global_volume: None,
            channel_vu,
            channel_vu_left,
            channel_vu_right,
            has_stereo_vu: true,
            channel_vu_len: len as u8,
        }
    }

    fn viewport(&mut self, request: TrackerRequest, generation: u64) -> TrackerViewport {
        let order_count = self.metadata.orders;
        let orders = (request.order_start
            ..request
                .order_start
                .saturating_add(request.order_len)
                .min(order_count))
            .filter_map(|index| {
                let number = i32::try_from(index).ok()?;
                let pattern = self.module.order_pattern(number)?;
                Some(OrderRef {
                    index,
                    pattern: usize::try_from(pattern).ok(),
                })
            })
            .collect();
        let mut rows = Vec::new();
        let mut selected_row_count = None;
        let resolved_pattern = request
            .raw_pattern
            .and_then(|pat| (pat < self.metadata.patterns).then(|| i32::try_from(pat).ok()).flatten())
            .or_else(|| {
                i32::try_from(request.order)
                    .ok()
                    .and_then(|order| self.module.order_pattern(order))
            });
        if let Some(pattern) = resolved_pattern {
            let row_count = usize::try_from(self.module.pattern_num_rows(pattern)).unwrap_or(0);
            selected_row_count = Some(row_count);
            if row_count != 0 {
                for row in request.first_row
                    ..request
                        .first_row
                        .saturating_add(request.rows)
                        .min(row_count)
                {
                    let Some(row_number) = i32::try_from(row).ok() else {
                        continue;
                    };
                    let mut cells = Vec::new();
                    for channel in request.first_channel
                        ..request
                            .first_channel
                            .saturating_add(request.channels)
                            .min(self.metadata.channels)
                    {
                        let Some(channel_index) = i32::try_from(channel).ok() else {
                            break;
                        };
                        cells.push(self.module.format_cell(
                            pattern,
                            row_number,
                            channel_index,
                            16,
                            false,
                        ));
                    }
                    let globals = if request.globals {
                        let all: Vec<String> = (0..self.metadata.channels)
                            .filter_map(|channel| {
                                let index = i32::try_from(channel).ok()?;
                                Some(
                                    self.module
                                        .format_cell(pattern, row_number, index, 16, false),
                                )
                            })
                            .collect();
                        modtrak_audio_core::effects::row_globals(
                            all.iter().map(String::as_str),
                            &self.metadata.extra.format_short,
                        )
                    } else {
                        String::new()
                    };
                    rows.push(OrderRow {
                        order: request.order,
                        row,
                        cells,
                        globals,
                    });
                }
            }
        }
        TrackerViewport {
            generation,
            request,
            orders,
            order_count,
            row_count: selected_row_count,
            rows,
            audible: None,
        }
    }

    fn apply_live_mix(&mut self, mix: &LiveMixState) {
        if self
            .last_mix
            .as_ref()
            .is_some_and(|prev| prev.revision == mix.revision)
        {
            return;
        }
        let ch_count = self.metadata.channels.min(mix.channels.len());
        for ch in 0..ch_count {
            let muted = mix.is_channel_muted(ch);
            let prev_muted = self
                .last_mix
                .as_ref()
                .is_some_and(|p| p.is_channel_muted(ch));
            if self.last_mix.is_none() || muted != prev_muted {
                self.module.set_channel_mute_status(ch as i32, muted);
            }
            let vol = mix.channels[ch].volume.clamp(0.0, 1.0);
            let prev_vol = self
                .last_mix
                .as_ref()
                .map_or(1.0, |p| p.channels[ch].volume);
            if (vol - prev_vol).abs() > 1e-4 {
                self.module.set_channel_volume(ch as i32, f64::from(vol));
            }
            let pan = mix.channels[ch].pan;
            let prev_pan = self.last_mix.as_ref().and_then(|p| p.channels[ch].pan);
            if pan != prev_pan {
                if let Some(p) = pan {
                    self.module
                        .set_channel_panning(ch as i32, f64::from(p.clamp(-1.0, 1.0)));
                } else if prev_pan.is_some() {
                    self.module.set_channel_panning(ch as i32, 0.0);
                }
            }
        }
        let inst_count = if !self.metadata.instruments.is_empty() {
            self.metadata.instruments.len()
        } else {
            self.metadata.samples.len()
        };
        for idx in 0..inst_count {
            let muted = mix.muted_instruments.get(idx).copied().unwrap_or(false);
            let prev_muted = self
                .last_mix
                .as_ref()
                .and_then(|p| p.muted_instruments.get(idx).copied())
                .unwrap_or(false);
            if muted != prev_muted {
                self.module.set_instrument_mute_status(idx as i32, muted);
            }
        }
        let dsp = &mix.dsp;
        let prev_dsp = self.last_mix.as_ref().map(|p| &p.dsp);
        let prev_tempo = self.last_mix.as_ref().map_or(1.0, |p| p.tempo_factor);
        let timing_changed = prev_dsp.is_none_or(|p| p.timing != dsp.timing);
        if self.last_mix.is_none() || (mix.tempo_factor - prev_tempo).abs() > 1e-4 || timing_changed
        {
            let timing_mul = match dsp.timing {
                TimingMode::Auto | TimingMode::PalCia | TimingMode::PalVblank => 1.0,
                TimingMode::NtscCia => 715_909.0 / 709_379.0,
                TimingMode::NtscVblank => 60.0 / 50.0,
            };
            self.module
                .set_tempo_factor((mix.tempo_factor * timing_mul).clamp(0.25, 4.0));
        }
        #[cfg(modtrak_openmpt_scopes)]
        if timing_changed {
            let mode = match dsp.timing {
                TimingMode::Auto => 0,
                TimingMode::PalCia | TimingMode::NtscCia => 1,
                TimingMode::PalVblank | TimingMode::NtscVblank => 2,
            };
            self.module.set_vblank_timing(mode);
        }
        let prev_pitch = self.last_mix.as_ref().map_or(1.0, |p| p.pitch_factor);
        if (mix.pitch_factor - prev_pitch).abs() > 1e-4 {
            self.module
                .set_pitch_factor(mix.pitch_factor.clamp(0.25, 4.0));
        }
        if prev_dsp.is_none_or(|p| p.stereo_separation != dsp.stereo_separation) {
            self.module.set_render_param(
                RENDER_STEREOSEPARATION_PERCENT,
                i32::from(dsp.stereo_separation.min(200)),
            );
        }
        if prev_dsp.is_none_or(|p| p.interpolation != dsp.interpolation) {
            let taps = match dsp.interpolation {
                InterpolationMode::Auto => 0,
                InterpolationMode::None => 1,
                InterpolationMode::Linear => 2,
                InterpolationMode::Cubic => 4,
                InterpolationMode::Sinc8 => 8,
            };
            self.module
                .set_render_param(RENDER_INTERPOLATIONFILTER_LENGTH, taps);
        }
        if prev_dsp.is_none_or(|p| p.volume_ramping != dsp.volume_ramping) {
            self.module.set_render_param(
                RENDER_VOLUMERAMPING_STRENGTH,
                i32::from(dsp.volume_ramping.clamp(-1, 10)),
            );
        }
        if prev_dsp.is_none_or(|p| p.amiga_filter != dsp.amiga_filter) {
            let (emulate, model) = match dsp.amiga_filter {
                AmigaFilterMode::Auto => (true, c"auto"),
                AmigaFilterMode::Off => (false, c"auto"),
                AmigaFilterMode::A500 => (true, c"a500"),
                AmigaFilterMode::A1200 => (true, c"a1200"),
                AmigaFilterMode::Unfiltered => (true, c"unfiltered"),
            };
            self.module
                .ctl_set_boolean(c"render.resampler.emulate_amiga", emulate);
            self.module
                .ctl_set_text(c"render.resampler.emulate_amiga_type", model);
        }
        if prev_dsp.is_none_or(|p| (p.opl_volume_factor - dsp.opl_volume_factor).abs() > 1e-3) {
            self.module.ctl_set_floatingpoint(
                c"render.opl.volume_factor",
                f64::from(dsp.opl_volume_factor.clamp(0.0, 4.0)),
            );
        }
        if prev_dsp.is_none_or(|p| p.dither != dsp.dither) {
            self.module
                .ctl_set_integer(c"dither", dsp.dither.openmpt_ctl_value());
        }
        if prev_dsp
            .is_none_or(|p| p.loop_policy != dsp.loop_policy || p.loop_count != dsp.loop_count)
        {
            match dsp.loop_policy {
                LoopEndPolicy::Stop => {
                    self.module.set_repeat_count(0);
                    self.module.ctl_set_text(c"play.at_end", c"stop");
                }
                LoopEndPolicy::LoopOnceFade => {
                    self.module
                        .set_repeat_count(i32::from(dsp.loop_count.clamp(1, 10)));
                    self.module.ctl_set_text(c"play.at_end", c"fadeout");
                }
                LoopEndPolicy::LoopForever => {
                    self.module.set_repeat_count(-1);
                    self.module.ctl_set_text(c"play.at_end", c"continue");
                }
            }
        }
        self.last_mix = Some(mix.clone());
    }

    fn seek_order_row(&mut self, order: usize, row: usize) -> Result<f64, TrackerBackendError> {
        let o = i32::try_from(order).map_err(|_| TrackerBackendError::InvalidSeek)?;
        let r = i32::try_from(row).map_err(|_| TrackerBackendError::InvalidSeek)?;
        let actual = self.module.set_position_order_row(o, r);
        self.ended = false;
        Ok(actual)
    }

    fn set_repeat_count(&mut self, count: i32) -> Result<(), TrackerBackendError> {
        if self.module.set_repeat_count(count) {
            Ok(())
        } else {
            Err(TrackerBackendError::RepeatConfiguration)
        }
    }

    fn audition_note(&mut self, instrument: usize, note: u8, volume: f32) -> Option<i32> {
        let inst = i32::try_from(instrument).ok()?;
        let voice = self.module.play_note(
            inst,
            i32::from(note.min(119)),
            f64::from(volume.clamp(0.0, 1.0)),
            0.0,
        );
        (voice >= 0).then_some(voice)
    }

    fn stop_audition(&mut self, voice: i32) {
        self.module.stop_note(voice);
    }

    #[cfg(modtrak_openmpt_scopes)]
    fn copy_channel_scopes(&mut self, out: &mut [[f32; CHANNEL_SCOPE_SAMPLES]]) -> usize {
        self.module.copy_channel_scopes(out)
    }

    /// Only available when the vendored engine is built with the ModTrak mixer patch;
    /// dynamic builds report no telemetry rather than inventing channel state.
    #[cfg(modtrak_openmpt_scopes)]
    fn channel_telemetry(&mut self, out: &mut [ChannelTelemetry]) -> usize {
        let cap = out.len().min(MAX_TRACKER_CHANNELS);
        let mut raw = [0_i32; MAX_TRACKER_CHANNELS * 4];
        let n = self.module.copy_channel_telemetry(&mut raw[..cap * 4]);
        for (channel, slot) in out[..n].iter_mut().enumerate() {
            let (note, id, volume, pan) = (
                raw[channel * 4],
                raw[channel * 4 + 1],
                raw[channel * 4 + 2],
                raw[channel * 4 + 3],
            );
            let instrument = u16::try_from(id).ok().filter(|_| id > 0);
            *slot = ChannelTelemetry {
                active: note >= 0,
                note: u8::try_from(note).ok().filter(|_| note > 0),
                instrument,
                // The patch reports whichever slot the channel uses; MOD has no instruments.
                sample: instrument,
                volume: (volume.clamp(0, 16_384) * 64 / 16_384) as u8,
                pan: (pan.clamp(0, 256) * 255 / 256) as u8,
                ..ChannelTelemetry::default()
            };
        }
        n
    }

    fn row_triggers(&mut self, order: usize, row: usize) -> RowTriggerSummary {
        let mut summary = RowTriggerSummary::default();
        let Ok(order_i32) = i32::try_from(order) else {
            return summary;
        };
        let Ok(row_i32) = i32::try_from(row) else {
            return summary;
        };
        let Some(pattern) = self.module.order_pattern(order_i32) else {
            return summary;
        };
        let row_count = self.module.pattern_num_rows(pattern);
        if row_i32 < 0 || row_i32 >= row_count {
            return summary;
        }
        let ch_count = self.metadata.channels.min(MAX_TRACKER_CHANNELS);
        for ch in 0..ch_count {
            let ch_i32 = ch as i32;
            let note =
                self.module
                    .pattern_row_channel_command(pattern, row_i32, ch_i32, COMMAND_NOTE);
            let midi_pitch = match note {
                0xFF | 0xFE => 255,
                1..=116 => note + 12,
                _ => 0,
            };
            let inst_id = if midi_pitch > 0 && midi_pitch != 255 {
                u16::from(self.module.pattern_row_channel_command(
                    pattern,
                    row_i32,
                    ch_i32,
                    COMMAND_INSTRUMENT,
                ))
            } else {
                0
            };
            if midi_pitch != 0 || inst_id != 0 {
                let idx = usize::from(summary.count);
                if idx >= summary.items.len() {
                    break;
                }
                summary.items[idx] = RowTrigger {
                    channel: ch as u8,
                    midi_pitch,
                    inst_id,
                };
                summary.count += 1;
            }
        }
        summary
    }
}
