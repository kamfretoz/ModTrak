use modtrak_audio_core::assets::{LoopMode, SampleAsset};

/// Render a short stereo audition snippet of `sample` at `midi_note` (`60` = C-5)
/// with linear interpolation, forward/ping-pong looping, and a smooth release fade.
pub fn render_sample_audition(
    sample: &SampleAsset,
    midi_note: u8,
    output_rate: u32,
    max_seconds: f32,
) -> Vec<[f32; 2]> {
    if sample.pcm_mono.is_empty() || output_rate == 0 {
        return Vec::new();
    }
    let total_frames = ((output_rate as f32) * max_seconds.clamp(0.1, 2.0)).round() as usize;
    let fade_frames = (output_rate as usize / 25).max(1);
    let semitones = f64::from(i32::from(midi_note) - 60 + i32::from(sample.relative_note))
        + f64::from(sample.finetune) / 128.0;
    let base_hz = f64::from(sample.c5_speed.max(4000));
    let step = (base_hz * 2.0_f64.powf(semitones / 12.0)) / f64::from(output_rate);

    let len = sample.pcm_mono.len();
    let has_loop = sample.loop_mode != LoopMode::None
        && sample.loop_end > sample.loop_start
        && sample.loop_end <= len;
    let vol = (f32::from(sample.default_vol).clamp(0.0, 64.0) / 64.0) * 0.7;
    let pan = sample
        .default_pan
        .map_or(0.0_f32, |p| (f32::from(p) / 127.5 - 1.0).clamp(-1.0, 1.0));
    let gain_l = vol * (0.5 * (1.0 - pan)).sqrt();
    let gain_r = vol * (0.5 * (1.0 + pan)).sqrt();

    let mut out = Vec::with_capacity(total_frames);
    let mut pos = 0.0_f64;
    let mut forward = true;

    for frame in 0..total_frames {
        if has_loop {
            let ls = sample.loop_start as f64;
            let le = sample.loop_end as f64;
            let span = (le - ls).max(1.0);
            if sample.loop_mode == LoopMode::PingPong {
                if forward && pos >= le {
                    pos = le - (pos - le).min(span);
                    forward = false;
                } else if !forward && pos <= ls {
                    pos = ls + (ls - pos).min(span);
                    forward = true;
                }
            } else if pos >= le {
                pos = ls + ((pos - ls) % span);
            }
        } else if pos >= (len - 1) as f64 {
            break;
        }

        let i0 = (pos.floor() as usize).min(len - 1);
        let i1 = (i0 + 1).min(len - 1);
        let frac = (pos - i0 as f64) as f32;
        let s = sample.pcm_mono[i0] + (sample.pcm_mono[i1] - sample.pcm_mono[i0]) * frac;
        let env = if frame + fade_frames >= total_frames {
            (total_frames - frame) as f32 / fade_frames as f32
        } else {
            1.0
        };
        out.push([s * gain_l * env, s * gain_r * env]);
        if forward {
            pos += step;
        } else {
            pos -= step;
        }
    }
    out
}
