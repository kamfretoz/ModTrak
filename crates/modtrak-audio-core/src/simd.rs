//! Portable stereo PCM conversion, sanitization, mixing, and resampling primitives.

/// Clamp a finite sample to `[-1.0, 1.0]`, replacing `NaN`/`Inf` with `0.0`.
#[inline]
pub fn sanitize_sample(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(-1.0, 1.0)
    } else {
        0.0
    }
}

#[inline]
pub fn pcm_to_i16(sample: f32) -> i16 {
    (sample * 32768.0)
        .clamp(-32768.0, 32767.0)
        .round_ties_even() as i16
}

#[inline]
pub fn pcm_to_u16(sample: f32) -> u16 {
    ((sample + 1.0) * 32768.0)
        .clamp(0.0, 65535.0)
        .round_ties_even() as u16
}

/// Replace any non-finite (`NaN`/`Inf`) samples with `0.0` before entering PCM buffers.
pub fn sanitize_stereo_pcm(left: &mut [f32], right: &mut [f32]) {
    let len = left.len().min(right.len());
    scalar::sanitize_stereo_pcm(&mut left[..len], &mut right[..len]);
}

/// Convert interleaved stereo `i16` frames (`[L0, R0, L1, R1, ...]`) to planar `f32` (`[-1.0, 1.0)`).
pub fn deinterleave_i16_to_f32_stereo(interleaved: &[i16], left: &mut [f32], right: &mut [f32]) {
    let frames = (interleaved.len() / 2).min(left.len()).min(right.len());
    if frames == 0 {
        return;
    }
    scalar::deinterleave_i16_to_f32_stereo(
        &interleaved[..frames * 2],
        &mut left[..frames],
        &mut right[..frames],
    );
}

/// Linearly resample planar stereo `src_l`/`src_r` into `dst_l`/`dst_r`, advancing `pos` by
/// `step` per output frame while `pos.floor() + 1 < src_len`. Returns frames written.
pub fn resample_linear_stereo(
    src_l: &[f32],
    src_r: &[f32],
    dst_l: &mut [f32],
    dst_r: &mut [f32],
    pos: &mut f64,
    step: f64,
) -> usize {
    scalar::resample_linear_stereo(src_l, src_r, dst_l, dst_r, pos, step)
}

fn apply_stereo_matrix(left: &mut [f32], right: &mut [f32], direct: f32, cross: f32, clamp: bool) {
    for (l, r) in left.iter_mut().zip(right.iter_mut()) {
        let (lv, rv) = (*l, *r);
        let nl = lv * direct + rv * cross;
        let nr = rv * direct + lv * cross;
        if clamp {
            *l = nl.clamp(-1.0, 1.0);
            *r = nr.clamp(-1.0, 1.0);
        } else {
            *l = nl;
            *r = nr;
        }
    }
}

/// Mid/Side stereo separation (`0%` = mono, `100%` = unchanged, `200%` = 2x wide).
pub fn apply_stereo_separation(left: &mut [f32], right: &mut [f32], percent: u16) {
    if percent == 100 {
        return;
    }
    let count = left.len().min(right.len());
    if count == 0 {
        return;
    }
    let width = f32::from(percent.min(200)) * 0.01;
    let direct = 0.5 * (1.0 + width);
    let cross = 0.5 * (1.0 - width);
    apply_stereo_matrix(&mut left[..count], &mut right[..count], direct, cross, true);
}

/// Stereo crossfeed: `l' = l * direct + r * cross`, `r' = r * direct + l * cross`.
pub fn apply_stereo_crossfeed(left: &mut [f32], right: &mut [f32], direct: f32, cross: f32) {
    let count = left.len().min(right.len());
    if count == 0 {
        return;
    }
    apply_stereo_matrix(
        &mut left[..count],
        &mut right[..count],
        direct,
        cross,
        false,
    );
}

/// Fused finite-sanitize, scale, and clamp `[-1.0, 1.0]` for planar stereo PCM.
pub fn scale_clamp_stereo_pcm(left: &mut [f32], right: &mut [f32], scale: f32) {
    let len = left.len().min(right.len());
    for s in &mut left[..len] {
        *s = sanitize_sample(*s * scale);
    }
    for s in &mut right[..len] {
        *s = sanitize_sample(*s * scale);
    }
}

pub mod scalar {
    pub fn sanitize_slice(buf: &mut [f32]) {
        for sample in buf.iter_mut() {
            if !sample.is_finite() {
                *sample = 0.0;
            }
        }
    }

    pub fn sanitize_stereo_pcm(left: &mut [f32], right: &mut [f32]) {
        sanitize_slice(left);
        sanitize_slice(right);
    }

    pub fn deinterleave_i16_to_f32_stereo(
        interleaved: &[i16],
        left: &mut [f32],
        right: &mut [f32],
    ) {
        let frames = (interleaved.len() / 2).min(left.len()).min(right.len());
        let scale = 1.0_f32 / 32768.0_f32;
        for ((dl, dr), pair) in left
            .iter_mut()
            .zip(right.iter_mut())
            .zip(interleaved.as_chunks::<2>().0)
            .take(frames)
        {
            *dl = f32::from(pair[0]) * scale;
            *dr = f32::from(pair[1]) * scale;
        }
    }

    pub fn resample_linear_stereo(
        src_l: &[f32],
        src_r: &[f32],
        dst_l: &mut [f32],
        dst_r: &mut [f32],
        pos: &mut f64,
        step: f64,
    ) -> usize {
        let src_len = src_l.len().min(src_r.len());
        let dst_cap = dst_l.len().min(dst_r.len());
        if src_len < 2 || dst_cap == 0 || *pos < 0.0 || pos.is_nan() || step <= 0.0 || step.is_nan()
        {
            return 0;
        }
        let mut produced = 0usize;
        while produced < dst_cap {
            let idx = pos.floor() as usize;
            if idx >= src_len - 1 {
                break;
            }
            let frac = (*pos - idx as f64) as f32;
            let l0 = src_l[idx];
            let l1 = src_l[idx + 1];
            let r0 = src_r[idx];
            let r1 = src_r[idx + 1];
            dst_l[produced] = l0 + (l1 - l0) * frac;
            dst_r[produced] = r0 + (r1 - r0) * frac;
            produced += 1;
            *pos += step;
        }
        produced
    }
}
