//! Needle fit: what THREE NEEDLES does to a tune, by arithmetic.
//!
//! The scene stands two heads behind the playing needle at a fraction of a
//! turn (`RUNGS`) and twice it. A tune at `bpm` cut at `cut_rpm` turns
//! `bpm / cut_rpm` beats per revolution at any playback rate, so a head at
//! rung `s` is `s × beats_per_turn` beats back whatever the fader says; the
//! pulse a rung adds is `played_rpm / s`. Everything here follows from
//! that, read off the tune's onset envelope and its autocorrelation, never
//! by rendering audio: the output's autocorrelation is the input's
//! convolved with the head kernel's (Wiener–Khinchin), which is a handful
//! of multiply-adds per lag.
//!
//! The definitions match `scripts/research/needle-fit-reference.py` in
//! dubplate-web, whose measurements on AFTER DARK are the fixture in
//! `tests/fixtures/needle-fit/`. The onset envelope is the reference's —
//! spectral flux on a 1024-point window at a 128 hop (22.05 kHz), the
//! magnitude log-compressed as `ln(1 + 50·mag)`, positive differences
//! summed, then standardised — and not `tempo_detect`'s, which is an
//! RMS-loudness flux at a 512 hop and reads a different number.

use serde::{Deserialize, Serialize};
use std::f64::consts::PI;

use crate::scratch_performance_schema::{
    self as schema, ScratchPerformance, ScratchPerformanceEffects, ScratchPerformanceEngine,
    ScratchPerformanceEvent, ScratchPerformanceEventType, ScratchPerformanceInitialState,
    ScratchPerformanceWorld,
};

/// SPREAD's ladder: the fraction of a turn the near head stands back; the
/// far head stands at twice it. Pinned to the engine's
/// `THREE_NEEDLE_SPACINGS` (record-player `vinyl_vfx.rs`, and this
/// crate's copy of it) by a test, not read from it: the engine keeps the
/// ladder private and the browser's build of this crate does not link the
/// engine.
pub const RUNGS: [f64; 6] = [
    1.0 / 16.0,
    1.0 / 8.0,
    3.0 / 16.0,
    1.0 / 4.0,
    1.0 / 3.0,
    3.0 / 8.0,
];

/// The heads' mix under the dry signal: the engine's `0.52 × 0.58` near
/// and `0.52 × 0.42` far.
pub const NEAR_HEAD_GAIN: f64 = 0.52 * 0.58;
pub const FAR_HEAD_GAIN: f64 = 0.52 * 0.42;

/// The envelope's frame rate the reference read at: 22 050 / 128.
pub const ENVELOPE_FPS: f64 = 22_050.0 / 128.0;
/// A tooth's half-width, the width of a hit.
const TOOTH_HALF_SECONDS: f64 = 0.03;
const TEMPO_MIN_BPM: f64 = 60.0;
const TEMPO_MAX_BPM: f64 = 200.0;
const TEMPO_STEP_BPM: f64 = 0.5;
/// How far either side of `rpm / rung` the emergent pulse is looked for:
/// the reference's tempo grid lands it a few BPM under the arithmetic.
const EMERGENT_SEARCH_RATIO: f64 = 0.1;
/// Below this an added pulse is not called one.
pub const FLIP_THRESHOLD: f64 = 0.1;

// MARK: The onset envelope

/// The reference's onset envelope and its frame rate.
///
/// Spectral flux: a Hann window of `window` samples every `hop`, the
/// magnitude spectrum compressed as `ln(1 + 50·mag)`, the positive
/// differences from the previous frame summed, then the whole envelope
/// standardised (zero mean, unit deviation). The hop scales with the
/// sample rate so the frame rate stays the reference's ~172 fps.
pub fn onset_envelope(samples: &[f32], sample_rate: f64) -> (Vec<f32>, f64) {
    if samples.is_empty() || !sample_rate.is_finite() || sample_rate <= 0.0 {
        return (Vec::new(), ENVELOPE_FPS);
    }
    let hop = ((sample_rate / ENVELOPE_FPS).round() as usize).max(1);
    let window = (hop * 8).next_power_of_two().max(64);
    let fps = sample_rate / hop as f64;
    if samples.len() < window + hop {
        return (Vec::new(), fps);
    }
    let frames = (samples.len() - window) / hop;
    let hann: Vec<f64> = (0..window)
        .map(|index| 0.5 - 0.5 * (2.0 * PI * index as f64 / (window - 1) as f64).cos())
        .collect();
    let mut real = vec![0.0_f64; window];
    let mut imaginary = vec![0.0_f64; window];
    let mut previous: Option<Vec<f64>> = None;
    let mut envelope = Vec::with_capacity(frames);
    for frame in 0..frames {
        let start = frame * hop;
        for index in 0..window {
            real[index] = f64::from(samples[start + index]) * hann[index];
            imaginary[index] = 0.0;
        }
        fft_in_place(&mut real, &mut imaginary);
        let bins = window / 2 + 1;
        let compressed: Vec<f64> = (0..bins)
            .map(|bin| (1.0 + 50.0 * (real[bin] * real[bin] + imaginary[bin] * imaginary[bin]).sqrt()).ln())
            .collect();
        let flux = previous.as_ref().map_or(0.0, |last| {
            compressed
                .iter()
                .zip(last.iter())
                .map(|(now, before)| (now - before).max(0.0))
                .sum::<f64>()
        });
        envelope.push(flux);
        previous = Some(compressed);
    }
    standardise(&mut envelope);
    (envelope.into_iter().map(|value| value as f32).collect(), fps)
}

fn standardise(values: &mut [f64]) {
    if values.is_empty() {
        return;
    }
    let count = values.len() as f64;
    let mean = values.iter().sum::<f64>() / count;
    let variance = values.iter().map(|value| (value - mean).powi(2)).sum::<f64>() / count;
    let deviation = variance.sqrt() + 1e-9;
    for value in values.iter_mut() {
        *value = (*value - mean) / deviation;
    }
}

fn standardised(values: &[f32]) -> Vec<f64> {
    let mut out: Vec<f64> = values.iter().map(|value| f64::from(*value)).collect();
    standardise(&mut out);
    out
}

/// In-place radix-2 FFT; `real.len()` must be a power of two.
fn fft_in_place(real: &mut [f64], imaginary: &mut [f64]) {
    let n = real.len();
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            real.swap(i, j);
            imaginary.swap(i, j);
        }
    }
    let mut length = 2;
    while length <= n {
        let angle = -2.0 * PI / length as f64;
        let (w_real, w_imaginary) = (angle.cos(), angle.sin());
        for start in (0..n).step_by(length) {
            let (mut c_real, mut c_imaginary) = (1.0, 0.0);
            for k in 0..length / 2 {
                let a = start + k;
                let b = a + length / 2;
                let t_real = real[b] * c_real - imaginary[b] * c_imaginary;
                let t_imaginary = real[b] * c_imaginary + imaginary[b] * c_real;
                real[b] = real[a] - t_real;
                imaginary[b] = imaginary[a] - t_imaginary;
                real[a] += t_real;
                imaginary[a] += t_imaginary;
                let next_real = c_real * w_real - c_imaginary * w_imaginary;
                c_imaginary = c_real * w_imaginary + c_imaginary * w_real;
                c_real = next_real;
            }
        }
        length <<= 1;
    }
}

// MARK: Autocorrelation and the tempo profile

/// The envelope's autocorrelation for lags `0..max_lag`, normalised to one
/// at zero lag.
pub fn autocorrelation(envelope: &[f64], max_lag: usize) -> Vec<f64> {
    let n = envelope.len();
    if n == 0 {
        return Vec::new();
    }
    let max_lag = max_lag.min(n);
    let zero: f64 = envelope.iter().map(|value| value * value).sum::<f64>().max(1e-12);
    (0..max_lag)
        .map(|lag| {
            let sum: f64 = (0..n - lag).map(|index| envelope[index] * envelope[index + lag]).sum();
            sum / zero
        })
        .collect()
}

/// The autocorrelation read at a lag in seconds, as the reference reads
/// it: the maximum over the neighbouring frame either side of the lag's
/// frame, the frame truncated as the reference truncates it.
pub fn acf_at(acf: &[f64], fps: f64, seconds: f64) -> f64 {
    if acf.is_empty() || !seconds.is_finite() || seconds <= 0.0 {
        return 0.0;
    }
    let centre = (seconds * fps).floor() as usize;
    let from = centre.saturating_sub(1);
    let to = (centre + 2).min(acf.len());
    if from >= to {
        return 0.0;
    }
    acf[from..to].iter().copied().fold(f64::NEG_INFINITY, f64::max)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TempoPeak {
    pub bpm: f64,
    pub strength: f64,
}

/// The tempo profile: the autocorrelation read at every half-BPM from 60
/// to 200, as the reference's `tempo_top` reads it.
pub fn tempo_profile(acf: &[f64], fps: f64) -> Vec<TempoPeak> {
    let mut out = Vec::new();
    let mut bpm = TEMPO_MIN_BPM;
    while bpm < TEMPO_MAX_BPM {
        out.push(TempoPeak {
            bpm,
            strength: acf_at(acf, fps, 60.0 / bpm),
        });
        bpm += TEMPO_STEP_BPM;
    }
    out
}

/// The strongest distinct peaks of a tempo profile, at least 4 BPM apart.
pub fn tempo_top(profile: &[TempoPeak], count: usize) -> Vec<TempoPeak> {
    let mut sorted: Vec<&TempoPeak> = profile.iter().collect();
    sorted.sort_by(|left, right| right.strength.partial_cmp(&left.strength).unwrap_or(std::cmp::Ordering::Equal));
    let mut out: Vec<TempoPeak> = Vec::new();
    for peak in sorted {
        if out.iter().all(|kept| (kept.bpm - peak.bpm).abs() > 4.0) {
            out.push(peak.clone());
        }
        if out.len() == count {
            break;
        }
    }
    out
}

/// The autocorrelation the scene's output would have: the input's
/// convolved with the head kernel's. The kernel `[1 @ 0, g₁ @ τ, g₂ @ 2τ]`
/// has autocorrelation `1 + g₁² + g₂²` at zero, `g₁(1 + g₂)` at `±τ` and
/// `g₂` at `±2τ`, so each output lag is five taps of the input's.
pub fn head_convolved_autocorrelation(acf: &[f64], fps: f64, head_delay_seconds: f64) -> Vec<f64> {
    let tau = (head_delay_seconds * fps).round() as isize;
    let taps = [
        (0isize, 1.0 + NEAR_HEAD_GAIN * NEAR_HEAD_GAIN + FAR_HEAD_GAIN * FAR_HEAD_GAIN),
        (tau, NEAR_HEAD_GAIN * (1.0 + FAR_HEAD_GAIN)),
        (-tau, NEAR_HEAD_GAIN * (1.0 + FAR_HEAD_GAIN)),
        (2 * tau, FAR_HEAD_GAIN),
        (-2 * tau, FAR_HEAD_GAIN),
    ];
    let read = |lag: isize| -> f64 {
        let lag = lag.abs() as usize;
        acf.get(lag).copied().unwrap_or(0.0)
    };
    let out: Vec<f64> = (0..acf.len() as isize)
        .map(|lag| taps.iter().map(|(shift, weight)| weight * read(lag - shift)).sum())
        .collect();
    let zero = out.first().copied().unwrap_or(1.0).max(1e-12);
    out.into_iter().map(|value| value / zero).collect()
}

// MARK: The scores

pub fn beats_per_turn(bpm: f64, cut_rpm: f64) -> f64 {
    if !bpm.is_finite() || !cut_rpm.is_finite() || cut_rpm <= 0.0 {
        return 0.0;
    }
    bpm / cut_rpm
}

/// The Doppler detune between a head and the dry under a fader LFO of
/// `depth` (a fraction of the rate) at `rate_hz`, the head `head_delay`
/// seconds back: `1200·log₂(1 + 2d·|sin(π f τ)|)` cents.
pub fn detune_cents(depth: f64, rate_hz: f64, head_delay_seconds: f64) -> f64 {
    1200.0 * (1.0 + 2.0 * depth.abs() * (PI * rate_hz * head_delay_seconds).sin().abs()).log2()
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RungFit {
    pub rung: f64,
    pub near_beats: f64,
    pub far_beats: f64,
    /// The heads on the tune's own onsets: reinforcement.
    pub lock: f64,
    /// A pulse the tune did not have, added: the emergent pulse's strength
    /// less the dry tune's at the same period.
    pub flip: f64,
    pub smear: f64,
    /// The pulse the rung adds, when `flip` clears `FLIP_THRESHOLD`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub emergent_bpm: Option<f64>,
    pub emergent_strength: f64,
}

/// Every rung's lock and flip on a tune at `bpm` cut at `cut_rpm`, read
/// off its onset envelope (at `fps`, as `onset_envelope` gives it). The
/// heads' delays are taken at the cut speed, which is where the envelope
/// was measured; the fractions of a beat they stand at are the same at
/// any fader position.
pub fn rung_fits(envelope: &[f32], fps: f64, bpm: f64, cut_rpm: f64) -> Vec<RungFit> {
    let beats = beats_per_turn(bpm, cut_rpm);
    if beats <= 0.0 || envelope.len() < 8 || !fps.is_finite() || fps <= 0.0 {
        return Vec::new();
    }
    let signal = standardised(envelope);
    let turn_seconds = 60.0 / cut_rpm;
    let max_lag = ((turn_seconds * 2.0 + 1.0) * fps) as usize + 4;
    let acf = autocorrelation(&signal, max_lag);
    let dry_profile = tempo_profile(&acf, fps);
    RUNGS
        .iter()
        .map(|&rung| {
            let near_seconds = rung * turn_seconds;
            let lock = 0.58 * acf_at(&acf, fps, near_seconds) + 0.42 * acf_at(&acf, fps, 2.0 * near_seconds);
            let processed = head_convolved_autocorrelation(&acf, fps, near_seconds);
            let profile = tempo_profile(&processed, fps);
            let centre_bpm = cut_rpm / rung;
            let (emergent_bpm, emergent_strength, dry_there) = strongest_near(&profile, &dry_profile, centre_bpm);
            let flip = emergent_strength - dry_there;
            RungFit {
                rung,
                near_beats: rung * beats,
                far_beats: 2.0 * rung * beats,
                lock,
                flip,
                smear: (1.0 - lock.max(flip)).max(0.0),
                emergent_bpm: if flip >= FLIP_THRESHOLD { Some(emergent_bpm) } else { None },
                emergent_strength,
            }
        })
        .collect()
}

/// The strongest peak of `profile` within `EMERGENT_SEARCH_RATIO` of
/// `centre_bpm`, and the dry profile's strength at that same tempo.
fn strongest_near(profile: &[TempoPeak], dry: &[TempoPeak], centre_bpm: f64) -> (f64, f64, f64) {
    let low = centre_bpm * (1.0 - EMERGENT_SEARCH_RATIO);
    let high = centre_bpm * (1.0 + EMERGENT_SEARCH_RATIO);
    let mut best: Option<(usize, f64)> = None;
    for (index, peak) in profile.iter().enumerate() {
        if peak.bpm < low || peak.bpm > high {
            continue;
        }
        if best.is_none_or(|(_, strength)| peak.strength > strength) {
            best = Some((index, peak.strength));
        }
    }
    match best {
        Some((index, strength)) => (profile[index].bpm, strength, dry.get(index).map_or(0.0, |peak| peak.strength)),
        None => (centre_bpm, 0.0, 0.0),
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RingScore {
    pub start_frame: u64,
    /// The tune's hits on the rung's teeth over one turn from this start:
    /// the find-the-beat number.
    pub three_step: f64,
    /// The heads over the turn on the turn's own onsets.
    pub lock: f64,
    pub flip: f64,
    pub smear: f64,
    /// How much of the turn is hits: the share of its envelope more than a
    /// deviation above the tune's mean.
    pub onset_density: f64,
}

/// One ring, scored: the turn starting at `start_frame` (source frames),
/// `frames_per_turn` long, against the comb of rung `rung` (teeth at every
/// `rung` of the turn, each ±30 ms wide). `sample_rate` maps source frames
/// onto the envelope's frames.
pub fn ring_score(
    envelope: &[f32],
    fps: f64,
    sample_rate: f64,
    frames_per_turn: f64,
    rung: f64,
    start_frame: u64,
) -> RingScore {
    let empty = RingScore { start_frame, three_step: 0.0, lock: 0.0, flip: 0.0, smear: 1.0, onset_density: 0.0 };
    if envelope.is_empty() || !fps.is_finite() || fps <= 0.0 || !sample_rate.is_finite() || sample_rate <= 0.0 {
        return empty;
    }
    let to_index = fps / sample_rate;
    let first = (start_frame as f64 * to_index).round() as usize;
    let length = (frames_per_turn * to_index).round() as usize;
    if length < 4 || first + length > envelope.len() {
        return empty;
    }
    let whole = standardised(envelope);
    let loop_raw: Vec<f64> = whole[first..first + length].to_vec();
    let density = loop_raw.iter().filter(|value| **value > 1.0).count() as f64 / length as f64;
    let mut turn = loop_raw;
    standardise(&mut turn);
    let half_width = ((TOOTH_HALF_SECONDS * fps).round() as usize).max(1);
    let mut comb = vec![0.0_f64; length];
    let mut phase = 0.0;
    let rung = if rung.is_finite() && rung > 0.0 { rung } else { 1.0 / 3.0 };
    while phase < 1.0 - 1e-9 {
        let centre = (phase * length as f64).round() as usize;
        let from = centre.saturating_sub(half_width);
        let to = (centre + half_width).min(length);
        for tooth in comb.iter_mut().take(to).skip(from) {
            *tooth = 1.0;
        }
        phase += rung;
    }
    let mass: f64 = comb.iter().sum::<f64>().max(1.0);
    let three_step = turn.iter().zip(comb.iter()).map(|(a, b)| a * b).sum::<f64>() / mass;
    let shift = |by: f64| -> Vec<f64> {
        let offset = ((by * length as f64).round() as usize) % length;
        (0..length).map(|index| turn[(index + length - offset) % length]).collect()
    };
    let near = shift(rung);
    let far = shift(2.0 * rung);
    let lock = (0..length)
        .map(|index| turn[index] * (near[index] * 0.58 + far[index] * 0.42))
        .sum::<f64>()
        / length as f64;
    let flip = three_step;
    RingScore {
        start_frame,
        three_step,
        lock,
        flip,
        smear: (1.0 - lock.max(flip)).max(0.0),
        onset_density: density,
    }
}

/// `ring_score` at every `step_frames` from `from_frame` across
/// `span_frames`: the find-the-beat curve.
#[allow(clippy::too_many_arguments)]
pub fn phase_scan(
    envelope: &[f32],
    fps: f64,
    sample_rate: f64,
    frames_per_turn: f64,
    rung: f64,
    from_frame: u64,
    span_frames: u64,
    step_frames: u64,
) -> Vec<RingScore> {
    let step = step_frames.max(1);
    let mut out = Vec::new();
    let mut at = from_frame;
    while at <= from_frame + span_frames {
        out.push(ring_score(envelope, fps, sample_rate, frames_per_turn, rung, at));
        at += step;
    }
    out
}

// MARK: Reach

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Reach {
    pub genre: String,
    /// The RPM that lands the genre's felt tempo, inside the fader.
    pub rpm: f64,
    pub rung: f64,
    pub lands_bpm: f64,
    /// The pulse the rung adds at that RPM.
    pub adds_bpm: f64,
    /// What the move costs the pitch.
    pub sub_cents: f64,
    pub score: f64,
    pub feel: String,
}

struct Genre {
    name: &'static str,
    /// The tempo the tune's own beat should land on.
    felt_bpm: f64,
    /// The fraction of a beat the near head should stand at for the feel,
    /// the alternatives it may take, and whether the feel wants the heads
    /// on the grid (lock) or off it (flip).
    wants: &'static [f64],
    feel: &'static str,
}

const GENRES: [Genre; 5] = [
    Genre { name: "dubstep", felt_bpm: 70.0, wants: &[2.0 / 3.0, 4.0 / 5.0], feel: "flip" },
    Genre { name: "dub", felt_bpm: 75.0, wants: &[0.5], feel: "lock" },
    Genre { name: "house", felt_bpm: 124.0, wants: &[0.5], feel: "lock" },
    Genre { name: "footwork", felt_bpm: 160.0, wants: &[2.0 / 3.0], feel: "flip" },
    Genre { name: "jungle", felt_bpm: 170.0, wants: &[0.25], feel: "lock" },
];

/// A number for a chip, to nine places: `0.8 - 0.8` off a rung times a
/// beat count is `1e-16`, and a score of one must read as one after it
/// has crossed a JSON boundary and back.
fn tidy(value: f64) -> f64 {
    if value.is_finite() { (value * 1e9).round() / 1e9 } else { value }
}

/// Where each genre is from here: the RPM that lands its felt tempo
/// (clamped to the fader), the rung whose head stands nearest the feel's
/// fraction of a beat, and a score that is the tempo's closeness times the
/// rung's fit. Arithmetic only — a rung's fit on this particular tune is
/// `rung_fits`' business — so a chip can say what it will do before the
/// needle drops.
pub fn reach(bpm: f64, cut_rpm: f64, fader_min_rpm: f64, fader_max_rpm: f64) -> Vec<Reach> {
    let beats = beats_per_turn(bpm, cut_rpm);
    if beats <= 0.0 {
        return Vec::new();
    }
    let (fader_min, fader_max) = (fader_min_rpm.min(fader_max_rpm), fader_max_rpm.max(fader_min_rpm));
    GENRES
        .iter()
        .map(|genre| {
            let wanted_rpm = cut_rpm * genre.felt_bpm / bpm;
            let rpm = wanted_rpm.clamp(fader_min, fader_max);
            let lands = bpm * rpm / cut_rpm;
            let closeness = (1.0 - (lands / genre.felt_bpm).ln().abs() / (1.25_f64).ln()).clamp(0.0, 1.0);
            let (rung, fit) = RUNGS
                .iter()
                .map(|&rung| {
                    let head = rung * beats;
                    let fit = genre
                        .wants
                        .iter()
                        .map(|&want| (1.0 - (head - want).abs() / want).clamp(0.0, 1.0))
                        .fold(0.0, f64::max);
                    (rung, fit)
                })
                .fold((RUNGS[0], -1.0), |best, candidate| if candidate.1 > best.1 { candidate } else { best });
            Reach {
                genre: genre.name.to_owned(),
                rpm: tidy(rpm),
                rung,
                lands_bpm: tidy(lands),
                adds_bpm: tidy(rpm / rung),
                sub_cents: tidy(1200.0 * (rpm / cut_rpm).log2()),
                score: tidy(closeness * fit),
                feel: genre.feel.to_owned(),
            }
        })
        .collect()
}

// MARK: Proposals

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StepProposal {
    pub start_frame: u64,
    pub rung: f64,
    pub rpm: f64,
    pub reason: String,
    pub score: f64,
}

/// What a proposal is measured against: the side's geometry.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProposalContext {
    pub frames_per_turn: f64,
    pub frames_per_beat: f64,
}

/// A ring reads as found at and above this three-step fit.
pub const FOUND_THRESHOLD: f64 = 0.5;

/// The next platter step, from the side's ring scores: within sixteen
/// turns of the needle, a drop (dense) on odd steps and a skank (sparse)
/// on even ones where one is found, else the best fit of any kind, and
/// never the ring just taken unless nothing else clears `FOUND_THRESHOLD`.
pub fn propose_next_step(
    side: &[RingScore],
    steps_so_far: &[StepProposal],
    target: &Reach,
    needle_frame: u64,
    context: ProposalContext,
) -> Option<StepProposal> {
    if side.is_empty() {
        return None;
    }
    let reach_frames = (context.frames_per_turn * 16.0).max(1.0);
    let near: Vec<&RingScore> = side
        .iter()
        .filter(|ring| (ring.start_frame as f64 - needle_frame as f64).abs() <= reach_frames)
        .collect();
    let candidates: Vec<&RingScore> = if near.is_empty() { side.iter().collect() } else { near };
    let mut densities: Vec<f64> = candidates.iter().map(|ring| ring.onset_density).collect();
    densities.sort_by(|left, right| left.partial_cmp(right).unwrap_or(std::cmp::Ordering::Equal));
    let median = densities[densities.len() / 2];
    let want_drop = steps_so_far.len() % 2 == 0;
    let last_taken = steps_so_far.last().map(|step| step.start_frame);
    let kind_of = |ring: &RingScore| if ring.onset_density >= median { "drop" } else { "skank" };
    let by_fit = |left: &&RingScore, right: &&RingScore| {
        left.three_step.partial_cmp(&right.three_step).unwrap_or(std::cmp::Ordering::Equal)
    };
    let not_last = |ring: &&RingScore| Some(ring.start_frame) != last_taken;
    // The wanted kind, where one clears the found threshold; else the best
    // fit of any kind; else, when nothing else clears it, the ring just
    // taken may come round again.
    let wanted = candidates
        .iter()
        .copied()
        .filter(not_last)
        .filter(|ring| (kind_of(ring) == "drop") == want_drop && ring.three_step >= FOUND_THRESHOLD)
        .max_by(by_fit);
    let chosen = match wanted.or_else(|| candidates.iter().copied().filter(not_last).max_by(by_fit)) {
        Some(ring) if ring.three_step >= FOUND_THRESHOLD => ring,
        other => candidates.iter().copied().max_by(by_fit).or(other)?,
    };
    let beat_in_bar = if context.frames_per_beat > 0.0 {
        ((chosen.start_frame as f64 / context.frames_per_beat).rem_euclid(4.0)).floor() as u32 + 1
    } else {
        1
    };
    Some(StepProposal {
        start_frame: chosen.start_frame,
        rung: target.rung,
        rpm: target.rpm,
        reason: format!("{} on {}, fit {:.2}", kind_of(chosen), beat_in_bar, chosen.three_step),
        score: chosen.three_step,
    })
}

// MARK: The bar as a log

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StepKind {
    Platter,
    Bed,
}

/// A step of the bar, as the log needs it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Step {
    pub kind: StepKind,
    pub ring_start_frame: u64,
    pub rung: f64,
    pub rpm: f64,
    pub turns: u32,
}

/// A bed: a ring the room plays as a voice under the platter, and the
/// offline render mixes in as a one-ring log of its own.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Bed {
    pub ring_start_frame: u64,
    pub rung: f64,
    pub rpm: f64,
    pub turns: u32,
    /// Where in the bar the bed starts, in output frames.
    pub at_frame: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StepsPerformance {
    pub performance: ScratchPerformance,
    pub beds: Vec<Bed>,
}

/// The rung's place on the ladder, or the nearest one.
pub fn rung_index(rung: f64) -> usize {
    RUNGS
        .iter()
        .enumerate()
        .min_by(|left, right| (left.1 - rung).abs().partial_cmp(&(right.1 - rung).abs()).unwrap_or(std::cmp::Ordering::Equal))
        .map_or(4, |(index, _)| index)
}

/// The SPREAD amount that lands exactly on a rung: the engine steps the
/// ladder as `ceil(amount × 6)`, so each rung's centre is `(i + ½) / 6`.
pub fn rung_amount(rung: f64) -> f64 {
    (rung_index(rung) as f64 + 0.5) / RUNGS.len() as f64
}

fn event(kind: ScratchPerformanceEventType, frame_offset: i64) -> ScratchPerformanceEvent {
    ScratchPerformanceEvent {
        event_type: kind,
        frame_offset,
        position_frames: None,
        rate: None,
        impulse: None,
        grip: None,
        resume_playback: None,
        cancelled: None,
        preset: None,
        clicks: None,
        value: None,
        active: None,
        pressure: None,
        contact_count: None,
        pointer_kind: None,
        radius: None,
        field: None,
        scene: None,
    }
}

/// The bar as a take: the platter steps become a schema-5 performance
/// with no gestures — a `locked-groove` at each turn boundary, a `pitch`
/// where the RPM changes, a `vinyl-vfx` where the rung does — and the bed
/// steps come back beside it for the room to play as voices.
pub fn steps_to_performance(
    steps: &[Step],
    world: ScratchPerformanceWorld,
    sample_rate: f64,
    native_rpm: f64,
    id: &str,
    name: &str,
) -> StepsPerformance {
    let native_rpm = if native_rpm.is_finite() && native_rpm > 0.0 { native_rpm } else { 45.0 };
    let sample_rate = if sample_rate.is_finite() && sample_rate > 0.0 { sample_rate } else { 48_000.0 };
    let platter: Vec<&Step> = steps.iter().filter(|step| step.kind == StepKind::Platter).collect();
    let first = platter.first().copied();
    let mut events = Vec::new();
    let mut beds = Vec::new();
    let mut offset = 0.0_f64;
    let mut last_rpm: Option<f64> = None;
    let mut last_rung: Option<usize> = None;
    let mut bed_cursor = 0.0_f64;
    for step in steps {
        if step.kind == StepKind::Bed {
            beds.push(Bed {
                ring_start_frame: step.ring_start_frame,
                rung: step.rung,
                rpm: step.rpm,
                turns: step.turns.max(1),
                at_frame: bed_cursor.round() as u64,
            });
            continue;
        }
        let rpm = if step.rpm.is_finite() && step.rpm > 0.0 { step.rpm } else { native_rpm };
        let at = offset.round() as i64;
        let mut lock = event(ScratchPerformanceEventType::LockedGroove, at);
        lock.active = Some(true);
        lock.position_frames = Some(step.ring_start_frame as f64);
        events.push(lock);
        if last_rpm.is_none_or(|previous| (previous - rpm).abs() > 1e-9) {
            let mut pitch = event(ScratchPerformanceEventType::Pitch, at);
            pitch.value = Some(rpm);
            events.push(pitch);
            last_rpm = Some(rpm);
        }
        let index = rung_index(step.rung);
        if last_rung != Some(index) {
            let mut vfx = event(ScratchPerformanceEventType::VinylVfx, at);
            vfx.scene = Some(2);
            vfx.value = Some(rung_amount(step.rung));
            events.push(vfx);
            last_rung = Some(index);
        }
        let frames_per_turn = sample_rate * 60.0 / rpm;
        offset += frames_per_turn * f64::from(step.turns.max(1));
        bed_cursor = offset;
    }
    let duration_frames = offset.round() as i64;
    let first_rpm = first.map_or(native_rpm, |step| if step.rpm.is_finite() && step.rpm > 0.0 { step.rpm } else { native_rpm });
    let first_ring = first.map_or(0.0, |step| step.ring_start_frame as f64);
    let mut world = world;
    world.locked_groove_start = first_ring;
    world.vfx_scene = 2;
    world.vfx_amount = first.map_or(rung_amount(RUNGS[4]), |step| rung_amount(step.rung));
    let performance = ScratchPerformance {
        id: id.to_owned(),
        schema_version: schema::SCHEMA_VERSION,
        name: name.to_owned(),
        record_hash: String::new(),
        release_id: String::new(),
        created_at: String::new(),
        replay_seed: schema::replay_seed(id),
        source_sample_rate: sample_rate,
        output_sample_rate: sample_rate,
        duration_frames,
        duration_ms: duration_frames as f64 / sample_rate * 1_000.0,
        engine: ScratchPerformanceEngine {
            name: "vin.yl.player.acoustic".to_owned(),
            version: schema::ENGINE_VERSION,
            gate_algorithm_version: schema::GATE_ALGORITHM_VERSION,
            record_profile: String::new(),
            native_rpm,
        },
        initial_state: ScratchPerformanceInitialState {
            position_frames: first_ring,
            rotation_degrees: 0.0,
            rpm: first_rpm,
            native_rpm,
            playback_rate: first_rpm / native_rpm,
            volume: 1.0,
            crossfader: 0.5,
            manual_crossfader: 0.5,
            motor_running: true,
            playing: true,
            needle_lifted: false,
            preset: "baby".to_owned(),
            clicks: 1,
            fader_curve: "sharp-0.08".to_owned(),
            high_frequency_acceleration_limit: 0.0,
            stylus_tracing_limit: 0.0,
            world: Some(world),
        },
        events,
        effects: ScratchPerformanceEffects {
            acoustic: true,
            surface: true,
            slipmat_response: None,
            full_scratch_grip_locked: None,
            crossfader_touch_active: None,
            crossfader_touch_gain: None,
            deck_effect_names: vec!["BEATMAKER".to_owned()],
        },
    };
    StepsPerformance { performance, beds }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f64 = 22_050.0;

    /// A click train: `bpm` clicks a minute, `seconds` long, at 22.05 kHz.
    fn clicks(bpm: f64, seconds: f64) -> Vec<f32> {
        let mut out = vec![0.0_f32; (seconds * SR) as usize];
        let period = SR * 60.0 / bpm;
        let mut at = 0.0;
        while (at as usize) + 64 < out.len() {
            let start = at as usize;
            for (index, sample) in out[start..start + 64].iter_mut().enumerate() {
                *sample = (1.0 - index as f32 / 64.0) * if index % 2 == 0 { 0.8 } else { -0.8 };
            }
            at += period;
        }
        out
    }

    #[test]
    fn the_ladder_is_the_engines() {
        #[cfg(not(feature = "record-player"))]
        assert_eq!(RUNGS, crate::vinyl_vfx::THREE_NEEDLE_SPACINGS);
        assert!((rung_amount(1.0 / 3.0) - 0.75).abs() < 1e-9);
        assert_eq!(rung_index(0.34), 4);
        assert_eq!(rung_index(1.0 / 16.0), 0);
    }

    #[test]
    fn a_click_train_on_a_45_turns_two_point_four_beats_and_the_third_rung_adds_135() {
        assert!((beats_per_turn(108.0, 45.0) - 2.4).abs() < 1e-12);
        let audio = clicks(108.0, 30.0);
        let (envelope, fps) = onset_envelope(&audio, SR);
        assert!(envelope.len() > 4_000);
        let fits = rung_fits(&envelope, fps, 108.0, 45.0);
        assert_eq!(fits.len(), 6);
        let third = &fits[4];
        assert!((third.rung - 1.0 / 3.0).abs() < 1e-12);
        assert!((third.near_beats - 0.8).abs() < 1e-9);
        let pulse = third.emergent_bpm.expect("the third rung adds a pulse");
        // The profile reads the autocorrelation a frame either side of the
        // lag, and a frame at 172 fps is 2.3 BPM wide at 135, so the peak is
        // a plateau three or four BPM wide and the reference reads its low
        // edge (131 for AFTER DARK's 135). Held to the plateau, not the centre.
        assert!((pulse - 135.0).abs() <= 4.0, "emergent pulse at {pulse}");
        assert!(third.flip > FLIP_THRESHOLD, "flip {}", third.flip);
        // The dry train has no pulse at 0.8 of a beat.
        let signal = standardised(&envelope);
        let acf = autocorrelation(&signal, (fps * 3.0) as usize);
        assert!(acf_at(&acf, fps, 60.0 / 135.0) < 0.2);
    }

    #[test]
    fn a_ring_with_hits_on_three_teeth_is_found_and_lost_a_quarter_tooth_off() {
        let frames_per_turn = SR * 60.0 / 45.0;
        let hop = 128.0;
        let fps = SR / hop;
        let turn_frames = (frames_per_turn / hop).round() as usize;
        // Six turns of a three-tooth pattern in envelope frames, with a
        // hit standing a deviation and more above a quiet floor.
        let mut envelope = vec![0.0_f32; turn_frames * 6];
        for turn in 0..6 {
            for tooth in 0..3 {
                let at = turn * turn_frames + tooth * turn_frames / 3;
                envelope[at] = 8.0;
            }
        }
        let at_phase = ring_score(&envelope, fps, SR, frames_per_turn, 1.0 / 3.0, frames_per_turn as u64);
        // A one-frame hit inside a ±30 ms tooth (five frames each side)
        // reads diluted by the tooth's width, and the tooth at the seam is
        // half off the turn, as the reference's is: 0.94 is a perfect ring.
        assert!(at_phase.three_step >= 0.9, "fit at the phase {}", at_phase.three_step);
        let quarter_tooth = (frames_per_turn / 3.0 / 4.0) as u64;
        let off = ring_score(&envelope, fps, SR, frames_per_turn, 1.0 / 3.0, frames_per_turn as u64 + quarter_tooth);
        assert!(off.three_step < 0.0, "fit off the phase {}", off.three_step);
        let scan = phase_scan(&envelope, fps, SR, frames_per_turn, 1.0 / 3.0, frames_per_turn as u64, frames_per_turn as u64, (frames_per_turn / 32.0) as u64);
        let best = scan.iter().max_by(|a, b| a.three_step.partial_cmp(&b.three_step).unwrap()).unwrap();
        // The pattern repeats every third of a turn, so the scan's best is
        // any of those, within the tooth's ±30 ms.
        let third = frames_per_turn / 3.0;
        let off_a_tooth = (best.start_frame as f64 - frames_per_turn).rem_euclid(third);
        let off_a_tooth = off_a_tooth.min(third - off_a_tooth);
        assert!(off_a_tooth <= TOOTH_HALF_SECONDS * SR, "best at {} is {} frames off a tooth", best.start_frame, off_a_tooth);
        assert!(best.three_step >= 0.9);
    }


    /// The reference's onset envelope of Lori Asha — AFTER DARK, 64–124 s
    /// (`scripts/research/needle-fit-reference.py --dump-envelope`), and the
    /// numbers it read off it in `after-dark.json`: the port is held to
    /// the same tune.
    fn after_dark() -> (Vec<f32>, serde_json::Value) {
        let bytes = include_bytes!("../tests/fixtures/needle-fit/after-dark.f32");
        let envelope: Vec<f32> = bytes.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
        let reference: serde_json::Value =
            serde_json::from_str(include_str!("../tests/fixtures/needle-fit/after-dark.json")).unwrap();
        (envelope, reference)
    }

    #[test]
    fn after_dark_flips_on_the_third_rung_and_the_phase_scan_finds_the_reference_ring() {
        let (envelope, reference) = after_dark();
        let fps = reference["fps"].as_f64().unwrap();
        let bpm = reference["bpm"].as_f64().unwrap();
        let cut_rpm = reference["cutRpm"].as_f64().unwrap();
        assert_eq!(envelope.len(), reference["frames"].as_u64().unwrap() as usize);
        assert!((fps - ENVELOPE_FPS).abs() < 1e-9);

        // The dry tune: a beat at 108, and nothing on the triplet.
        let signal = standardised(&envelope);
        let acf = autocorrelation(&signal, (fps * 3.0) as usize);
        let dry = &reference["rungs"]["dry"];
        for (name, lag) in [("half", 120.0 / bpm), ("eighth", 30.0 / bpm), ("sixteenth", 15.0 / bpm)] {
            assert!((acf_at(&acf, fps, lag) - dry[name].as_f64().unwrap()).abs() < 0.02, "dry {name}");
        }
        assert!((acf_at(&acf, fps, 60.0 / bpm) - dry["beat"].as_f64().unwrap()).abs() < 0.02);
        assert!(acf_at(&acf, fps, 60.0 / bpm * 2.0 / 3.0) <= 0.0, "the dry tune has no triplet");
        let top = tempo_top(&tempo_profile(&acf, fps), 1);
        assert!((top[0].bpm - 108.0).abs() <= 1.0, "the dry tune reads {}", top[0].bpm);

        // The third rung adds the pulse the reference measured at 131.
        let fits = rung_fits(&envelope, fps, bpm, cut_rpm);
        let third = &fits[4];
        let reference_third = reference["rungs"]["cut_45.0"][4].clone();
        assert!((reference_third["rung"].as_f64().unwrap() - third.rung).abs() < 1e-9);
        let reference_pulse = reference_third["top"][2][0].as_f64().unwrap();
        let pulse = third.emergent_bpm.expect("the third rung adds a pulse");
        assert!((pulse - reference_pulse).abs() <= 3.0, "emergent pulse at {pulse}, the reference read {reference_pulse}");
        // The reference read 0.415 for the pulse through its saturating
        // emulation; the port's linear reading of the same heads is lower,
        // and the flip — the pulse less the dry tune there — is what the
        // room shows.
        assert!(third.emergent_strength >= 0.2, "emergent strength {}", third.emergent_strength);
        assert!(third.flip >= FLIP_THRESHOLD, "flip {}", third.flip);
        assert!(fits.iter().all(|fit| fit.flip <= third.flip), "the third rung flips hardest");
        // The 3/8 rung's search window holds the tune's own beat, and
        // adds nothing.
        assert!(fits[5].emergent_bpm.is_none());

        // The phase scan across the bar at 80 s finds the ring the reference found.
        let phase = &reference["phase"];
        let sample_rate = reference["sampleRate"].as_f64().unwrap();
        let window_start = reference["windowStartSeconds"].as_f64().unwrap();
        let base = phase["baseSeconds"].as_f64().unwrap() - window_start;
        let frames_per_turn = sample_rate * 60.0 / cut_rpm;
        let beat_frames = sample_rate * 60.0 / bpm;
        let scan = phase_scan(
            &envelope,
            fps,
            sample_rate,
            frames_per_turn,
            1.0 / 3.0,
            (base * sample_rate).round() as u64,
            (4.0 * beat_frames).round() as u64,
            (frames_per_turn / 32.0).round() as u64,
        );
        let best = scan.iter().max_by(|a, b| a.three_step.partial_cmp(&b.three_step).unwrap()).unwrap();
        let best_beats = (best.start_frame as f64 - base * sample_rate) / beat_frames;
        let reference_beats = phase["bestStartBeats"].as_f64().unwrap();
        let reference_fit = phase["bestThreeStep"].as_f64().unwrap();
        assert!((best_beats - reference_beats).abs() <= 0.06, "best ring at {best_beats} beats, the reference's at {reference_beats}");
        assert!((best.three_step - reference_fit).abs() <= 0.05, "best fit {}, the reference's {reference_fit}", best.three_step);
        assert!(best.three_step >= FOUND_THRESHOLD);
    }

    #[test]
    fn the_wobble_is_doppler() {
        assert!((detune_cents(0.05, 1.0, 0.4444) - 163.0).abs() < 2.0);
        assert!((detune_cents(0.03, 2.0, 0.4444) - 35.0).abs() < 1.5);
        assert_eq!(detune_cents(0.0, 1.0, 0.4444), 0.0);
    }

    #[test]
    fn reach_lands_the_zone_and_names_the_rung() {
        let reaches = reach(108.0, 45.0, 16.0, 90.0);
        assert_eq!(reaches.len(), 5);
        let dubstep = reaches.iter().find(|r| r.genre == "dubstep").unwrap();
        assert!((dubstep.rpm - 29.17).abs() < 0.05, "dubstep at {}", dubstep.rpm);
        assert!((dubstep.lands_bpm - 70.0).abs() < 0.1);
        assert!((dubstep.rung - 1.0 / 3.0).abs() < 1e-9, "dubstep's rung {}", dubstep.rung);
        assert!(dubstep.sub_cents < -700.0);
        let house = reaches.iter().find(|r| r.genre == "house").unwrap();
        assert!((house.rung - 3.0 / 16.0).abs() < 1e-9);
        assert!(house.score > 0.8);
        // A fader that cannot reach the zone says so in the score.
        let narrow = reach(108.0, 45.0, 40.0, 50.0);
        assert!(narrow.iter().find(|r| r.genre == "dubstep").unwrap().score < 0.2);
    }

    #[test]
    fn a_proposal_alternates_and_never_repeats_the_ring_just_taken() {
        let frames_per_turn = 64_000.0;
        let side: Vec<RingScore> = (0..10)
            .map(|index| RingScore {
                start_frame: index * 64_000,
                three_step: if index % 2 == 0 { 0.9 } else { 0.6 },
                lock: 0.0,
                flip: 0.0,
                smear: 0.0,
                onset_density: if index % 2 == 0 { 0.3 } else { 0.05 },
            })
            .collect();
        let target = reach(108.0, 45.0, 16.0, 90.0).into_iter().find(|r| r.genre == "dubstep").unwrap();
        let context = ProposalContext { frames_per_turn, frames_per_beat: 26_666.0 };
        let first = propose_next_step(&side, &[], &target, 0, context).unwrap();
        assert!(first.reason.starts_with("drop"), "{}", first.reason);
        let second = propose_next_step(&side, &[first.clone()], &target, first.start_frame, context).unwrap();
        assert_ne!(second.start_frame, first.start_frame);
        assert!(second.reason.starts_with("skank"), "{}", second.reason);
        assert_eq!(second.rung, target.rung);
        assert_eq!(second.rpm, target.rpm);
        let json = serde_json::to_string(&second).unwrap();
        let back: StepProposal = serde_json::from_str(&json).unwrap();
        assert_eq!(back, second);
    }

    #[test]
    fn a_bar_of_steps_is_a_take_that_normalises() {
        let steps = vec![
            Step { kind: StepKind::Platter, ring_start_frame: 64_000, rung: 1.0 / 3.0, rpm: 33.3333, turns: 1 },
            Step { kind: StepKind::Bed, ring_start_frame: 128_000, rung: 1.0 / 3.0, rpm: 33.3333, turns: 4 },
            Step { kind: StepKind::Platter, ring_start_frame: 192_000, rung: 1.0 / 3.0, rpm: 33.3333, turns: 1 },
            Step { kind: StepKind::Platter, ring_start_frame: 64_000, rung: 3.0 / 16.0, rpm: 45.0, turns: 2 },
        ];
        let out = steps_to_performance(&steps, ScratchPerformanceWorld::default(), 48_000.0, 45.0, "bar-1", "BAR 1");
        assert_eq!(out.beds.len(), 1);
        assert_eq!(out.beds[0].at_frame, 86_400);
        let performance = out.performance;
        assert_eq!(performance.initial_state.world.as_ref().unwrap().locked_groove_start, 64_000.0);
        let names: Vec<&str> = performance.events.iter().map(|event| event.event_type.name()).collect();
        assert!(names.iter().all(|name| schema::EVENT_TYPES.contains(name)));
        assert_eq!(names.iter().filter(|name| **name == "locked-groove").count(), 3);
        assert_eq!(names.iter().filter(|name| **name == "pitch").count(), 2, "the RPM changed once after the first");
        assert_eq!(names.iter().filter(|name| **name == "vinyl-vfx").count(), 2);
        assert_eq!(performance.duration_frames, 86_400 * 2 + 128_000);
        let normalised = schema::normalize_scratch_performance(performance, 48_000.0, 48_000.0).expect("the bar normalises");
        assert_eq!(normalised.events.len(), 7);
        assert!(normalised.events.windows(2).all(|pair| pair[0].frame_offset <= pair[1].frame_offset));
    }
}
