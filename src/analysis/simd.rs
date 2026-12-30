//! Portable kernels for the visualization analyzer.

use realfft::num_complex::Complex;

use modtrak_audio_core::simd::sanitize_sample;

use super::{FLOOR_DB, analyzer::MinMax};

/// De-interleave stereo samples multiplied by a real window into separate L/R `realfft` inputs.
pub fn window_stereo_real(src: &[[f32; 2]], window: &[f32], dst_l: &mut [f32], dst_r: &mut [f32]) {
    assert_eq!(
        src.len(),
        window.len(),
        "window_stereo_real length mismatch"
    );
    assert_eq!(src.len(), dst_l.len(), "window_stereo_real length mismatch");
    assert_eq!(src.len(), dst_r.len(), "window_stereo_real length mismatch");
    for (((&frame, &weight), l), r) in src.iter().zip(window).zip(dst_l).zip(dst_r) {
        *l = frame[0] * weight;
        *r = frame[1] * weight;
    }
}

/// Convert separate L/R `realfft` complex spectra (`0..=N/2`) into scaled L, R, and summed power bins.
pub fn real_spectrum_power(
    spec_l: &[Complex<f32>],
    spec_r: &[Complex<f32>],
    scale: f32,
    dst_l: &mut [f32],
    dst_r: &mut [f32],
    dst_sum: &mut [f32],
) {
    let bins = spec_l.len();
    assert!(
        spec_r.len() == bins && dst_l.len() == bins && dst_r.len() == bins && dst_sum.len() == bins,
        "real_spectrum_power length mismatch"
    );
    let lr_scale = 2.0 * scale;
    for k in 0..bins {
        let pl = lr_scale * spec_l[k].norm_sqr();
        let pr = lr_scale * spec_r[k].norm_sqr();
        dst_l[k] = pl;
        dst_r[k] = pr;
        dst_sum[k] = pl + pr;
    }
}

/// Downsample a split stereo ring (`front` followed by `back`) into `columns` per-channel min/max buckets.
pub fn minmax_columns_into(
    front: &[[f32; 2]],
    back: &[[f32; 2]],
    columns: usize,
    out: &mut Vec<MinMax>,
) {
    out.clear();
    let len = front.len() + back.len();
    let count = columns.min(len);
    if count == 0 {
        return;
    }
    out.reserve(count);
    for column in 0..count {
        let start = column * len / count;
        let end = (column + 1) * len / count;
        let mut acc = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
        if start < front.len() {
            acc = scalar::minmax_stereo(&front[start..end.min(front.len())], acc);
        }
        if end > front.len() {
            acc = scalar::minmax_stereo(
                &back[start.saturating_sub(front.len())..end - front.len()],
                acc,
            );
        }
        out.push(MinMax {
            min: acc.0,
            max: acc.1,
        });
    }
}

pub fn minmax_columns(front: &[[f32; 2]], back: &[[f32; 2]], columns: usize) -> Vec<MinMax> {
    let mut out = Vec::new();
    minmax_columns_into(front, back, columns, &mut out);
    out
}

/// Sanitize stereo PCM into `dst` while updating per-channel peak, sum-of-squares, and clip flags.
pub fn sanitize_and_meter(
    src: &[[f32; 2]],
    dst: &mut [[f32; 2]],
    peak: &mut [f32; 2],
    sum_squares: &mut [f32; 2],
    clipping: &mut [bool; 2],
) {
    assert_eq!(src.len(), dst.len(), "sanitize_and_meter length mismatch");
    scalar::sanitize_and_meter(src, dst, peak, sum_squares, clipping);
}

/// Convert 64 linear power bins to dBFS (clamped to `FLOOR_DB`).
pub fn power_to_db_64(power: &[f32; 64], scale: f32, dst: &mut [f32; 64]) {
    for (out, &p) in dst.iter_mut().zip(power) {
        *out = crate::analysis::power_to_db(p * scale).max(FLOOR_DB);
    }
}

/// Reduce FFT bin power across 64 log-frequency ranges (`max`), accumulate into `power_sum`,
/// and convert the current frame's 64 band powers into dBFS.
pub fn accumulate_bands_and_db(
    bin_power: &[f32],
    band_ranges: &[(u16, u16); 64],
    bands_db: &mut [f32; 64],
    power_sum: &mut [f32; 64],
) {
    let mut power = [0.0_f32; 64];
    for (band, &(start, end)) in band_ranges.iter().enumerate() {
        let start = usize::from(start);
        let end = usize::from(end).min(bin_power.len());
        if start >= end {
            continue;
        }
        power[band] = bin_power[start..end]
            .iter()
            .copied()
            .fold(0.0_f32, f32::max);
    }
    for (dst, &src) in power_sum.iter_mut().zip(&power) {
        *dst += src;
    }
    power_to_db_64(&power, 1.0, bands_db);
}

/// Elementwise `acc[b] = acc[b].max(src[b])` across 64 spectral bands.
pub fn max_bands_inplace(acc: &mut [f32; 64], src: &[f32; 64]) {
    for (dst, &val) in acc.iter_mut().zip(src) {
        *dst = dst.max(val);
    }
}

/// Project finite stereo PCM samples into 2D scope dot coordinates `[px, py]`.
pub fn project_xy_scope(
    samples: &[[f32; 2]],
    cx: f32,
    cy: f32,
    rx: f32,
    ry: f32,
    out_coords: &mut [[i32; 2]],
) -> usize {
    assert!(
        out_coords.len() >= samples.len(),
        "project_xy_scope output buffer too small"
    );
    scalar::project_xy_scope(samples, cx, cy, rx, ry, out_coords)
}

pub mod scalar {
    use super::{MinMax, sanitize_sample};

    pub fn minmax_stereo(src: &[[f32; 2]], acc: ([f32; 2], [f32; 2])) -> ([f32; 2], [f32; 2]) {
        let (mut min, mut max) = acc;
        for frame in src {
            for channel in 0..2 {
                min[channel] = min[channel].min(frame[channel]);
                max[channel] = max[channel].max(frame[channel]);
            }
        }
        (min, max)
    }

    pub fn minmax_columns(front: &[[f32; 2]], back: &[[f32; 2]], count: usize) -> Vec<MinMax> {
        super::minmax_columns(front, back, count)
    }

    pub fn sanitize_and_meter(
        src: &[[f32; 2]],
        dst: &mut [[f32; 2]],
        peak: &mut [f32; 2],
        sum_squares: &mut [f32; 2],
        clipping: &mut [bool; 2],
    ) {
        for (out, &stereo) in dst.iter_mut().zip(src) {
            let sample = stereo.map(sanitize_sample);
            *out = sample;
            for channel in 0..2 {
                peak[channel] = peak[channel].max(sample[channel].abs());
                sum_squares[channel] += sample[channel] * sample[channel];
                clipping[channel] |= stereo[channel].is_finite() && stereo[channel].abs() >= 1.0;
            }
        }
    }

    pub fn power_to_db_64(power: &[f32; 64], scale: f32, dst: &mut [f32; 64]) {
        super::power_to_db_64(power, scale, dst);
    }

    pub fn project_xy_scope(
        samples: &[[f32; 2]],
        cx: f32,
        cy: f32,
        rx: f32,
        ry: f32,
        out_coords: &mut [[i32; 2]],
    ) -> usize {
        let inv_sqrt2 = std::f32::consts::FRAC_1_SQRT_2;
        let mut written = 0usize;
        for &[left, right] in samples {
            if !left.is_finite() || !right.is_finite() {
                continue;
            }
            let x = ((left - right) * inv_sqrt2).clamp(-1.0, 1.0);
            let y = ((left + right) * inv_sqrt2).clamp(-1.0, 1.0);
            let px = (cx + x * rx).round() as i32;
            let py = (cy - y * ry).round() as i32;
            out_coords[written] = [px, py];
            written += 1;
        }
        written
    }
}
