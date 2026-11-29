//! Tempo detection for scratch source material.
//!
//! Pure logic with no platform dependencies or FFT dependency, so the same
//! estimate drives the iOS app and the web player.
//!
//! The method is the standard onset-envelope autocorrelation: reduce the audio
//! to an onset strength signal at ~10ms resolution, autocorrelate it over the
//! lag range that corresponds to plausible tempos, and take the strongest
//! periodicity. A log-normal prior around 120 BPM breaks the octave ties that
//! autocorrelation is prone to (a 160 BPM track correlates just as well at 80).
//!
//! Phase is not estimated as an offset to apply: the record's first sample is
//! beat 0 by definition. The reported `beat_offset_seconds` is diagnostic —
//! it says where the detector thinks the strongest pulse actually falls, so a
//! caller can tell a clean downbeat-aligned recording from a ragged one.

/// Envelope resolution. 512 frames at 48 kHz is ~10.7 ms per hop, fine enough
/// to place a beat well inside human tolerance.
const HOP_SECONDS: f64 = 512.0 / 48_000.0;

fn hop_frames(sample_rate: f64) -> usize {
    (sample_rate * HOP_SECONDS).round().max(1.0) as usize
}

/// Tempo search range.
pub const MIN_DETECT_BPM: f64 = 60.0;
pub const MAX_DETECT_BPM: f64 = 200.0;

/// Centre of the octave prior, and its width in log2 units. A tempo one octave
/// away is penalised to about 0.6 of its raw correlation.
const PRIOR_CENTRE_BPM: f64 = 120.0;
const PRIOR_WIDTH_OCTAVES: f64 = 1.4;

/// Analysing more than this is wasted work — tempo is stable long before it.
const MAX_ANALYSIS_SECONDS: f64 = 120.0;

/// Below this many envelope hops there is not enough signal to be believed.
const MIN_HOPS: usize = 64;

/// Beats of material used to place the phase.
const PHASE_WINDOW_PERIODS: f64 = 8.0;

#[derive(Debug, Clone, Copy, PartialEq)]
#[repr(C)]
pub struct TempoEstimate {
    /// Detected tempo. Falls back to 120 when nothing is detectable.
    pub bpm: f64,
    /// 0..1. Peak autocorrelation against the surrounding range — how much
    /// more periodic the winner is than its neighbours.
    pub confidence: f64,
    /// Where the strongest pulse falls relative to the grid implied by beat 0,
    /// signed and never more than half a beat either way. Near zero means the
    /// material already starts on the beat; a large value means it does not.
    pub beat_offset_seconds: f64,
    /// Non-zero when the estimate is a fallback rather than a detection.
    pub fallback: u32,
}

impl TempoEstimate {
    fn fallback() -> Self {
        Self {
            bpm: PRIOR_CENTRE_BPM,
            confidence: 0.0,
            beat_offset_seconds: 0.0,
            fallback: 1,
        }
    }

    pub fn is_fallback(&self) -> bool {
        self.fallback != 0
    }
}

/// Onset strength envelope: per-hop rise in loudness, half-wave rectified.
///
/// Working in the log domain makes the detector respond to *relative* change,
/// so a quiet intro and a loud chorus contribute comparable onsets.
fn onset_envelope(samples: &[f32], sample_rate: f64, max_seconds: Option<f64>) -> Vec<f64> {
    let limit = match max_seconds {
        Some(seconds) if sample_rate > 0.0 => ((seconds * sample_rate) as usize).min(samples.len()),
        _ => samples.len(),
    };
    let usable = &samples[..limit];
    let hop_frames = hop_frames(sample_rate);
    let hops = usable.len() / hop_frames;
    if hops < 2 {
        return Vec::new();
    }

    let mut loudness = Vec::with_capacity(hops);
    for hop in 0..hops {
        let start = hop * hop_frames;
        let block = &usable[start..start + hop_frames];
        let energy: f64 = block.iter().map(|s| f64::from(*s) * f64::from(*s)).sum();
        let rms = (energy / hop_frames as f64).sqrt();
        loudness.push((1.0 + 1000.0 * rms).ln());
    }

    let mut onsets = Vec::with_capacity(hops - 1);
    for index in 1..loudness.len() {
        onsets.push((loudness[index] - loudness[index - 1]).max(0.0));
    }
    onsets
}

/// Removes the DC component so autocorrelation measures periodicity rather
/// than overall level.
fn centre(signal: &mut [f64]) {
    if signal.is_empty() {
        return;
    }
    let mean = signal.iter().sum::<f64>() / signal.len() as f64;
    for value in signal.iter_mut() {
        *value -= mean;
    }
}

fn autocorrelation_at(signal: &[f64], lag: usize) -> f64 {
    if lag == 0 || lag >= signal.len() {
        return 0.0;
    }
    let overlap = signal.len() - lag;
    let sum: f64 = (0..overlap).map(|i| signal[i] * signal[i + lag]).sum();
    // Normalise by overlap so long and short lags are comparable.
    sum / overlap as f64
}

/// Penalty applied to tempos far from the prior centre, in log2 space so that
/// half and double speed are penalised symmetrically.
fn octave_prior(bpm: f64) -> f64 {
    let octaves = (bpm / PRIOR_CENTRE_BPM).log2() / PRIOR_WIDTH_OCTAVES;
    (-0.5 * octaves * octaves).exp()
}

/// Sub-hop refinement: fits a parabola through the winning lag and its
/// neighbours, so the estimate is not quantised to whole hops.
fn refine_peak(scores: &[f64], index: usize) -> f64 {
    if index == 0 || index + 1 >= scores.len() {
        return index as f64;
    }
    let left = scores[index - 1];
    let centre_value = scores[index];
    let right = scores[index + 1];
    let denominator = left - 2.0 * centre_value + right;
    if denominator.abs() < 1e-12 {
        return index as f64;
    }
    let offset = 0.5 * (left - right) / denominator;
    index as f64 + offset.clamp(-0.5, 0.5)
}

/// Phase of the strongest pulse for a given period, in hops.
///
/// The period is kept fractional. Rounding it to whole hops would let the
/// error accumulate — a quarter-hop per beat is five hops of drift over twenty
/// seconds, which lands the answer on the wrong part of the bar entirely.
fn strongest_phase(signal: &[f64], period_hops: f64) -> f64 {
    if period_hops < 1.0 || signal.is_empty() {
        return 0.0;
    }
    let buckets = period_hops.round().max(1.0) as usize;
    let mut energy = vec![0.0; buckets];
    // Only the opening bars matter. Phase is measured against beat 0, and any
    // small error in the period estimate smears the phase further the longer
    // the window runs — eight beats is enough to be confident and short enough
    // that the smear stays under a hop.
    let window = ((period_hops * PHASE_WINDOW_PERIODS).round() as usize).clamp(1, signal.len());
    for (index, value) in signal[..window].iter().enumerate() {
        let phase = (index as f64) % period_hops;
        let bucket = ((phase / period_hops) * buckets as f64) as usize;
        energy[bucket.min(buckets - 1)] += value;
    }
    let mut best_bucket = 0;
    let mut best_energy = f64::NEG_INFINITY;
    for (bucket, value) in energy.iter().enumerate() {
        if *value > best_energy {
            best_energy = *value;
            best_bucket = bucket;
        }
    }
    (best_bucket as f64 / buckets as f64) * period_hops
}

/// Detects the tempo of a mono signal.
pub fn detect_tempo(
    samples: &[f32],
    sample_rate: f64,
    min_bpm: f64,
    max_bpm: f64,
) -> TempoEstimate {
    if samples.is_empty() || !sample_rate.is_finite() || sample_rate <= 0.0 {
        return TempoEstimate::fallback();
    }
    let low = if min_bpm.is_finite() && min_bpm > 0.0 {
        min_bpm
    } else {
        MIN_DETECT_BPM
    };
    let high = if max_bpm.is_finite() && max_bpm > low {
        max_bpm
    } else {
        MAX_DETECT_BPM
    };

    let mut envelope = onset_envelope(samples, sample_rate, Some(MAX_ANALYSIS_SECONDS));
    if envelope.len() < MIN_HOPS {
        return TempoEstimate::fallback();
    }
    centre(&mut envelope);

    let hop_seconds = hop_frames(sample_rate) as f64 / sample_rate;
    // A lag of L hops means a beat every L * hop_seconds.
    let min_lag = ((60.0 / high) / hop_seconds).floor().max(1.0) as usize;
    let max_lag = ((60.0 / low) / hop_seconds).ceil() as usize;
    let max_lag = max_lag.min(envelope.len() / 2);
    if max_lag <= min_lag {
        return TempoEstimate::fallback();
    }

    // Widen the internal lag search by ±2 lags so genuine boundary tempos
    // (e.g. 60 BPM or 200 BPM) resolve as interior peaks instead of hitting
    // the edge guard and falling back to 120 BPM.
    let search_min = min_lag.saturating_sub(2).max(1);
    let search_max = (max_lag + 2).min(envelope.len() / 2);
    if search_max <= search_min {
        return TempoEstimate::fallback();
    }

    let mut raw_acf = vec![0.0; search_max + 1];
    let mut scores = vec![0.0; search_max + 1];
    let mut best_lag = search_min;
    let mut best_score = f64::NEG_INFINITY;
    for lag in search_min..=search_max {
        let acf = autocorrelation_at(&envelope, lag);
        let bpm = 60.0 / (lag as f64 * hop_seconds);
        let score = acf * octave_prior(bpm);
        raw_acf[lag] = acf;
        scores[lag] = score;
        if score > best_score {
            best_score = score;
            best_lag = lag;
        }
    }
    if !best_score.is_finite() || best_score <= 0.0 {
        return TempoEstimate::fallback();
    }

    // A winner on either outer search edge — or outside the requested tempo
    // bounds — is not a resolved peak inside [low, high].
    if best_lag == search_min
        || best_lag == search_max
        || best_lag < min_lag
        || best_lag > max_lag
    {
        return TempoEstimate::fallback();
    }

    // Fractional periods split one peak across adjacent lags. Its octave
    // can land on an integer lag and win despite marking every other beat.
    // Compare local correlation mass before accepting that slow octave.
    if 60.0 / (best_lag as f64 * hop_seconds) < 100.0 {
        let support = |lag: usize| -> f64 {
            (lag.saturating_sub(1).max(search_min)..=(lag + 1).min(search_max))
                .map(|at| raw_acf[at].max(0.0))
                .sum()
        };
        let centre = best_lag / 2;
        let fast = (centre.saturating_sub(1).max(min_lag)..=(centre + 2).min(max_lag))
            .max_by(|a, b| scores[*a].total_cmp(&scores[*b]));
        if let Some(fast) = fast {
            if scores[fast] > 0.0 && support(fast) >= support(best_lag) * 0.88 {
                best_lag = fast;
                best_score = scores[fast];
            }
        }
    }

    // Confidence: how far the winner stands above the mean of the search
    // range. A flat correlation surface means no real periodicity.
    let window = &scores[min_lag..=max_lag];
    let mean = window.iter().sum::<f64>() / window.len() as f64;
    let confidence = if best_score > 0.0 && best_score.is_finite() {
        ((best_score - mean) / best_score).clamp(0.0, 1.0)
    } else {
        0.0
    };

    // Refine on the unweighted autocorrelation so the octave prior's slope
    // does not bias the sub-hop parabolic peak estimate.
    let refined_lag = refine_peak(&raw_acf, best_lag).max(1.0);
    let bpm = 60.0 / (refined_lag * hop_seconds);

    // Envelope entry i is the rise *into* hop i + 1, so the pulse it marks sits
    // one hop later than its index.
    let period_seconds = refined_lag * hop_seconds;
    let pulse_seconds = (strongest_phase(&envelope, refined_lag) + 1.0) * hop_seconds;
    let mut offset = pulse_seconds % period_seconds;
    // Report the shortest distance to a beat, so "just before" reads as a
    // small negative rather than nearly a whole beat late.
    if offset > period_seconds / 2.0 {
        offset -= period_seconds;
    }

    TempoEstimate {
        bpm: bpm.clamp(low, high),
        confidence,
        beat_offset_seconds: offset,
        fallback: 0,
    }
}

/// Two onsets closer than this are one hit ringing, not two hits.
const ONSET_MIN_SPACING_SECONDS: f64 = 0.08;

/// Transient positions as fractions of the material, 0..1, ascending.
///
/// The same onset-strength envelope the tempo detector autocorrelates,
/// peak-picked instead: a local maximum standing above the envelope's mean
/// by one standard deviation is a hit. The Chop Deck snaps its sector cuts
/// to these, so both platforms must find the same marks. When more than
/// `max_count` peaks qualify, the strongest survive. The entire material is
/// analysed so tracks longer than two minutes retain late onsets.
pub fn detect_onsets(samples: &[f32], sample_rate: f64, max_count: usize) -> Vec<f64> {
    if !sample_rate.is_finite() || sample_rate <= 0.0 || max_count == 0 {
        return Vec::new();
    }
    let hop_frames = hop_frames(sample_rate);
    if samples.len() < 2 * hop_frames {
        return Vec::new();
    }
    let envelope = onset_envelope(samples, sample_rate, None);
    if envelope.len() < 3 {
        return Vec::new();
    }
    let mean = envelope.iter().sum::<f64>() / envelope.len() as f64;
    let variance = envelope
        .iter()
        .map(|value| (value - mean) * (value - mean))
        .sum::<f64>()
        / envelope.len() as f64;
    let threshold = mean + variance.sqrt();
    if !threshold.is_finite() || threshold <= 0.0 {
        return Vec::new();
    }

    let spacing_hops = ((ONSET_MIN_SPACING_SECONDS * sample_rate) / hop_frames as f64)
        .ceil()
        .max(1.0) as usize;
    // envelope[k] is the rise into hop k + 1, so a peak at k marks the
    // transient at frame (k + 1) * hop_frames.
    let mut peaks: Vec<(usize, f64)> = Vec::new();
    for index in 1..envelope.len() - 1 {
        let value = envelope[index];
        if value < threshold || value < envelope[index - 1] || value < envelope[index + 1] {
            continue;
        }
        match peaks.last() {
            Some((last, strength)) if index - last < spacing_hops => {
                if value > *strength {
                    peaks.pop();
                    peaks.push((index, value));
                }
            }
            _ => peaks.push((index, value)),
        }
    }
    if peaks.len() > max_count {
        peaks.sort_by(|first, second| {
            second
                .1
                .partial_cmp(&first.1)
                .expect("finite strengths compare")
        });
        peaks.truncate(max_count);
        peaks.sort_by_key(|(index, _)| *index);
    }
    let total_frames = samples.len() as f64;
    peaks
        .into_iter()
        .map(|(index, _)| (((index + 1) * hop_frames) as f64 / total_frames).clamp(0.0, 1.0))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Synthesises a click track: a short decaying burst every `bpm` beats.
    fn click_track(bpm: f64, seconds: f64, sample_rate: f64) -> Vec<f32> {
        let total = (seconds * sample_rate) as usize;
        let period = (60.0 / bpm * sample_rate) as usize;
        let mut samples = vec![0.0f32; total];
        let mut position = 0;
        while position < total {
            // 30 ms decaying click.
            let click_len = (0.03 * sample_rate) as usize;
            for offset in 0..click_len {
                let index = position + offset;
                if index >= total {
                    break;
                }
                let decay = 1.0 - (offset as f32 / click_len as f32);
                // Alternate sign so it is broadband rather than a pure tone.
                let sign = if offset % 2 == 0 { 1.0 } else { -1.0 };
                samples[index] = 0.8 * decay * decay * sign;
            }
            position += period;
        }
        samples
    }

    #[test]
    fn detects_a_120_bpm_click_track() {
        let samples = click_track(120.0, 20.0, 48_000.0);
        let estimate = detect_tempo(&samples, 48_000.0, 60.0, 200.0);
        assert!(!estimate.is_fallback());
        assert!(
            (estimate.bpm - 120.0).abs() < 2.0,
            "expected ~120, got {}",
            estimate.bpm
        );
        assert!(estimate.confidence > 0.2);
    }

    #[test]
    fn detects_a_90_bpm_click_track() {
        let samples = click_track(90.0, 20.0, 48_000.0);
        let estimate = detect_tempo(&samples, 48_000.0, 60.0, 200.0);
        assert!(
            (estimate.bpm - 90.0).abs() < 2.0,
            "expected ~90, got {}",
            estimate.bpm
        );
    }

    #[test]
    fn detects_a_fast_click_track_without_halving_it() {
        let samples = click_track(160.0, 20.0, 48_000.0);
        let estimate = detect_tempo(&samples, 48_000.0, 60.0, 200.0);
        assert!(
            (estimate.bpm - 160.0).abs() < 3.0,
            "expected ~160, got {}",
            estimate.bpm
        );
    }

    #[test]
    fn fractional_tempo_peaks_do_not_fall_into_half_time_at_analysis_rates() {
        for sample_rate in [12000.0, 22050.0, 48000.0] {
            for bpm in [90.0, 120.0, 140.0, 160.0, 174.0] {
                let samples = click_track(bpm, 16.0, sample_rate);
                let estimate = detect_tempo(&samples, sample_rate, 60.0, 200.0);
                assert!(
                    (estimate.bpm - bpm).abs() < 2.5,
                    "{sample_rate} Hz: expected {bpm}, got {}",
                    estimate.bpm
                );
            }
        }
    }

    #[test]
    fn a_downbeat_aligned_track_reports_no_offset() {
        let samples = click_track(120.0, 20.0, 48_000.0);
        let estimate = detect_tempo(&samples, 48_000.0, 60.0, 200.0);
        // The first click is at sample 0, so the pulse train already sits on
        // the grid — within one envelope hop of zero, either side.
        assert!(
            estimate.beat_offset_seconds.abs() < 0.025,
            "expected ~0, got {}",
            estimate.beat_offset_seconds
        );
    }

    #[test]
    fn an_off_grid_track_reports_its_offset() {
        // Same click track with 0.2s of silence in front of it.
        let mut samples = vec![0.0f32; (0.2 * 48_000.0) as usize];
        samples.extend_from_slice(&click_track(120.0, 20.0, 48_000.0));
        let estimate = detect_tempo(&samples, 48_000.0, 60.0, 200.0);
        assert!(
            (estimate.beat_offset_seconds.abs() - 0.2).abs() < 0.03,
            "expected ~0.2 off the grid, got {}",
            estimate.beat_offset_seconds
        );
    }

    #[test]
    fn silence_falls_back_rather_than_inventing_a_tempo() {
        let samples = vec![0.0f32; 48_000 * 10];
        let estimate = detect_tempo(&samples, 48_000.0, 60.0, 200.0);
        assert!(estimate.is_fallback() || estimate.confidence < 0.2);
    }

    #[test]
    fn a_search_boundary_is_unavailable_instead_of_reporting_the_ceiling() {
        // A tempo genuinely past the ceiling lands outside the requested bounds
        // and falls back rather than clamping onto the ceiling.
        let samples = click_track(220.0, 20.0, 48_000.0);
        let estimate = detect_tempo(&samples, 48_000.0, 120.0, 200.0);
        assert!(estimate.is_fallback());
    }

    #[test]
    fn genuine_boundary_tempos_60_and_200_bpm_do_not_fall_back() {
        for bpm in [60.0, 200.0] {
            let samples = click_track(bpm, 20.0, 48_000.0);
            let estimate = detect_tempo(&samples, 48_000.0, 60.0, 200.0);
            assert!(!estimate.is_fallback(), "{bpm} BPM fell back");
            assert!(
                (estimate.bpm - bpm).abs() < 2.0,
                "expected ~{bpm}, got {}",
                estimate.bpm
            );
        }
    }

    #[test]
    fn too_short_to_analyse_falls_back() {
        let samples = click_track(120.0, 0.2, 48_000.0);
        let estimate = detect_tempo(&samples, 48_000.0, 60.0, 200.0);
        assert!(estimate.is_fallback());
    }

    #[test]
    fn empty_input_falls_back() {
        let estimate = detect_tempo(&[], 48_000.0, 60.0, 200.0);
        assert!(estimate.is_fallback());
        assert_eq!(estimate.bpm, 120.0);
    }

    #[test]
    fn onsets_land_on_the_clicks() {
        let sample_rate = 48_000.0;
        let samples = click_track(120.0, 4.0, sample_rate);
        let onsets = detect_onsets(&samples, sample_rate, 32);
        // Four seconds at 120 BPM is eight clicks; the first sits at zero
        // where no rise can register, so at least the following seven show.
        assert!(onsets.len() >= 7, "found {} onsets", onsets.len());
        assert!(onsets.windows(2).all(|pair| pair[1] > pair[0]));
        for onset in &onsets {
            // Every mark sits within 25 ms of a click at 0, 0.125, 0.25 …
            let beats = onset * 8.0;
            let distance = (beats - beats.round()).abs() / 8.0 * 4.0;
            assert!(distance < 0.025, "onset {onset} is {distance}s off a click");
        }
    }

    #[test]
    fn onsets_cap_at_the_requested_count() {
        let sample_rate = 48_000.0;
        let samples = click_track(120.0, 4.0, sample_rate);
        let onsets = detect_onsets(&samples, sample_rate, 3);
        assert!(onsets.len() <= 3);
        assert!(onsets.windows(2).all(|pair| pair[1] > pair[0]));
    }

    #[test]
    fn onsets_survive_hostile_input() {
        assert!(detect_onsets(&[], 48_000.0, 32).is_empty());
        assert!(detect_onsets(&[0.5; 4_096], f64::NAN, 32).is_empty());
        assert!(detect_onsets(&[0.5; 4_096], 48_000.0, 0).is_empty());
        // Silence has no transients.
        assert!(detect_onsets(&vec![0.0; 96_000], 48_000.0, 32).is_empty());
    }
}
