pub mod analyzer;
pub mod chroma;
pub mod scope_trigger;
pub mod simd;
pub mod worker;

mod spectral;

pub const FLOOR_DB: f32 = -80.0;

#[inline]
pub fn power_to_db(power: f32) -> f32 {
    (10.0 * power.max(1e-8).log10()).max(FLOOR_DB)
}

#[inline]
pub fn amplitude_to_db(amplitude: f32) -> f32 {
    (20.0 * amplitude.max(1e-4).log10()).max(FLOOR_DB)
}
