//! Real-time 12-pitch-class chromagram, chord recognizer, and Krumhansl-Schmuckler key tracker.

use super::analyzer::BANDS;

pub const PITCH_NAMES: [&str; 12] = [
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];

/// Krumhansl-Schmuckler tonal profiles (major and natural minor), normalized.
const KS_MAJOR: [f32; 12] = [
    6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88,
];
const KS_MINOR: [f32; 12] = [
    6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17,
];

#[derive(Debug, Clone, PartialEq)]
pub struct ChordEstimate {
    pub name: String,
    pub root: usize,
    pub confidence: f32,
}

/// Fold 64 log-spaced spectrum dB bands (20 Hz..Nyquist, capped at 20 kHz) into a
/// 12-pitch-class normalized chromagram (`C..B`, values in `0.0..=1.0`).
pub fn chroma_from_bands_db(bands_db: &[f32; BANDS], sample_rate: u32) -> [f32; 12] {
    let high = (sample_rate.max(8000) as f32 / 2.0).min(20_000.0);
    let log_ratio = (high / 20.0).ln();
    let mut chroma = [0.0_f32; 12];
    for (idx, &db) in bands_db.iter().enumerate() {
        if !db.is_finite() || db <= -72.0 {
            continue;
        }
        let frac = (idx as f32 + 0.5) / BANDS as f32;
        let hz = 20.0 * (frac * log_ratio).exp();
        // Focus on musical fundamental range (55 Hz..4200 Hz)
        if !(55.0..=4200.0).contains(&hz) {
            continue;
        }
        let midi = 69.0 + 12.0 * (hz / 440.0).log2();
        let pc = (midi.round() as i32).rem_euclid(12) as usize;
        // Convert dB above -72 dB floor to linear perceptual weight
        let mag = ((db + 72.0) / 72.0).clamp(0.0, 1.0);
        chroma[pc] += mag * mag;
    }
    let max_v = chroma.iter().copied().fold(0.0_f32, f32::max);
    if max_v > 1e-6 {
        for v in &mut chroma {
            *v = (*v / max_v).clamp(0.0, 1.0);
        }
    }
    chroma
}

/// Template-match a 12-bin chromagram against Major, Minor, 7th, Min7, Sus4, Dim, and Power5 chords.
pub fn detect_chord(chroma: &[f32; 12]) -> Option<ChordEstimate> {
    let energy: f32 = chroma.iter().sum();
    if energy < 0.35 {
        return None;
    }
    const TEMPLATES: [(&str, &[usize]); 7] = [
        ("", &[0, 4, 7]),        // Major
        ("m", &[0, 3, 7]),       // Minor
        ("7", &[0, 4, 7, 10]),   // Dominant 7th
        ("m7", &[0, 3, 7, 10]),  // Minor 7th
        ("maj7", &[0, 4, 7, 11]),// Major 7th
        ("sus4", &[0, 5, 7]),    // Sus4
        ("dim", &[0, 3, 6]),     // Diminished
    ];

    let norm_c = chroma.iter().map(|v| v * v).sum::<f32>().sqrt();
    if norm_c < 1e-5 {
        return None;
    }

    let mut best_score = 0.0_f32;
    let mut best_root = 0usize;
    let mut best_suffix = "";

    for root in 0..12 {
        for &(suffix, intervals) in &TEMPLATES {
            let mut dot = 0.0_f32;
            for &iv in intervals {
                dot += chroma[(root + iv) % 12];
            }
            let norm_t = (intervals.len() as f32).sqrt();
            // Slight preference for triads when scores tie
            let tie_bonus = if intervals.len() == 3 { 1.02 } else { 1.0 };
            let score = (dot / (norm_c * norm_t)) * tie_bonus;
            if score > best_score {
                best_score = score;
                best_root = root;
                best_suffix = suffix;
            }
        }
    }

    if best_score < 0.55 {
        return None;
    }
    Some(ChordEstimate {
        name: format!("{}{best_suffix}", PITCH_NAMES[best_root]),
        root: best_root,
        confidence: (best_score / 1.02).clamp(0.0, 1.0),
    })
}

/// Running exponential accumulator for estimating overall song key via Krumhansl-Schmuckler profiles.
#[derive(Debug, Clone, Default)]
pub struct KeyTracker {
    accum: [f32; 12],
    samples: u32,
}

impl KeyTracker {
    pub fn reset(&mut self) {
        self.accum = [0.0; 12];
        self.samples = 0;
    }

    pub fn push(&mut self, chroma: &[f32; 12]) {
        let energy: f32 = chroma.iter().sum();
        if energy < 0.2 {
            return;
        }
        let decay = 0.985_f32;
        for (dst, &src) in self.accum.iter_mut().zip(chroma.iter()) {
            *dst = *dst * decay + src * (1.0 - decay);
        }
        self.samples = self.samples.saturating_add(1);
    }

    pub fn estimate(&self) -> Option<String> {
        if self.samples < 4 {
            return None;
        }
        let mut best_corr = f32::NEG_INFINITY;
        let mut best_root = 0usize;
        let mut best_minor = false;
        for root in 0..12 {
            let maj = pearson_shifted(&self.accum, &KS_MAJOR, root);
            if maj > best_corr {
                best_corr = maj;
                best_root = root;
                best_minor = false;
            }
            let min = pearson_shifted(&self.accum, &KS_MINOR, root);
            if min > best_corr {
                best_corr = min;
                best_root = root;
                best_minor = true;
            }
        }
        if best_corr < 0.25 {
            return None;
        }
        let mode = if best_minor { "Minor" } else { "Major" };
        Some(format!("{} {mode}", PITCH_NAMES[best_root]))
    }
}

fn pearson_shifted(x: &[f32; 12], profile: &[f32; 12], shift: usize) -> f32 {
    let mean_x = x.iter().sum::<f32>() / 12.0;
    let mean_y = profile.iter().sum::<f32>() / 12.0;
    let mut num = 0.0_f32;
    let mut den_x = 0.0_f32;
    let mut den_y = 0.0_f32;
    for i in 0..12 {
        let dx = x[(i + shift) % 12] - mean_x;
        let dy = profile[i] - mean_y;
        num += dx * dy;
        den_x += dx * dx;
        den_y += dy * dy;
    }
    let den = (den_x * den_y).sqrt();
    if den < 1e-6 { 0.0 } else { num / den }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_c_major_and_a_minor_triads() {
        let mut c_maj = [0.0_f32; 12];
        c_maj[0] = 1.0; // C
        c_maj[4] = 0.9; // E
        c_maj[7] = 0.95; // G
        let Some(est) = detect_chord(&c_maj) else {
            panic!("should detect C major");
        };
        assert_eq!(est.name, "C");
        assert!(est.confidence > 0.9);

        let mut a_min = [0.0_f32; 12];
        a_min[9] = 1.0; // A
        a_min[0] = 0.9; // C
        a_min[4] = 0.85; // E
        let Some(est2) = detect_chord(&a_min) else {
            panic!("should detect A minor");
        };
        assert_eq!(est2.name, "Am");
    }

    #[test]
    fn key_tracker_identifies_c_major() {
        let mut kt = KeyTracker::default();
        // C major scale emphasis: C, D, E, F, G, A, B
        let scale = [1.0, 0.0, 0.5, 0.0, 0.8, 0.6, 0.0, 0.9, 0.0, 0.5, 0.0, 0.4];
        for _ in 0..12 {
            kt.push(&scale);
        }
        assert_eq!(kt.estimate().as_deref(), Some("C Major"));
    }
}
