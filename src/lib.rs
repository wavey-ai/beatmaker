//! Shared Beatmaker record sampling and beat composition.
//!
//! Hosts supply decoded PCM, storage, playback, and UI. This crate owns the
//! musical document, source analysis, record geometry, composition, finite
//! rendering, and the performance log produced for a record-player engine.

pub mod beat_composer;
pub mod beat_pattern;
pub mod beatmaker;
pub mod needle_fit;
pub mod psychoacoustics;
pub mod scratch_performance_schema;
pub mod tempo_detect;

pub use psychoacoustics::{
    analyze_groove_pocket, analyze_harmony, analyze_pad_acoustics, balance_kit, harmonic_fit,
    perceptual_attack_offset, GroovePocket, HarmonicFit, HarmonyProfile, KitBalance, MaskingClash,
    PadAcoustics, PadBalance, PerceptualAttack, PitchLayout, PitchPad, SpectralBands,
};
pub use tempo_detect::{detect_onsets, detect_tempo, TempoEstimate};

/// Peak-per-bucket waveform used by Beatmaker's bounded source views.
pub fn waveform_envelope(samples: &[f32], buckets: usize) -> Vec<f32> {
    const GAMMA: f32 = 0.56;
    let buckets = buckets.max(1);
    let mut envelope = vec![0.0; buckets];
    if samples.is_empty() {
        return envelope;
    }
    let frames_per_bucket = samples.len() as f64 / buckets as f64;
    let mut maximum = 0.0_f32;
    for (index, slot) in envelope.iter_mut().enumerate() {
        let lower = (index as f64 * frames_per_bucket).floor() as usize;
        let upper = (((index + 1) as f64 * frames_per_bucket).ceil() as usize)
            .max(lower + 1)
            .min(samples.len());
        if lower >= samples.len() {
            break;
        }
        *slot = samples[lower..upper]
            .iter()
            .fold(0.0_f32, |peak, sample| peak.max(sample.abs()));
        maximum = maximum.max(*slot);
    }
    if maximum > 0.000_001 {
        for slot in &mut envelope {
            *slot = (*slot / maximum).clamp(0.0, 1.0).powf(GAMMA);
        }
    }
    envelope
}

#[cfg(test)]
mod tests {
    use super::waveform_envelope;

    #[test]
    fn waveform_is_bounded_and_has_the_requested_width() {
        let waveform = waveform_envelope(&[0.0, -0.5, 1.0, 0.25], 2);
        assert_eq!(waveform.len(), 2);
        assert!(waveform.iter().all(|value| (0.0..=1.0).contains(value)));
        assert_eq!(waveform[1], 1.0);
    }
}
