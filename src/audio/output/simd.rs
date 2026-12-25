//! Portable stereo audio output sample conversion and sanitization.

use modtrak_audio_core::simd::{pcm_to_i16, pcm_to_u16, sanitize_sample};

/// Multiply stereo frames by `scale`, replace non-finite samples with `0.0`
/// (returning the invalid sample count), and clamp to `[-1.0, 1.0]`.
pub fn gain_sanitize_stereo(src: &[[f32; 2]], scale: f32, dst: &mut [[f32; 2]]) -> u64 {
    assert_eq!(src.len(), dst.len(), "gain_sanitize_stereo length mismatch");
    scalar::gain_sanitize_stereo(src, scale, dst)
}

/// Convert clamped `[-1.0, 1.0]` stereo `f32` frames to `i16`.
pub fn write_stereo_i16(src: &[[f32; 2]], dst: &mut [i16]) {
    assert_eq!(src.len() * 2, dst.len(), "write_stereo_i16 length mismatch");
    scalar::write_stereo_i16(src, dst);
}

/// Convert clamped `[-1.0, 1.0]` stereo `f32` frames to `u16`.
pub fn write_stereo_u16(src: &[[f32; 2]], dst: &mut [u16]) {
    assert_eq!(src.len() * 2, dst.len(), "write_stereo_u16 length mismatch");
    scalar::write_stereo_u16(src, dst);
}

pub mod scalar {
    use super::{pcm_to_i16, pcm_to_u16, sanitize_sample};

    pub fn gain_sanitize_stereo(src: &[[f32; 2]], scale: f32, dst: &mut [[f32; 2]]) -> u64 {
        let mut invalid = 0u64;
        for (out, &frame) in dst.iter_mut().zip(src) {
            for ch in 0..2 {
                let v = frame[ch] * scale;
                if v.is_finite() {
                    out[ch] = sanitize_sample(v);
                } else {
                    invalid += 1;
                    out[ch] = 0.0;
                }
            }
        }
        invalid
    }

    pub fn write_stereo_i16(src: &[[f32; 2]], dst: &mut [i16]) {
        let (out_pairs, _) = dst.as_chunks_mut::<2>();
        for ([l_out, r_out], &[l, r]) in out_pairs.iter_mut().zip(src) {
            *l_out = pcm_to_i16(l);
            *r_out = pcm_to_i16(r);
        }
    }

    pub fn write_stereo_u16(src: &[[f32; 2]], dst: &mut [u16]) {
        let (out_pairs, _) = dst.as_chunks_mut::<2>();
        for ([l_out, r_out], &[l, r]) in out_pairs.iter_mut().zip(src) {
            *l_out = pcm_to_u16(l);
            *r_out = pcm_to_u16(r);
        }
    }
}
