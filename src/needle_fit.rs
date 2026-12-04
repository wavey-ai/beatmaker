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
//! the web half, whose measurements on AFTER DARK are the fixture in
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

/// The rate the reference measured at, and the rate every envelope is read
/// at whatever the deck is running. The flux window is 1024 samples on a
/// 128 hop *there*; scaling that up to the deck's 48 kHz rounded the window
/// to 4096 samples — 85 ms against the reference's 46 ms, a different
/// measurement wearing the same name and a different fit for every ring. So
/// the tune is decimated to the reference's rate first and the envelope is
/// the reference's at any input rate.
pub const REFERENCE_RATE: f64 = 22_050.0;
const REFERENCE_HOP: usize = 128;
const REFERENCE_WINDOW: usize = 1024;
/// The envelope's frame rate the reference read at: 22 050 / 128.
pub const ENVELOPE_FPS: f64 = REFERENCE_RATE / REFERENCE_HOP as f64;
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

/// Band-limited decimation to `REFERENCE_RATE`, so a tune recorded at any
/// rate is measured by the reference's own window. A box average the width
/// of the ratio is the anti-alias — without it the deck's top octave folds
/// down into the flux and every onset reads a little louder than it is —
/// and the read between input samples is linear.
fn at_reference_rate(samples: &[f32], sample_rate: f64) -> Vec<f32> {
    let ratio = sample_rate / REFERENCE_RATE;
    if (ratio - 1.0).abs() < 1e-9 {
        return samples.to_vec();
    }
    let out_len = ((samples.len() as f64 / ratio).floor() as usize).max(1);
    let half = ((ratio - 1.0).max(0.0) * 0.5).round() as usize;
    (0..out_len)
        .map(|index| {
            let centre = index as f64 * ratio;
            let low = centre.floor() as usize;
            let fraction = centre - low as f64;
            let read = |at: usize| {
                f64::from(
                    samples
                        .get(at.min(samples.len() - 1))
                        .copied()
                        .unwrap_or(0.0),
                )
            };
            let interpolated = read(low) * (1.0 - fraction) + read(low + 1) * fraction;
            if half == 0 {
                return interpolated as f32;
            }
            let from = low.saturating_sub(half);
            let to = (low + half + 1).min(samples.len());
            let sum: f64 = (from..to).map(read).sum();
            (sum / (to - from) as f64) as f32
        })
        .collect()
}

/// The reference's onset envelope and its frame rate.
///
/// Spectral flux: a Hann window of 1024 samples every 128 at 22.05 kHz, the
/// magnitude spectrum compressed as `ln(1 + 50·mag)`, the positive
/// differences from the previous frame summed, then the whole envelope
/// standardised (zero mean, unit deviation). The tune is brought to the
/// reference's rate first, so the frame rate is `ENVELOPE_FPS` whatever
/// came in.
pub fn onset_envelope(samples: &[f32], sample_rate: f64) -> (Vec<f32>, f64) {
    if samples.is_empty() || !sample_rate.is_finite() || sample_rate <= 0.0 {
        return (Vec::new(), ENVELOPE_FPS);
    }
    let samples = at_reference_rate(samples, sample_rate);
    let samples = samples.as_slice();
    let (hop, window, fps) = (REFERENCE_HOP, REFERENCE_WINDOW, ENVELOPE_FPS);
    if samples.len() < window + hop {
        return (Vec::new(), fps);
    }
    let frames = (samples.len() - window) / hop;
    let hann: Vec<f64> = (0..window)
        .map(|index| 0.5 - 0.5 * (2.0 * PI * index as f64 / (window - 1) as f64).cos())
        .collect();
    let mut real = vec![0.0_f64; window];
    let mut imaginary = vec![0.0_f64; window];
    let bins = window / 2 + 1;
    let mut current = vec![0.0_f64; bins];
    let mut previous = vec![0.0_f64; bins];
    let mut has_previous = false;
    let mut envelope = Vec::with_capacity(frames);
    for frame in 0..frames {
        let start = frame * hop;
        for index in 0..window {
            real[index] = f64::from(samples[start + index]) * hann[index];
            imaginary[index] = 0.0;
        }
        fft_in_place(&mut real, &mut imaginary);
        for bin in 0..bins {
            current[bin] =
                (1.0 + 50.0 * (real[bin] * real[bin] + imaginary[bin] * imaginary[bin]).sqrt())
                    .ln();
        }
        let flux = if has_previous {
            current
                .iter()
                .zip(previous.iter())
                .map(|(now, before)| (now - before).max(0.0))
                .sum::<f64>()
        } else {
            0.0
        };
        envelope.push(flux);
        std::mem::swap(&mut current, &mut previous);
        has_previous = true;
    }
    standardise(&mut envelope);
    (
        envelope.into_iter().map(|value| value as f32).collect(),
        fps,
    )
}

fn standardise(values: &mut [f64]) {
    if values.is_empty() {
        return;
    }
    let count = values.len() as f64;
    let mean = values.iter().sum::<f64>() / count;
    let variance = values
        .iter()
        .map(|value| (value - mean).powi(2))
        .sum::<f64>()
        / count;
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
    let zero: f64 = envelope
        .iter()
        .map(|value| value * value)
        .sum::<f64>()
        .max(1e-12);
    (0..max_lag)
        .map(|lag| {
            let sum: f64 = (0..n - lag)
                .map(|index| envelope[index] * envelope[index + lag])
                .sum();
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
    acf[from..to]
        .iter()
        .copied()
        .fold(f64::NEG_INFINITY, f64::max)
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
    sorted.sort_by(|left, right| {
        right
            .strength
            .partial_cmp(&left.strength)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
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
        (
            0isize,
            1.0 + NEAR_HEAD_GAIN * NEAR_HEAD_GAIN + FAR_HEAD_GAIN * FAR_HEAD_GAIN,
        ),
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
        .map(|lag| {
            taps.iter()
                .map(|(shift, weight)| weight * read(lag - shift))
                .sum()
        })
        .collect();
    let zero = out.first().copied().unwrap_or(1.0).max(1e-12);
    out.into_iter().map(|value| value / zero).collect()
}

// MARK: The scores

/// How far a step may be shifted off its seam, either way, in turns.
pub const SWING_TURNS: f64 = 1.0 / 16.0;

/// The seam walk: `beats_per_turn` as `p/q` in lowest terms, so a locked
/// ring closes on the bar after `q` turns. A 2.4-beat ring is `12/5` — five
/// turns, three bars — and a room that does not say so leaves the person
/// wondering why the loop keeps arriving early.
///
/// The seam has to be a seam in `beats_per_turn` itself, not in the sum of
/// `q` of them, so the tolerance grows with `q`: a measured tempo is not a
/// rational number, and a loose enough test lets any tune close on any
/// turn. Nothing above `maximum_turns` is a seam the bar can hold.
const SEAM_BEATS_TOLERANCE: f64 = 0.002;

pub fn seam(beats_per_turn: f64, maximum_turns: u32) -> Option<(u32, u32)> {
    if !beats_per_turn.is_finite() || beats_per_turn <= 0.0 {
        return None;
    }
    (1..=maximum_turns.max(1)).find_map(|q| {
        let p = beats_per_turn * f64::from(q);
        ((p - p.round()).abs() < SEAM_BEATS_TOLERANCE * f64::from(q) && p.round() >= 1.0)
            .then(|| (p.round() as u32, q))
    })
}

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
            let lock = 0.58 * acf_at(&acf, fps, near_seconds)
                + 0.42 * acf_at(&acf, fps, 2.0 * near_seconds);
            let processed = head_convolved_autocorrelation(&acf, fps, near_seconds);
            let profile = tempo_profile(&processed, fps);
            let centre_bpm = cut_rpm / rung;
            let (emergent_bpm, emergent_strength, dry_there) =
                strongest_near(&profile, &dry_profile, centre_bpm);
            let flip = emergent_strength - dry_there;
            RungFit {
                rung,
                near_beats: rung * beats,
                far_beats: 2.0 * rung * beats,
                lock,
                flip,
                smear: (1.0 - lock.max(flip)).max(0.0),
                emergent_bpm: if flip >= FLIP_THRESHOLD {
                    Some(emergent_bpm)
                } else {
                    None
                },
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
        Some((index, strength)) => (
            profile[index].bpm,
            strength,
            dry.get(index).map_or(0.0, |peak| peak.strength),
        ),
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

fn empty_ring_score(start_frame: u64) -> RingScore {
    RingScore {
        start_frame,
        three_step: 0.0,
        lock: 0.0,
        flip: 0.0,
        smear: 1.0,
        onset_density: 0.0,
    }
}

struct PreparedRingScore {
    whole: Vec<f64>,
    to_index: f64,
    length: usize,
    comb: Vec<f64>,
    mass: f64,
    near_offset: usize,
    far_offset: usize,
}

impl PreparedRingScore {
    fn new(
        envelope: &[f32],
        fps: f64,
        sample_rate: f64,
        frames_per_turn: f64,
        rung: f64,
    ) -> Option<Self> {
        if envelope.is_empty()
            || !fps.is_finite()
            || fps <= 0.0
            || !sample_rate.is_finite()
            || sample_rate <= 0.0
            || !frames_per_turn.is_finite()
        {
            return None;
        }
        let to_index = fps / sample_rate;
        let length = (frames_per_turn * to_index).round() as usize;
        if length < 4 || length > envelope.len() {
            return None;
        }
        let whole = standardised(envelope);
        let half_width = ((TOOTH_HALF_SECONDS * fps).round() as usize).max(1);
        let mut comb = vec![0.0_f64; length];
        let mut phase = 0.0;
        let rung = if rung.is_finite() && rung > 0.0 {
            rung
        } else {
            1.0 / 3.0
        };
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
        let near_offset = ((rung * length as f64).round() as usize) % length;
        let far_offset = ((2.0 * rung * length as f64).round() as usize) % length;
        Some(Self {
            whole,
            to_index,
            length,
            comb,
            mass,
            near_offset,
            far_offset,
        })
    }

    fn score(&self, start_frame: u64, turn: &mut Vec<f64>) -> RingScore {
        let first = (start_frame as f64 * self.to_index).round() as usize;
        if first + self.length > self.whole.len() {
            return empty_ring_score(start_frame);
        }
        let slice = &self.whole[first..first + self.length];
        let density =
            slice.iter().filter(|value| **value > 1.0).count() as f64 / self.length as f64;
        turn.clear();
        turn.extend_from_slice(slice);
        standardise(turn);
        // The reference's own quantity — the standardised turn dotted with the
        // comb over the comb's mass — bounded to the range a fit is read in. A
        // turn whose whole energy sits inside the teeth runs past one (a ring
        // read 1.18 in the room, under a lamp that only draws to one), and a
        // proposal line that disagrees with its own lamp is worse than a
        // saturated number. Clamped rather than cosine-normalised so the value
        // stays the reference script's, which the AFTER DARK fixture holds.
        let three_step = (turn
            .iter()
            .zip(self.comb.iter())
            .map(|(a, b)| a * b)
            .sum::<f64>()
            / self.mass)
            .clamp(-1.0, 1.0);
        let length = self.length;
        let near_offset = self.near_offset;
        let far_offset = self.far_offset;
        let mut near_idx = if near_offset == 0 {
            0
        } else {
            length - near_offset
        };
        let mut far_idx = if far_offset == 0 {
            0
        } else {
            length - far_offset
        };
        let mut lock_sum = 0.0_f64;
        for &value in turn.iter() {
            lock_sum += value * (turn[near_idx] * 0.58 + turn[far_idx] * 0.42);
            near_idx += 1;
            if near_idx == length {
                near_idx = 0;
            }
            far_idx += 1;
            if far_idx == length {
                far_idx = 0;
            }
        }
        let lock = lock_sum / length as f64;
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
}

fn ring_score_prepared(
    prepared: Option<&PreparedRingScore>,
    start_frame: u64,
    turn: &mut Vec<f64>,
) -> RingScore {
    match prepared {
        Some(prepared) => prepared.score(start_frame, turn),
        None => empty_ring_score(start_frame),
    }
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
    let prepared = PreparedRingScore::new(envelope, fps, sample_rate, frames_per_turn, rung);
    let mut turn = Vec::with_capacity(prepared.as_ref().map_or(0, |p| p.length));
    ring_score_prepared(prepared.as_ref(), start_frame, &mut turn)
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
    let end = from_frame.saturating_add(span_frames);
    let count = (span_frames / step).saturating_add(1) as usize;
    let prepared = PreparedRingScore::new(envelope, fps, sample_rate, frames_per_turn, rung);
    let mut turn = Vec::with_capacity(prepared.as_ref().map_or(0, |p| p.length));
    let mut out = Vec::with_capacity(count);
    let mut at = from_frame;
    while at <= end {
        out.push(ring_score_prepared(prepared.as_ref(), at, &mut turn));
        match at.checked_add(step) {
            Some(next) => at = next,
            None => break,
        }
    }
    out
}

// MARK: Reach

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Reach {
    pub genre: String,
    /// The RPM that lands the genre, inside the fader.
    pub rpm: f64,
    pub rung: f64,
    /// The tune's own beat at that RPM: what a counter would count.
    pub lands_bpm: f64,
    /// What the body feels: the landing read in its octave and, when it was
    /// landed in the counted zone, under the genre's count — dubstep counts
    /// two to every beat the body feels.
    pub felt_bpm: f64,
    /// What a counter counts: `felt_bpm × count`.
    #[serde(default)]
    pub counted_bpm: f64,
    /// The tempo octave the landing is read in — ½ (half-time), 1, or 2.
    pub octave: f64,
    /// Which of the genre's two zones the landing sits in.
    pub zone: String,
    /// The pulse the rung adds at that RPM.
    pub adds_bpm: f64,
    /// What the move costs the pitch.
    pub sub_cents: f64,
    pub score: f64,
    pub feel: String,
    /// The grid the genre wants on top of its felt beat: the heads' pulse
    /// as a multiple of the felt tempo (dubstep's 140 over 70 is 2).
    #[serde(default)]
    pub grid_multiple: f64,
    /// Whether the heads make the grid. When the record's own beat *is*
    /// the grid — a 140 record felt at 70 — the grid is in the record, the
    /// heads have nothing to add for it, and `grid_rung` is the feel's rung.
    #[serde(default)]
    pub grid_from_heads: bool,
    /// The rung that lands that grid on *this* record: `cut_rpm ÷ (k × BPM₀)`
    /// for the `k` pulses the heads must add per beat the record plays.
    #[serde(default)]
    pub grid_rung: f64,
    /// The pulse it adds — `k × felt` exactly, by construction.
    #[serde(default)]
    pub grid_pulse_bpm: f64,
    /// Whether the heads can stand there.
    #[serde(default)]
    pub grid_reachable: bool,
}

/// A genre is two tempo zones, not one number. A tune can be *counted* in
/// one and *felt* in the other an octave away — dubstep is counted at 140
/// and felt at 70 — and a record can be landed in either by the same move.
/// Reading one felt number only, as this table first did, sent a 119.8 BPM
/// record to 26.3 RPM to make a 70: nearly an octave down, when 52.6 RPM
/// lands the same music counted.
struct Genre {
    name: &'static str,
    /// Where the music is counted, low and high.
    counted: (f64, f64),
    /// Where the body feels it, low and high.
    felt: (f64, f64),
    /// The fraction of a beat the near head should stand at for the feel,
    /// the alternatives it may take, and whether the feel wants the heads
    /// on the grid (lock) or off it (flip).
    wants: &'static [f64],
    feel: &'static str,
    /// The grid on top: the heads' pulse as a multiple of the felt beat.
    /// Dubstep's 140 over its 70, house's straight eighths, footwork's
    /// triplets under the kick, jungle's sixteenths.
    grid: f64,
}

const GENRES: [Genre; 7] = [
    Genre {
        name: "hiphop",
        counted: (86.0, 96.0),
        felt: (86.0, 96.0),
        wants: &[0.5, 0.25],
        feel: "lock",
        grid: 2.0,
    },
    Genre {
        name: "house",
        counted: (120.0, 128.0),
        felt: (120.0, 128.0),
        wants: &[0.5],
        feel: "lock",
        grid: 2.0,
    },
    Genre {
        name: "garage",
        counted: (130.0, 136.0),
        felt: (130.0, 136.0),
        wants: &[0.5, 2.0 / 3.0],
        feel: "flip",
        grid: 2.0,
    },
    Genre {
        name: "dubstep",
        counted: (138.0, 142.0),
        felt: (69.0, 71.0),
        wants: &[2.0 / 3.0, 4.0 / 5.0],
        feel: "flip",
        grid: 2.0,
    },
    Genre {
        name: "dub",
        counted: (70.0, 80.0),
        felt: (70.0, 80.0),
        wants: &[0.5],
        feel: "lock",
        grid: 2.0,
    },
    Genre {
        name: "footwork",
        counted: (158.0, 162.0),
        felt: (79.0, 81.0),
        wants: &[2.0 / 3.0],
        feel: "flip",
        grid: 3.0,
    },
    Genre {
        name: "jungle",
        counted: (165.0, 175.0),
        felt: (82.5, 87.5),
        wants: &[0.25],
        feel: "lock",
        grid: 4.0,
    },
];

/// The record never goes below its cut speed — slowed, a record sounds
/// like a slowed record, and no genre is worth that — and it goes up only
/// a little: this much above the cut, at most. The genre's feel is not
/// reached by dragging the tempo into a zone; it is made by the geometry,
/// the heads a rung back adding the grid over the beat the record has,
/// which holds its shape at any speed. The tempo zones are a preference
/// the speed leans toward inside this window, no more.
pub const REACH_UP_LIMIT: f64 = 0.08;

/// The tempo octaves a landing may be read in: half-time, straight, and
/// double-time. A tune at 80 is a 160 and a 40 at once, and which of them
/// the room names is the difference between a sensible move and a fader
/// pinned at its bottom stop.
const OCTAVES: [f64; 3] = [0.5, 1.0, 2.0];

/// A number for a chip, to nine places: `0.8 - 0.8` off a rung times a
/// beat count is `1e-16`, and a score of one must read as one after it
/// has crossed a JSON boundary and back.
fn tidy(value: f64) -> f64 {
    if value.is_finite() {
        (value * 1e9).round() / 1e9
    } else {
        value
    }
}

/// How near a landing sits to a zone: one inside it, falling away outside
/// on a log scale, to nothing an octave away. The zone is a preference:
/// a record that cannot be brought into it without slowing down is still
/// given the genre's grid by the heads, and the chip says how far off the
/// zone it stands.
fn zone_closeness(value: f64, (low, high): (f64, f64)) -> f64 {
    if !value.is_finite() || value <= 0.0 {
        return 0.0;
    }
    let outside = if value < low {
        (low / value).ln()
    } else if value > high {
        (value / high).ln()
    } else {
        0.0
    };
    (1.0 - outside / (2.0_f64).ln()).clamp(0.0, 1.0)
}

/// Where each genre is from here.
///
/// Every way of landing it is tried — the tune's beat into the counted
/// zone and into the felt zone, each read half-time, straight and
/// double-time — the RPM each would need is held to the window the record
/// may move in (the cut speed up to `REACH_UP_LIMIT` above it, never
/// below, inside the fader), and the one that lands in a zone for the
/// least pitch is taken; failing a zone, the nearest. The heads then make
/// the genre's grid over the beat the record has at that speed.
///
/// The rung is the one whose near head stands nearest the feel's fraction
/// of a beat *and* fits this tune: `rung_fits` measured off the record's
/// own envelope decides between rungs the arithmetic likes equally. Pass
/// an empty slice before the record has been sensed and the chip falls
/// back to arithmetic alone.
pub fn reach(
    bpm: f64,
    cut_rpm: f64,
    fader_min_rpm: f64,
    fader_max_rpm: f64,
    rung_fits: &[RungFit],
) -> Vec<Reach> {
    let beats = beats_per_turn(bpm, cut_rpm);
    if beats <= 0.0 {
        return Vec::new();
    }
    let (fader_min, fader_max) = (
        fader_min_rpm.min(fader_max_rpm),
        fader_max_rpm.max(fader_min_rpm),
    );
    // Never below the cut; a little above it; inside the fader.
    let floor = cut_rpm.clamp(fader_min, fader_max);
    let ceiling = (cut_rpm * (1.0 + REACH_UP_LIMIT)).clamp(floor, fader_max);
    GENRES
        .iter()
        .map(|genre| {
            // The rung first: the feel's fraction of a beat, weighted by
            // what the tune actually does on each rung.
            let measured = measured_fits(rung_fits, genre.feel);
            let (rung, fit) = RUNGS
                .iter()
                .enumerate()
                .map(|(index, &rung)| {
                    let head = rung * beats;
                    let wanted = genre
                        .wants
                        .iter()
                        .map(|&want| (1.0 - (head - want).abs() / want).clamp(0.0, 1.0))
                        .fold(0.0, f64::max);
                    (rung, wanted * measured[index])
                })
                .fold((RUNGS[0], -1.0), |best, candidate| {
                    if candidate.1 > best.1 {
                        candidate
                    } else {
                        best
                    }
                });

            // Then the landing: every zone in every octave, the cheapest
            // move that reaches one.
            let mut best: Option<(f64, f64, f64, &'static str, f64)> = None; // rpm, octave, closeness, zone, cents
            for (name, zone) in [("counted", genre.counted), ("felt", genre.felt)] {
                let centre = (zone.0 * zone.1).sqrt();
                for octave in OCTAVES {
                    let rpm = (cut_rpm * centre / (octave * bpm)).clamp(floor, ceiling);
                    let lands = bpm * rpm / cut_rpm;
                    let closeness = zone_closeness(lands * octave, zone);
                    let cents = (1200.0 * (rpm / cut_rpm).log2()).abs();
                    let better = match best {
                        None => true,
                        // Inside a zone beats near it; inside, the smallest
                        // move wins; outside, the nearest landing does.
                        Some((_, _, top, _, top_cents)) => {
                            if (closeness >= 1.0) != (top >= 1.0) {
                                closeness >= 1.0
                            } else if closeness >= 1.0 {
                                cents < top_cents
                            } else {
                                closeness > top
                            }
                        }
                    };
                    if better {
                        best = Some((rpm, octave, closeness, name, cents));
                    }
                }
            }
            let (rpm, octave, closeness, zone, _) =
                best.unwrap_or((cut_rpm, 1.0, 0.0, "counted", 0.0));
            let lands = bpm * rpm / cut_rpm;
            // The felt beat: the landing read in its octave, and under the
            // genre's count when it was landed in the counted zone — a 140
            // is felt at 70 in dubstep, at 140 in house.
            let count = genre.counted.0 / genre.felt.0;
            let felt_octave = if zone == "counted" {
                octave / count
            } else {
                octave
            };
            let felt = lands * felt_octave;
            // The grid on top: `grid × felt`, which is `heads_multiple`
            // pulses for every beat the record plays. One means the record's
            // own beat is the grid and the heads have nothing to add for it.
            // More means the heads make it, at a rung that is the record's
            // own, independent of the RPM: where they can stand there it is
            // the reach's rung and the pulse they add is the grid exactly;
            // where they cannot, the feel's fixed rung stands in and the chip
            // says so with half its score.
            let heads_multiple = genre.grid * felt_octave;
            let grid_from_heads = heads_multiple > 1.0 + 1e-9;
            let grid_rung = if grid_from_heads {
                cut_rpm / (heads_multiple * bpm)
            } else {
                rung
            };
            let grid_reachable = !grid_from_heads
                || (RUNG_MINIMUM - 1e-9..=RUNG_MAXIMUM + 1e-9).contains(&grid_rung);
            // A grid rung is on no fixed rung, so its measured standing is
            // read between the two ladder rungs it lies between.
            let (rung, fit) = if grid_from_heads && grid_reachable {
                (grid_rung, measured_between(&measured, grid_rung))
            } else {
                (rung, fit)
            };
            Reach {
                genre: genre.name.to_owned(),
                rpm: tidy(rpm),
                rung: tidy(rung),
                lands_bpm: tidy(lands),
                felt_bpm: tidy(felt),
                counted_bpm: tidy(felt * count),
                octave,
                zone: zone.to_owned(),
                adds_bpm: tidy(rpm / rung),
                sub_cents: tidy(1200.0 * (rpm / cut_rpm).log2()),
                score: tidy(closeness * fit * if grid_reachable { 1.0 } else { 0.5 }),
                feel: genre.feel.to_owned(),
                grid_multiple: genre.grid,
                grid_from_heads,
                grid_rung: tidy(grid_rung),
                grid_pulse_bpm: tidy(genre.grid * felt),
                grid_reachable,
            }
        })
        .collect()
}

/// Each rung's measured standing on this tune for a feel, scaled against
/// the best rung so the weight is free of the quantity's own units: the
/// rung the record likes most reads one, a rung it does nothing on reads a
/// half. Unmeasured — no envelope yet — every rung reads one and the
/// arithmetic decides alone.
fn measured_fits(rung_fits: &[RungFit], feel: &str) -> [f64; RUNGS.len()] {
    let mut weights = [1.0; RUNGS.len()];
    if rung_fits.is_empty() {
        return weights;
    }
    let value = |fit: &RungFit| if feel == "flip" { fit.flip } else { fit.lock };
    let peak = rung_fits.iter().map(value).fold(0.0_f64, f64::max);
    if !(peak > 0.0) {
        return weights;
    }
    for (index, rung) in RUNGS.iter().enumerate() {
        let found = rung_fits.iter().find(|fit| (fit.rung - rung).abs() < 1e-9);
        weights[index] = 0.5 + 0.5 * found.map_or(0.0, |fit| (value(fit) / peak).clamp(0.0, 1.0));
    }
    weights
}

/// A continuous rung's measured standing: linear between the two ladder
/// rungs it lies between, the ends held flat. `measured_fits` is per ladder
/// rung; the record's own rung (`cut_rpm ÷ (k × BPM₀)`) is between them.
fn measured_between(measured: &[f64; RUNGS.len()], rung: f64) -> f64 {
    if !rung.is_finite() || rung <= RUNGS[0] {
        return measured[0];
    }
    for index in 1..RUNGS.len() {
        let (low, high) = (RUNGS[index - 1], RUNGS[index]);
        if rung <= high {
            let along = (rung - low) / (high - low);
            return measured[index - 1] + (measured[index] - measured[index - 1]) * along;
        }
    }
    measured[RUNGS.len() - 1]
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
    /// The source frame of any one beat. With it, a ring that starts on a
    /// beat outranks one of equal fit that starts between beats, so the
    /// loop point of the pad lands on the pulse.
    #[serde(default)]
    pub beat_phase_frames: Option<f64>,
}

/// A ring reads as found at and above this three-step fit.
pub const FOUND_THRESHOLD: f64 = 0.5;

/// Two ring starts closer than this fraction of a turn are the same ring.
///
/// A ring start is not an exact number anywhere it matters. The side is
/// swept a thirty-second of a turn at a time, so the ring a thirty-second
/// along is the same music heard a hair early; and the engine answers a
/// lock with the frame it actually landed on, not the frame it was asked
/// for. Compared exactly, the room offered a ring it had just laid as a
/// new one and the bar filled with the same ring twice.
pub const RING_IDENTITY_TURNS: f64 = 1.0 / 32.0;

/// Whether two ring starts name the same ring.
pub fn same_ring(left: u64, right: u64, frames_per_turn: f64) -> bool {
    let tolerance = if frames_per_turn.is_finite() && frames_per_turn > 0.0 {
        (frames_per_turn * RING_IDENTITY_TURNS).max(1.0)
    } else {
        1.0
    };
    (left as f64 - right as f64).abs() <= tolerance
}

/// A ring within this much of a turn of another is the same turn of the
/// record at another phase — the same music — and a bar does not want it
/// twice. `same_ring` (a thirty-second) is identity; this is sameness for
/// a proposal, which is a wider question.
pub const SAME_TURN_TURNS: f64 = 0.5;

fn same_turn(left: u64, right: u64, frames_per_turn: f64) -> bool {
    (left as f64 - right as f64).abs() <= frames_per_turn * SAME_TURN_TURNS
}

/// The next platter step, from the side's ring scores: within sixteen
/// turns of the needle, a drop (dense) on odd steps and a skank (sparse)
/// on even ones where one is found, else the best fit of any kind. A turn
/// already in the bar — any ring within half a turn of a laid one — is
/// passed over while anything unused clears `FOUND_THRESHOLD`, and the
/// turn just taken is never offered back unless nothing else clears it at
/// all.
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
    let candidates: Vec<&RingScore> = if near.is_empty() {
        side.iter().collect()
    } else {
        near
    };
    let mut densities: Vec<f64> = candidates.iter().map(|ring| ring.onset_density).collect();
    densities.sort_by(|left, right| left.partial_cmp(right).unwrap_or(std::cmp::Ordering::Equal));
    let median = densities[densities.len() / 2];
    let want_drop = steps_so_far.len() % 2 == 0;
    let turn = context.frames_per_turn;
    let kind_of = |ring: &RingScore| {
        if ring.onset_density >= median {
            "drop"
        } else {
            "skank"
        }
    };
    // A stable seam remains the main criterion. Genre biases the remaining
    // choice towards space, regular pulse, or broken transient detail.
    let density_max = densities.last().copied().unwrap_or(1.0).max(1e-9);
    let musical_fit = |ring: &RingScore| {
        let density = (ring.onset_density / density_max).clamp(0.0, 1.0);
        let character = match target.genre.as_str() {
            "hiphop" => ring.lock * 0.55 + (1.0 - (density - 0.45).abs()) * 0.45,
            "house" => ring.lock * 0.65 + (1.0 - (density - 0.55).abs()) * 0.35,
            "garage" => ring.flip * 0.5 + (1.0 - (density - 0.55).abs()) * 0.5,
            "dub" => (1.0 - density) * 0.7 + ring.lock * 0.3,
            "dubstep" => ring.flip * 0.55 + (1.0 - (density - 0.4).abs()) * 0.45,
            "jungle" => density * 0.6 + ring.flip * 0.4,
            "footwork" => ring.flip * 0.6 + density * 0.4,
            _ => ring.three_step,
        };
        let on_beat = context
            .beat_phase_frames
            .filter(|phase| phase.is_finite() && context.frames_per_beat > 1.0)
            .map_or(0.0, |phase| {
                let beats = (ring.start_frame as f64 - phase) / context.frames_per_beat;
                1.0 - 2.0 * (beats - beats.round()).abs()
            });
        ring.three_step * 0.8 + character * 0.2 + on_beat * 0.12
    };
    let by_fit =
        |left: &&RingScore, right: &&RingScore| musical_fit(left).total_cmp(&musical_fit(right));
    let unused = |ring: &&RingScore| {
        !steps_so_far
            .iter()
            .any(|step| same_turn(ring.start_frame, step.start_frame, turn))
    };
    let not_last = |ring: &&RingScore| {
        steps_so_far
            .last()
            .is_none_or(|step| !same_turn(ring.start_frame, step.start_frame, turn))
    };
    // The wanted kind among rings the bar has not used, where one clears
    // the found threshold; then the best unused fit; then the best fit that
    // is at least not the ring just taken; and only if nothing at all
    // clears the threshold may the ring just taken come round again.
    let wanted = candidates
        .iter()
        .copied()
        .filter(unused)
        .filter(|ring| (kind_of(ring) == "drop") == want_drop && ring.three_step >= FOUND_THRESHOLD)
        .max_by(by_fit);
    let fallback = || {
        candidates
            .iter()
            .copied()
            .filter(unused)
            .max_by(by_fit)
            // A kit of sixteen needs sixteen different turns; when the rings
            // near the needle are spent, take the best unused one anywhere on
            // the side before the ring just taken is allowed round again.
            .or_else(|| side.iter().filter(unused).max_by(by_fit))
            .or_else(|| candidates.iter().copied().filter(not_last).max_by(by_fit))
    };
    // Low-confidence scans still need different source regions. Replacing
    // an unused fallback with the absolute maximum repeats that same ring.
    let chosen = wanted
        .or_else(fallback)
        .or_else(|| candidates.iter().copied().max_by(by_fit))?;
    let beat_in_bar = if context.frames_per_beat > 0.0 {
        ((chosen.start_frame as f64 / context.frames_per_beat).rem_euclid(4.0)).floor() as u32 + 1
    } else {
        1
    };
    Some(StepProposal {
        start_frame: chosen.start_frame,
        rung: target.rung,
        rpm: target.rpm,
        reason: format!(
            "{} on {}, fit {:.2}",
            kind_of(chosen),
            beat_in_bar,
            chosen.three_step
        ),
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
    /// WOBBLE: an LFO on the step's RPM, as a fraction of it and a rate in
    /// hertz. A moving RPM Dopplers the heads against the dry read — the
    /// wobble a vinyl sub gets — and the compile writes it out as `pitch`
    /// events, so the live bar and the render hear the same one.
    #[serde(default)]
    pub wobble_depth: f64,
    #[serde(default)]
    pub wobble_hz: f64,
    /// The ring shifted off the seam, in turns, within `SWING_TURNS`: the
    /// late snare a straight grid cannot play.
    #[serde(default)]
    pub swing: f64,
    /// Whether the heads stand behind the needle for this step.
    ///
    /// The rung is the step's whatever the answer, so turning the heads off
    /// and on again does not lose it — but a bar laid with THREE NEEDLES off
    /// must replay with them off. The room used to compile the scene on
    /// regardless, so a take sounded like a room nobody had been sitting in.
    #[serde(default = "yes")]
    pub needles: bool,
    /// How many of this step's turns the motor is given to reach its RPM.
    ///
    /// Zero is a cut — the speed changes on the seam, which is what the
    /// replay and the offline render do with a lone `pitch` event. Above
    /// zero the compile writes the glide out as a ramp of `pitch` events
    /// across those turns, so the tear a real motor makes is in the log
    /// and both paths hear the same one. It is never hidden: a bar that
    /// glides says so, step by step.
    #[serde(default)]
    pub glide: u32,
}

/// A bed: a ring the room plays as a voice under the platter, and the
/// offline render mixes in as a log of its own laid at `at_frame`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Bed {
    pub ring_start_frame: u64,
    pub rung: f64,
    pub rpm: f64,
    /// The bed's own loop length, in turns: a 2.4-beat ring held for three
    /// turns is a different voice from the same ring held for one.
    pub turns: u32,
    /// Whether the heads stand behind the needle for this voice.
    pub needles: bool,
    /// Where in the bar the bed starts, in output frames.
    pub at_frame: u64,
    /// How long the bed runs before the bar ends, in output frames: what a
    /// mix has to fill by looping the bed's own length.
    pub frames: u64,
    /// The gain the bed is laid at, so a stack of voices under the platter
    /// cannot sum past the platter's own level.
    pub gain: f64,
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
        .min_by(|left, right| {
            (left.1 - rung)
                .abs()
                .partial_cmp(&(right.1 - rung).abs())
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .map_or(4, |(index, _)| index)
}

/// The SPREAD amount that lands exactly on a rung: the engine steps the
/// ladder as `ceil(amount × 6)`, so each rung's centre is `(i + ½) / 6`.
///
/// The inverse of the engine's spacing curve, worked here against `RUNGS`
/// rather than called out to. This used to call the engine's own
/// `three_needle_amount`, which compiled for exactly one of the two builds:
/// the engine keeps the ladder private, so the copy that call reached was
/// this crate's own `vinyl_vfx`, and that module is only compiled when the
/// engine is *not* linked. The browser built; the phone did not. `RUNGS` is
/// written out above for this reason and pinned to the engine's ladder by a
/// test, so working the curve here costs nothing and cannot go one-sided.
pub fn rung_amount(rung: f64) -> f64 {
    let rung = if rung.is_finite() { rung } else { RUNGS[4] };
    if rung <= RUNGS[0] {
        return rung_anchor(0);
    }
    for index in 1..RUNGS.len() {
        let (low, high) = (RUNGS[index - 1], RUNGS[index]);
        if rung <= high {
            let along = (rung - low) / (high - low);
            return rung_anchor(index - 1) + (rung_anchor(index) - rung_anchor(index - 1)) * along;
        }
    }
    rung_anchor(RUNGS.len() - 1)
}

/// A rung's own amount: the centre of the step the engine's
/// `ceil(amount × 6)` lands it in.
fn rung_anchor(index: usize) -> f64 {
    (index as f64 + 0.5) / RUNGS.len() as f64
}

/// The spread's reach: the heads can stand anywhere between the first rung
/// and the last, and the far head at twice the near one never lands a
/// whole revolution back.
pub const RUNG_MINIMUM: f64 = 1.0 / 16.0;
pub const RUNG_MAXIMUM: f64 = 3.0 / 8.0;

/// A rung that is this record's own: the near head a whole number of beats
/// back, so the pulse the heads add is exactly `k` times the beat at any
/// RPM. `cut_rpm ÷ (k × BPM₀)` — 0.267 for the double on an 84 BPM
/// pressing, on no fixed rung, which is why the ladder is continuous.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MatchRung {
    pub multiple: f64,
    pub rung: f64,
    /// The pulse the heads add at the cut speed: `k × BPM₀`.
    pub adds_bpm: f64,
    pub reachable: bool,
}

pub fn match_rungs(bpm: f64, cut_rpm: f64) -> Vec<MatchRung> {
    if !(bpm > 0.0) || !(cut_rpm > 0.0) {
        return Vec::new();
    }
    [2.0, 3.0, 4.0]
        .iter()
        .map(|&multiple| {
            let rung = cut_rpm / (multiple * bpm);
            MatchRung {
                multiple,
                rung: tidy(rung),
                adds_bpm: tidy(multiple * bpm),
                reachable: (RUNG_MINIMUM - 1e-9..=RUNG_MAXIMUM + 1e-9).contains(&rung),
            }
        })
        .collect()
}

fn yes() -> bool {
    true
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
        enabled: None,
        pressure: None,
        contact_count: None,
        pointer_kind: None,
        radius: None,
        field: None,
        scene: None,
    }
}

/// The seconds a platter takes over `turns` turns while its motor glides
/// from `from_rpm` to `to_rpm` across the first `glide_turns` of them.
///
/// Speed linear in turns — `rpm(θ) = r₀ + (r₁ − r₀)·θ/g` — integrates in
/// closed form, because `dt = 60·dθ/rpm(θ)`:
///
/// `t(θ) = 60·g/(r₁ − r₀) · ln(rpm(θ)/r₀)`, and `60·θ/r₀` when the speed
/// does not change. Turns after the glide run at `r₁`. This is the whole
/// reason a step's length is not `turns × 60/rpm`: at the new speed for
/// the whole step, every seam after an RPM change lands early.
pub fn step_seconds(from_rpm: f64, to_rpm: f64, glide_turns: f64, turns: f64) -> f64 {
    let (from_rpm, to_rpm) = (from_rpm.max(1e-6), to_rpm.max(1e-6));
    let turns = turns.max(0.0);
    let glide = glide_turns.max(0.0).min(turns);
    let ramp = if glide <= 0.0 {
        0.0
    } else {
        let span = to_rpm - from_rpm;
        if span.abs() < 1e-9 {
            glide * 60.0 / from_rpm
        } else {
            let at = from_rpm + span * glide / glide_turns.max(glide);
            60.0 * glide_turns.max(glide) / span * (at / from_rpm).ln()
        }
    };
    ramp + (turns - glide) * 60.0 / to_rpm
}

/// How often the glide's ramp is written down: eight `pitch` events a
/// turn, enough for the ear to hear one speed become another rather than
/// one speed replace another, and few enough that a sixteen-turn glide is
/// still a short log.
const GLIDE_EVENTS_PER_TURN: f64 = 8.0;
const GLIDE_EVENTS_MAXIMUM: usize = 128;
/// A wobble is written at this many `pitch` events a second, and no more
/// than this many per step.
pub const WOBBLE_EVENTS_PER_SECOND: f64 = 48.0;
const WOBBLE_EVENTS_MAXIMUM: usize = 512;
pub const WOBBLE_DEPTH_MAXIMUM: f64 = 0.12;
pub const WOBBLE_HZ_MAXIMUM: f64 = 8.0;

/// The RPM a wobbling step is at `seconds` into itself: its own RPM, plus
/// the sine. The same line the live bar drives the platter along.
pub fn wobble_rpm(rpm: f64, depth: f64, hz: f64, seconds: f64) -> f64 {
    let depth = if depth.is_finite() {
        depth.clamp(0.0, WOBBLE_DEPTH_MAXIMUM)
    } else {
        0.0
    };
    let hz = if hz.is_finite() {
        hz.clamp(0.0, WOBBLE_HZ_MAXIMUM)
    } else {
        0.0
    };
    rpm * (1.0 + depth * (2.0 * std::f64::consts::PI * hz * seconds).sin())
}

/// The bar as a take: the platter steps become a schema-5 performance
/// with no gestures — a `locked-groove` at each turn boundary, a `pitch`
/// where the RPM changes (a ramp of them where the step glides), a
/// `vinyl-vfx` where the rung does — and the bed steps come back beside
/// it, each with where it starts, how long it runs and the gain it is laid
/// at, for the room to play as voices and the offline mix to lay under.
pub fn steps_to_performance(
    steps: &[Step],
    world: ScratchPerformanceWorld,
    sample_rate: f64,
    native_rpm: f64,
    id: &str,
    name: &str,
) -> StepsPerformance {
    steps_to_performance_rated(steps, world, sample_rate, sample_rate, native_rpm, id, name)
}

/// The same, with the two rates apart: `sample_rate` is the output's — the
/// clock the log's frames and the bar's seams are counted in, the deck's
/// context — and `source_sample_rate` the record's, which ring starts and
/// the swing are measured in. A 44.1 kHz pressing on a 48 kHz deck has
/// both, and a log that counted its seams in the record's rate replayed
/// eight per cent out against its own render.
pub fn steps_to_performance_rated(
    steps: &[Step],
    world: ScratchPerformanceWorld,
    sample_rate: f64,
    source_sample_rate: f64,
    native_rpm: f64,
    id: &str,
    name: &str,
) -> StepsPerformance {
    let native_rpm = if native_rpm.is_finite() && native_rpm > 0.0 {
        native_rpm
    } else {
        45.0
    };
    let sample_rate = if sample_rate.is_finite() && sample_rate > 0.0 {
        sample_rate
    } else {
        48_000.0
    };
    let source_sample_rate = if source_sample_rate.is_finite() && source_sample_rate > 0.0 {
        source_sample_rate
    } else {
        sample_rate
    };
    let platter: Vec<&Step> = steps
        .iter()
        .filter(|step| step.kind == StepKind::Platter)
        .collect();
    let first = platter.first().copied();
    let mut events = Vec::new();
    // Beds are laid out after the platter, because a bed's length is
    // whatever is left of the bar and the bar's length is not known until
    // the last platter step has been timed.
    let mut pending_beds: Vec<(Bed, f64)> = Vec::new();
    let mut offset = 0.0_f64;
    let mut last_rpm: Option<f64> = None;
    let mut last_scene: Option<(u32, i64)> = None;
    let mut bed_cursor = 0.0_f64;
    for step in steps {
        if step.kind == StepKind::Bed {
            pending_beds.push((
                Bed {
                    ring_start_frame: step.ring_start_frame,
                    rung: step.rung,
                    rpm: if step.rpm.is_finite() && step.rpm > 0.0 {
                        step.rpm
                    } else {
                        native_rpm
                    },
                    turns: step.turns.max(1),
                    needles: step.needles,
                    at_frame: bed_cursor.round() as u64,
                    frames: 0,
                    gain: 1.0,
                },
                bed_cursor,
            ));
            continue;
        }
        let rpm = if step.rpm.is_finite() && step.rpm > 0.0 {
            step.rpm
        } else {
            native_rpm
        };
        let turns = f64::from(step.turns.max(1));
        let from_rpm = last_rpm.unwrap_or(rpm);
        // A glide only means anything when there is a speed to leave.
        let glide = if (from_rpm - rpm).abs() > 1e-9 {
            f64::from(step.glide).min(turns)
        } else {
            0.0
        };
        let at = offset.round() as i64;
        let mut lock = event(ScratchPerformanceEventType::LockedGroove, at);
        lock.active = Some(true);
        // Swing moves where the ring is *read from*, not when the step
        // starts: the seam stays on the grid and the music inside it
        // arrives late.
        let source_turn = source_sample_rate * 60.0 / native_rpm;
        let swung = step.swing.clamp(-SWING_TURNS, SWING_TURNS) * source_turn;
        lock.position_frames = Some((step.ring_start_frame as f64 + swung).max(0.0));
        events.push(lock);
        if last_rpm.is_none_or(|previous| (previous - rpm).abs() > 1e-9) {
            if glide > 0.0 {
                // The ramp, written down: the speed at each waypoint and
                // the frame the platter reaches it, both from the same
                // integral the step's own length comes from.
                let count = ((glide * GLIDE_EVENTS_PER_TURN).ceil() as usize)
                    .clamp(1, GLIDE_EVENTS_MAXIMUM);
                for waypoint in 1..=count {
                    let reached = glide * waypoint as f64 / count as f64;
                    let mut pitch = event(
                        ScratchPerformanceEventType::Pitch,
                        (offset + step_seconds(from_rpm, rpm, glide, reached) * sample_rate).round()
                            as i64,
                    );
                    pitch.value = Some(from_rpm + (rpm - from_rpm) * reached / glide);
                    events.push(pitch);
                }
            } else {
                let mut pitch = event(ScratchPerformanceEventType::Pitch, at);
                pitch.value = Some(rpm);
                events.push(pitch);
            }
            last_rpm = Some(rpm);
        }
        // THREE NEEDLES is the step's own: scene 2 at the rung's amount
        // when the heads are out, and the engine's off scene when they are
        // not.
        // Keyed on the amount the heads take, not the ladder index: a rung
        // between two fixed rungs is its own place, and two steps a hair
        // apart on the ladder are two scenes.
        let scene = if step.needles {
            (2, (rung_amount(step.rung) * 1e6).round() as i64)
        } else {
            (0, 0)
        };
        if last_scene != Some(scene) {
            let mut vfx = event(ScratchPerformanceEventType::VinylVfx, at);
            vfx.scene = Some(scene.0);
            vfx.value = Some(if step.needles {
                rung_amount(step.rung)
            } else {
                1.0
            });
            events.push(vfx);
            last_scene = Some(scene);
        }
        let step_length = step_seconds(from_rpm, rpm, glide, turns);
        // WOBBLE, written down: the sine sampled along the step and the
        // last waypoint back on the step's own RPM so the next seam is
        // clean. A step that also glides keeps its glide and the wobble
        // rides after it, from the moment the ramp lands on the step's
        // speed, starting at phase zero so the join is seamless.
        if step.wobble_depth > 0.0 && step.wobble_hz > 0.0 {
            let ramp = if glide > 0.0 {
                step_seconds(from_rpm, rpm, glide, glide)
            } else {
                0.0
            };
            let span = step_length - ramp;
            if span > 1.0 / WOBBLE_EVENTS_PER_SECOND {
                let count = ((span * WOBBLE_EVENTS_PER_SECOND).round() as usize)
                    .clamp(2, WOBBLE_EVENTS_MAXIMUM);
                for waypoint in 1..=count {
                    let along = span * waypoint as f64 / count as f64;
                    let mut pitch = event(
                        ScratchPerformanceEventType::Pitch,
                        (offset + (ramp + along) * sample_rate).round() as i64,
                    );
                    pitch.value = Some(if waypoint == count {
                        rpm
                    } else {
                        wobble_rpm(rpm, step.wobble_depth, step.wobble_hz, along)
                    });
                    events.push(pitch);
                }
            }
        }
        offset += step_length * sample_rate;
        bed_cursor = offset;
    }
    // A glide's waypoints are written inside their step, so the vector is
    // not in frame order once one has been laid. The schema wants it in
    // order, and a stable sort keeps a step's lock ahead of the pitch that
    // shares its frame.
    events.sort_by_key(|event| event.frame_offset);
    let duration_frames = offset.round() as i64;
    // Each bed runs from where it was laid to the end of the bar, and the
    // stack is levelled so voices under the platter cannot sum past it: a
    // bed's own render is already at full scale, and four of them summed
    // at unity clip.
    let voices = pending_beds.len().max(1) as f64;
    let gain = 1.0 / voices.sqrt();
    let beds: Vec<Bed> = pending_beds
        .into_iter()
        .map(|(bed, at)| Bed {
            frames: (offset - at).max(0.0).round() as u64,
            gain: tidy(gain),
            ..bed
        })
        .collect();
    let first_rpm = first.map_or(native_rpm, |step| {
        if step.rpm.is_finite() && step.rpm > 0.0 {
            step.rpm
        } else {
            native_rpm
        }
    });
    let first_ring = first.map_or(0.0, |step| step.ring_start_frame as f64);
    let mut world = world;
    world.locked_groove_start = first_ring;
    let heads_out = first.is_none_or(|step| step.needles);
    world.vfx_scene = if heads_out { 2 } else { 0 };
    world.vfx_amount = if heads_out {
        first.map_or(rung_amount(RUNGS[4]), |step| rung_amount(step.rung))
    } else {
        1.0
    };
    let performance = ScratchPerformance {
        id: id.to_owned(),
        schema_version: schema::SCHEMA_VERSION,
        name: name.to_owned(),
        record_hash: String::new(),
        release_id: String::new(),
        created_at: String::new(),
        replay_seed: schema::replay_seed(id),
        source_sample_rate,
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
            surface_gain: None,
            texture_scale: None,
            riaa_speed_tilt: None,
            soft_clip: None,
            riaa_voicing: None,
            vinyl_voicing: None,
            vinyl_voicing_curve: None,
            contact_gain: None,
            dust_gain: None,
            impulse_gain: None,
            wear_gain: None,
            source_texture_gain: None,
            compressor_enabled: None,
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
        clicks_at(bpm, seconds, SR)
    }

    /// The same train at any rate, the click the same length in *seconds*
    /// so the two rates carry the same music and not the same sample count.
    fn clicks_at(bpm: f64, seconds: f64, sample_rate: f64) -> Vec<f32> {
        let mut out = vec![0.0_f32; (seconds * sample_rate) as usize];
        let period = sample_rate * 60.0 / bpm;
        let width = ((64.0 / SR) * sample_rate).round() as usize;
        let mut at = 0.0;
        while (at as usize) + width < out.len() {
            let start = at as usize;
            for (index, sample) in out[start..start + width].iter_mut().enumerate() {
                *sample =
                    (1.0 - index as f32 / width as f32) * if index % 2 == 0 { 0.8 } else { -0.8 };
            }
            at += period;
        }
        out
    }

    #[test]
    fn the_ladder_is_the_engines() {
        assert_eq!(
            RUNGS,
            [
                1.0 / 16.0,
                1.0 / 8.0,
                3.0 / 16.0,
                1.0 / 4.0,
                1.0 / 3.0,
                3.0 / 8.0
            ]
        );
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
        let at_phase = ring_score(
            &envelope,
            fps,
            SR,
            frames_per_turn,
            1.0 / 3.0,
            frames_per_turn as u64,
        );
        // A one-frame hit inside a ±30 ms tooth (five frames each side)
        // reads diluted by the tooth's width, and the tooth at the seam is
        // half off the turn, as the reference's is: 0.94 is a perfect ring.
        assert!(
            at_phase.three_step >= 0.9,
            "fit at the phase {}",
            at_phase.three_step
        );
        let quarter_tooth = (frames_per_turn / 3.0 / 4.0) as u64;
        let off = ring_score(
            &envelope,
            fps,
            SR,
            frames_per_turn,
            1.0 / 3.0,
            frames_per_turn as u64 + quarter_tooth,
        );
        assert!(off.three_step < 0.0, "fit off the phase {}", off.three_step);
        let scan = phase_scan(
            &envelope,
            fps,
            SR,
            frames_per_turn,
            1.0 / 3.0,
            frames_per_turn as u64,
            frames_per_turn as u64,
            (frames_per_turn / 32.0) as u64,
        );
        let best = scan
            .iter()
            .max_by(|a, b| a.three_step.partial_cmp(&b.three_step).unwrap())
            .unwrap();
        // The pattern repeats every third of a turn, so the scan's best is
        // any of those, within the tooth's ±30 ms.
        let third = frames_per_turn / 3.0;
        let off_a_tooth = (best.start_frame as f64 - frames_per_turn).rem_euclid(third);
        let off_a_tooth = off_a_tooth.min(third - off_a_tooth);
        assert!(
            off_a_tooth <= TOOTH_HALF_SECONDS * SR,
            "best at {} is {} frames off a tooth",
            best.start_frame,
            off_a_tooth
        );
        assert!(best.three_step >= 0.9);
    }

    /// The reference's onset envelope of Lori Asha — AFTER DARK, 64–124 s
    /// (`scripts/research/needle-fit-reference.py --dump-envelope`), and the
    /// numbers it read off it in `after-dark.json`: the port is held to
    /// the same tune.
    fn after_dark() -> (Vec<f32>, serde_json::Value) {
        let bytes = include_bytes!("../tests/fixtures/needle-fit/after-dark.f32");
        let envelope: Vec<f32> = bytes
            .chunks_exact(4)
            .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .collect();
        let reference: serde_json::Value =
            serde_json::from_str(include_str!("../tests/fixtures/needle-fit/after-dark.json"))
                .unwrap();
        (envelope, reference)
    }

    #[test]
    fn after_dark_flips_on_the_third_rung_and_the_phase_scan_finds_the_reference_ring() {
        let (envelope, reference) = after_dark();
        let fps = reference["fps"].as_f64().unwrap();
        let bpm = reference["bpm"].as_f64().unwrap();
        let cut_rpm = reference["cutRpm"].as_f64().unwrap();
        assert_eq!(
            envelope.len(),
            reference["frames"].as_u64().unwrap() as usize
        );
        assert!((fps - ENVELOPE_FPS).abs() < 1e-9);

        // The dry tune: a beat at 108, and nothing on the triplet.
        let signal = standardised(&envelope);
        let acf = autocorrelation(&signal, (fps * 3.0) as usize);
        let dry = &reference["rungs"]["dry"];
        for (name, lag) in [
            ("half", 120.0 / bpm),
            ("eighth", 30.0 / bpm),
            ("sixteenth", 15.0 / bpm),
        ] {
            assert!(
                (acf_at(&acf, fps, lag) - dry[name].as_f64().unwrap()).abs() < 0.02,
                "dry {name}"
            );
        }
        assert!((acf_at(&acf, fps, 60.0 / bpm) - dry["beat"].as_f64().unwrap()).abs() < 0.02);
        assert!(
            acf_at(&acf, fps, 60.0 / bpm * 2.0 / 3.0) <= 0.0,
            "the dry tune has no triplet"
        );
        let top = tempo_top(&tempo_profile(&acf, fps), 1);
        assert!(
            (top[0].bpm - 108.0).abs() <= 1.0,
            "the dry tune reads {}",
            top[0].bpm
        );

        // The third rung adds the pulse the reference measured at 131.
        let fits = rung_fits(&envelope, fps, bpm, cut_rpm);
        let third = &fits[4];
        let reference_third = reference["rungs"]["cut_45.0"][4].clone();
        assert!((reference_third["rung"].as_f64().unwrap() - third.rung).abs() < 1e-9);
        let reference_pulse = reference_third["top"][2][0].as_f64().unwrap();
        let pulse = third.emergent_bpm.expect("the third rung adds a pulse");
        assert!(
            (pulse - reference_pulse).abs() <= 3.0,
            "emergent pulse at {pulse}, the reference read {reference_pulse}"
        );
        // The reference read 0.415 for the pulse through its saturating
        // emulation; the port's linear reading of the same heads is lower,
        // and the flip — the pulse less the dry tune there — is what the
        // room shows.
        assert!(
            third.emergent_strength >= 0.2,
            "emergent strength {}",
            third.emergent_strength
        );
        assert!(third.flip >= FLIP_THRESHOLD, "flip {}", third.flip);
        assert!(
            fits.iter().all(|fit| fit.flip <= third.flip),
            "the third rung flips hardest"
        );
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
        let best = scan
            .iter()
            .max_by(|a, b| a.three_step.partial_cmp(&b.three_step).unwrap())
            .unwrap();
        let best_beats = (best.start_frame as f64 - base * sample_rate) / beat_frames;
        let reference_beats = phase["bestStartBeats"].as_f64().unwrap();
        let reference_fit = phase["bestThreeStep"].as_f64().unwrap();
        assert!(
            (best_beats - reference_beats).abs() <= 0.06,
            "best ring at {best_beats} beats, the reference's at {reference_beats}"
        );
        assert!(
            (best.three_step - reference_fit).abs() <= 0.05,
            "best fit {}, the reference's {reference_fit}",
            best.three_step
        );
        assert!(best.three_step >= FOUND_THRESHOLD);
    }

    #[test]
    fn the_wobble_is_doppler() {
        assert!((detune_cents(0.05, 1.0, 0.4444) - 163.0).abs() < 2.0);
        assert!((detune_cents(0.03, 2.0, 0.4444) - 35.0).abs() < 1.5);
        assert_eq!(detune_cents(0.0, 1.0, 0.4444), 0.0);
    }

    #[test]
    fn reach_never_slows_the_record_and_leans_up_a_little() {
        let reaches = reach(108.0, 45.0, 16.0, 90.0, &[]);
        assert_eq!(reaches.len(), 7);
        for entry in &reaches {
            assert!(
                entry.rpm >= 45.0 - 1e-9,
                "{} slowed the record to {}",
                entry.genre,
                entry.rpm
            );
            assert!(
                entry.rpm <= 45.0 * (1.0 + REACH_UP_LIMIT) + 1e-9,
                "{} sped the record to {}",
                entry.genre,
                entry.rpm
            );
            assert!(
                entry.sub_cents >= -1e-9
                    && entry.sub_cents <= 1200.0 * (1.0_f64 + REACH_UP_LIMIT).log2() + 1e-6
            );
        }
        // Dubstep on a 108: up 8 % to 116.6 counted, the nearest the window
        // reaches to 140, felt at 58 under the count — and the grid is the
        // record's own beat, the heads on the feel's rung.
        let dubstep = reaches.iter().find(|r| r.genre == "dubstep").unwrap();
        assert!(
            (dubstep.rpm - 45.0 * 1.08).abs() < 1e-6,
            "dubstep at {}",
            dubstep.rpm
        );
        assert_eq!(dubstep.zone, "counted");
        assert!(
            dubstep.score > 0.5 && dubstep.score < 1.0,
            "dubstep scores {}",
            dubstep.score
        );
        // House on a 108: up to 116.6, inside its zone the straight way.
        let house = reaches.iter().find(|r| r.genre == "house").unwrap();
        assert!(
            (house.lands_bpm - 116.6).abs() < 0.2 && house.score > 0.8,
            "house lands {} scoring {}",
            house.lands_bpm,
            house.score
        );
        assert!(
            house.grid_from_heads && (house.grid_rung - 45.0 / 216.0).abs() < 1e-6,
            "house's grid rung {}",
            house.grid_rung
        );
        // A record just under a zone is nudged into it: 66 BPM is dubstep's
        // 70 felt at +6 %.
        let slow = reach(66.0, 45.0, 16.0, 90.0, &[]);
        let dubstep = slow.iter().find(|r| r.genre == "dubstep").unwrap();
        assert!(
            (dubstep.felt_bpm - 70.0).abs() < 0.5 && dubstep.rpm > 45.0,
            "dubstep at {} felt {}",
            dubstep.rpm,
            dubstep.felt_bpm
        );
        assert!(dubstep.grid_from_heads, "the heads make the 140");
        assert!(
            (dubstep.adds_bpm - 140.0).abs() < 1.0,
            "the heads add {}",
            dubstep.adds_bpm
        );
        assert!(dubstep.score > 0.9);
        // A fader that cannot go up says so in the score.
        let narrow = reach(66.0, 45.0, 44.0, 45.0, &[]);
        let held = narrow.iter().find(|r| r.genre == "dubstep").unwrap();
        assert!((held.rpm - 45.0).abs() < 1e-9 && held.score < dubstep.score);
    }

    /// The fault this table was rewritten for: one felt number an octave
    /// down put the test record's dubstep at 26.3 RPM, and the fader has no
    /// business being pinned near its bottom stop to play a 119.8 record.
    #[test]
    fn no_genre_is_reached_by_falling_an_octave() {
        for &(bpm, cut) in &[
            (119.8, 45.0),
            (108.0, 45.0),
            (128.0, 33.3333),
            (174.0, 45.0),
        ] {
            for entry in reach(bpm, cut, 16.0, 90.0, &[]) {
                assert!(
                    entry.sub_cents.abs() < 800.0,
                    "{} on a {bpm} cut at {cut} costs {} cents at {} RPM",
                    entry.genre,
                    entry.sub_cents,
                    entry.rpm
                );
                assert!(entry.felt_bpm > 0.0);
            }
        }
        // The record the room was driven on: dubstep never below the cut,
        // and counted near 140 at +8 % at most.
        let dubstep = reach(119.8, 45.0, 16.0, 90.0, &[])
            .into_iter()
            .find(|r| r.genre == "dubstep")
            .unwrap();
        assert!(dubstep.rpm >= 45.0, "dubstep at {} RPM", dubstep.rpm);
        assert!(
            (dubstep.lands_bpm * dubstep.octave - 140.0).abs() < 15.0,
            "dubstep counted at {}",
            dubstep.lands_bpm * dubstep.octave
        );
    }

    /// The tune's own rungs decide between rungs the arithmetic likes
    /// equally, which is what "score by the rung's fit" means.
    #[test]
    fn the_tunes_measured_rungs_move_the_chip() {
        let plain = reach(108.0, 45.0, 16.0, 90.0, &[]);
        let mut fits: Vec<RungFit> = RUNGS
            .iter()
            .map(|&rung| RungFit {
                rung,
                near_beats: rung * 2.4,
                far_beats: 2.0 * rung * 2.4,
                lock: 0.0,
                flip: 0.0,
                smear: 1.0,
                emergent_bpm: None,
                emergent_strength: 0.0,
            })
            .collect();
        // A tune that does nothing anywhere scores every chip lower than
        // the arithmetic alone would.
        let dead = reach(108.0, 45.0, 16.0, 90.0, &fits);
        for (before, after) in plain.iter().zip(dead.iter()) {
            assert!(
                after.score <= before.score + 1e-9,
                "{} rose on a dead tune",
                after.genre
            );
        }
        // A tune that flips hard on the 3/8 rung and nowhere else pulls
        // dubstep — a flip genre whose grid is in the record here, so its
        // rung is the feel's — off the rung the arithmetic prefers by a
        // hair and onto the one the record actually plays.
        fits[5].flip = 0.9;
        let lively = reach(108.0, 45.0, 16.0, 90.0, &fits);
        let dubstep = lively.iter().find(|r| r.genre == "dubstep").unwrap();
        assert!(
            (dubstep.rung - 3.0 / 8.0).abs() < 1e-9,
            "dubstep's rung {}",
            dubstep.rung
        );
        // A lock genre is not moved by a flip, and a grid the heads make
        // stays on the record's own rung whatever the tune does: what the
        // tune moves is the chip, read between the ladder rungs the grid
        // rung lies between.
        let house = lively.iter().find(|r| r.genre == "house").unwrap();
        assert!(
            (house.rung - house.grid_rung).abs() < 1e-9,
            "house's rung {}",
            house.rung
        );
        let mut locks = fits.clone();
        for fit in locks.iter_mut() {
            fit.flip = 0.0;
        }
        locks[5].lock = 0.9;
        let elsewhere = reach(108.0, 45.0, 16.0, 90.0, &locks);
        let far = elsewhere.iter().find(|r| r.genre == "house").unwrap();
        assert!(
            (far.rung - house.rung).abs() < 1e-9,
            "a lock elsewhere moved the grid rung to {}",
            far.rung
        );
        assert!(
            far.score < house.score - 0.2,
            "house {} against {} on a tune that locks elsewhere",
            far.score,
            house.score
        );
        locks[2].lock = 0.9;
        locks[3].lock = 0.9;
        let near = reach(108.0, 45.0, 16.0, 90.0, &locks)
            .into_iter()
            .find(|r| r.genre == "house")
            .unwrap();
        assert!(
            near.score > far.score + 0.2,
            "house {} against {} on a tune that locks either side of its rung",
            near.score,
            far.score
        );
    }

    /// The Candy pressing, the record TRANSCENDENCE was named on: 84.2 BPM
    /// on a 45. Dubstep's grid is ×2 and its rung is the record's own,
    /// 45/(2 × 84.2) = 0.267 — on no fixed rung — and the heads there add
    /// 140 over the 70 the body feels, at whatever RPM the chip lands.
    #[test]
    fn the_grid_rung_is_the_records_own_and_the_heads_add_the_grid_exactly() {
        // Slowed to 70 it would be dubstep's tempo and a slowed record;
        // the room does not do that. The record stays at its cut, felt at
        // its own 84, and the heads make the 168 over it — the half-time
        // feel from the geometry, at the record's own speed.
        let reaches = reach(84.2, 45.0, 16.0, 90.0, &[]);
        let dubstep = reaches.iter().find(|r| r.genre == "dubstep").unwrap();
        assert!(
            dubstep.rpm >= 45.0 && dubstep.rpm <= 45.0 * 1.08 + 1e-9,
            "dubstep at {} RPM",
            dubstep.rpm
        );
        assert!(
            (dubstep.felt_bpm - 84.2 * dubstep.rpm / 45.0).abs() < 1e-6,
            "dubstep felt at {}",
            dubstep.felt_bpm
        );
        assert!(dubstep.sub_cents >= 0.0);
        assert!(dubstep.grid_from_heads, "the heads make the grid");
        assert!(
            (dubstep.grid_rung - 45.0 / (2.0 * 84.2)).abs() < 1e-6,
            "dubstep's grid rung {}",
            dubstep.grid_rung
        );
        assert!(dubstep.grid_reachable);
        assert!((dubstep.rung - dubstep.grid_rung).abs() < 1e-9);
        assert!(
            (dubstep.adds_bpm - 2.0 * dubstep.felt_bpm).abs() < 1e-3,
            "the heads add {} over {}",
            dubstep.adds_bpm,
            dubstep.felt_bpm
        );
        assert!(
            dubstep.score < 1.0 && dubstep.score > 0.4,
            "the chip says the zone is off: {}",
            dubstep.score
        );
        assert!(
            RUNGS.iter().all(|rung| (rung - dubstep.rung).abs() > 1e-3),
            "the grid rung landed on a fixed rung"
        );
        // Jungle wants sixteenths, ×4 the felt beat: 45/(4 × 84.2) = 0.134
        // when read straight, and still on the ladder.
        let jungle = reaches.iter().find(|r| r.genre == "jungle").unwrap();
        assert_eq!(jungle.grid_multiple, 4.0);
        assert!(jungle.grid_from_heads);
        assert!(
            (jungle.grid_rung - 45.0 / (4.0 * 84.2)).abs() < 1e-6,
            "jungle's grid rung {}",
            jungle.grid_rung
        );
        assert!(
            jungle.grid_reachable,
            "jungle's grid rung {} is off the ladder",
            jungle.grid_rung
        );
        assert!((jungle.adds_bpm - 4.0 * jungle.felt_bpm).abs() < 1e-3);
        // A 60 BPM record's dub double, 45/(2 × 60), is the last rung, 3/8,
        // and still reachable.
        let slow = reach(60.0, 45.0, 16.0, 90.0, &[]);
        let dub = slow.iter().find(|r| r.genre == "dub").unwrap();
        assert!(dub.grid_from_heads);
        assert!(
            (dub.grid_rung - 0.375).abs() < 1e-6,
            "dub's grid rung {} on a 60",
            dub.grid_rung
        );
        assert!(dub.grid_reachable);
        // A 55 BPM record's double is 0.41, past the last rung: the chip says
        // so — a fixed rung stands in, the grid is not the pulse, and the
        // score is halved.
        let slower = reach(55.0, 45.0, 16.0, 90.0, &[]);
        let dub = slower.iter().find(|r| r.genre == "dub").unwrap();
        assert!(
            dub.grid_from_heads,
            "dub on a 55 is felt straight, the heads making the double"
        );
        assert!(
            !dub.grid_reachable,
            "dub's grid rung {} on a 55 should be off the ladder",
            dub.grid_rung
        );
        assert!(
            RUNGS.iter().any(|rung| (rung - dub.rung).abs() < 1e-9),
            "an unreachable grid must fall back to a fixed rung"
        );
        assert!(
            dub.score <= 0.5 + 1e-9,
            "an unreachable grid scores {}",
            dub.score
        );
        // The document carries the grid across the boundary in camelCase.
        let json = serde_json::to_string(dubstep).unwrap();
        assert!(
            json.contains("\"gridRung\"")
                && json.contains("\"gridReachable\":true")
                && json.contains("\"gridFromHeads\":true")
        );
    }

    /// WOBBLE is written in `pitch`: a one-turn step at 45 with a 5 % depth
    /// at 1 Hz is a ramp of 48 events a second, inside ±5 % of the RPM, the
    /// last one back on 45 so the next seam is clean, and the take still
    /// normalises with no new event type.
    #[test]
    fn a_wobble_is_a_pitch_ramp_that_ends_on_the_steps_own_rpm() {
        let steps = vec![Step {
            kind: StepKind::Platter,
            ring_start_frame: 64_000,
            rung: 1.0 / 3.0,
            rpm: 45.0,
            turns: 1,
            swing: 0.0,
            needles: true,
            glide: 0,
            wobble_depth: 0.05,
            wobble_hz: 1.0,
        }];
        let out = steps_to_performance(
            &steps,
            ScratchPerformanceWorld::default(),
            48_000.0,
            45.0,
            "w",
            "W",
        );
        let pitches: Vec<f64> = out
            .performance
            .events
            .iter()
            .filter(|event| event.event_type == ScratchPerformanceEventType::Pitch)
            .map(|event| event.value.unwrap())
            .collect();
        // The first is the step's own speed at its seam; the ramp follows.
        assert_eq!(
            pitches.len(),
            1 + 64,
            "{} pitch events for a 1.33 s step at 48 a second",
            pitches.len()
        );
        assert!((pitches[0] - 45.0).abs() < 1e-9);
        assert!(
            pitches
                .iter()
                .all(|rpm| (42.75 - 1e-6..=47.25 + 1e-6).contains(rpm)),
            "a pitch left the wobble's band"
        );
        assert!(
            pitches.iter().any(|rpm| *rpm > 46.0) && pitches.iter().any(|rpm| *rpm < 44.0),
            "the wobble did not move"
        );
        assert!(
            (pitches.last().unwrap() - 45.0).abs() < 1e-9,
            "the last pitch is {}",
            pitches.last().unwrap()
        );
        assert!(out
            .performance
            .events
            .windows(2)
            .all(|pair| pair[0].frame_offset <= pair[1].frame_offset));
        assert_eq!(
            out.performance.duration_frames, 64_000,
            "the wobble's sine is symmetric; the step keeps its length"
        );
        let names: Vec<&str> = out
            .performance
            .events
            .iter()
            .map(|event| event.event_type.name())
            .collect();
        assert!(names.iter().all(|name| schema::EVENT_TYPES.contains(name)));
        schema::normalize_scratch_performance(out.performance, 48_000.0, 48_000.0)
            .expect("a wobbling bar normalises");
        // A glide and a wobble on one step: the glide is kept, and the
        // wobble rides after it — no wobble event lands inside the ramp,
        // the first is at the step's speed, the last too.
        let mut gliding = vec![steps[0].clone(), steps[0].clone()];
        gliding[0].wobble_depth = 0.0;
        gliding[1].rpm = 33.3333;
        gliding[1].glide = 1;
        gliding[1].turns = 3;
        let out = steps_to_performance(
            &gliding,
            ScratchPerformanceWorld::default(),
            48_000.0,
            45.0,
            "g",
            "G",
        );
        let seam = 64_000_i64;
        let ramp_frames = (step_seconds(45.0, 33.3333, 1.0, 1.0) * 48_000.0).round() as i64;
        let after: Vec<&ScratchPerformanceEvent> = out
            .performance
            .events
            .iter()
            .filter(|event| {
                event.event_type == ScratchPerformanceEventType::Pitch
                    && event.frame_offset > seam + ramp_frames
            })
            .collect();
        assert!(
            after.len() > 48,
            "{} pitch events after the glide: the wobble did not ride",
            after.len()
        );
        assert!(
            after
                .iter()
                .all(|event| (30.0..=36.7).contains(&event.value.unwrap())),
            "a wobble pitch left the band around 33.3"
        );
        assert!((after.last().unwrap().value.unwrap() - 33.3333).abs() < 1e-9);
        let inside: Vec<f64> = out
            .performance
            .events
            .iter()
            .filter(|event| {
                event.event_type == ScratchPerformanceEventType::Pitch
                    && event.frame_offset > seam
                    && event.frame_offset <= seam + ramp_frames
            })
            .map(|event| event.value.unwrap())
            .collect();
        assert!(
            inside.windows(2).all(|pair| pair[1] <= pair[0] + 1e-9),
            "the ramp is not monotonic: a wobble event landed inside the glide"
        );
        // Off is off.
        let mut still = steps.clone();
        still[0].wobble_depth = 0.0;
        let out = steps_to_performance(
            &still,
            ScratchPerformanceWorld::default(),
            48_000.0,
            45.0,
            "s",
            "S",
        );
        assert_eq!(
            out.performance
                .events
                .iter()
                .filter(|event| event.event_type == ScratchPerformanceEventType::Pitch)
                .count(),
            1,
            "only the step's own speed"
        );
    }

    /// The envelope is the reference's at any rate the deck runs: scaling
    /// the window up to 48 kHz measured 85 ms where the reference measures
    /// 46, and read a different fit for every ring.
    #[test]
    fn the_envelope_is_the_references_at_the_decks_rate() {
        let reference = onset_envelope(&clicks(120.0, 12.0), REFERENCE_RATE);
        let deck = onset_envelope(&clicks_at(120.0, 12.0, 48_000.0), 48_000.0);
        assert!((reference.1 - ENVELOPE_FPS).abs() < 1e-9);
        assert!(
            (deck.1 - ENVELOPE_FPS).abs() < 1e-9,
            "48 kHz reads {} fps",
            deck.1
        );
        let (left, right) = (&reference.0, &deck.0);
        assert!(
            left.len().abs_diff(right.len()) <= 2,
            "{} frames against {}",
            left.len(),
            right.len()
        );
        // The same clicks in the same frames: the two envelopes correlate
        // where a 4096-point window against a 1024 does not.
        let count = left.len().min(right.len());
        let (a, b) = (standardised(&left[..count]), standardised(&right[..count]));
        let correlation = a.iter().zip(b.iter()).map(|(x, y)| x * y).sum::<f64>() / count as f64;
        assert!(
            correlation > 0.9,
            "the two rates correlate at {correlation}"
        );
        // And the scores they carry agree.
        let at_reference = rung_fits(&reference.0, reference.1, 120.0, 45.0);
        let at_deck = rung_fits(&deck.0, deck.1, 120.0, 45.0);
        for (one, other) in at_reference.iter().zip(at_deck.iter()) {
            assert!(
                (one.lock - other.lock).abs() < 0.06,
                "rung {} locks {} against {}",
                one.rung,
                one.lock,
                other.lock
            );
        }
    }

    #[test]
    fn a_fit_never_reads_past_the_lamp() {
        // A turn whose whole energy sits inside the teeth runs past one
        // before it is bounded; the room draws a lamp that stops at one.
        let fps = ENVELOPE_FPS;
        let frames_per_turn = 44_100.0;
        let length = (frames_per_turn * fps / 44_100.0).round() as usize;
        let mut envelope = vec![0.0_f32; length * 3];
        for tooth in 0..3 {
            let centre = (tooth as f64 * length as f64 / 3.0).round() as usize;
            envelope[centre] = 40.0;
        }
        let score = ring_score(&envelope, fps, 44_100.0, frames_per_turn, 1.0 / 3.0, 0);
        assert!(score.three_step <= 1.0, "fit {}", score.three_step);
        assert!(score.three_step >= -1.0);
    }

    #[test]
    fn a_ring_is_the_same_ring_within_a_thirty_second_of_a_turn() {
        let turn = 64_000.0;
        assert!(same_ring(64_000, 64_000 + (turn / 32.0) as u64, turn));
        assert!(!same_ring(64_000, 64_000 + (turn / 8.0) as u64, turn));
        // The engine answering a lock a frame off is the same ring.
        assert!(same_ring(64_000, 63_999, turn));
    }

    #[test]
    fn the_seam_walk_names_its_turns() {
        assert_eq!(seam(2.4, 16), Some((12, 5)));
        assert_eq!(seam(4.0, 16), Some((4, 1)));
        assert_eq!(seam(3.0 / 2.0, 16), Some((3, 2)));
        // A tempo that closes on nothing inside the bar says so.
        assert_eq!(seam(2.717, 16), None);
    }

    #[test]
    fn a_glide_is_written_down_and_costs_the_step_its_time() {
        // Two turns at 33 after a turn at 45, the second step gliding over
        // one of its turns: the glide takes longer than the same turn at
        // the new speed, and the seam moves with it.
        let cut = vec![
            Step {
                kind: StepKind::Platter,
                ring_start_frame: 0,
                rung: 1.0 / 3.0,
                rpm: 45.0,
                turns: 1,
                swing: 0.0,
                needles: true,
                glide: 0,
                wobble_depth: 0.0,
                wobble_hz: 0.0,
            },
            Step {
                kind: StepKind::Platter,
                ring_start_frame: 64_000,
                rung: 1.0 / 3.0,
                rpm: 33.3333,
                turns: 2,
                swing: 0.0,
                needles: true,
                glide: 0,
                wobble_depth: 0.0,
                wobble_hz: 0.0,
            },
        ];
        let mut glided = cut.clone();
        glided[1].glide = 1;
        let straight = steps_to_performance(
            &cut,
            ScratchPerformanceWorld::default(),
            48_000.0,
            45.0,
            "a",
            "A",
        );
        let sliding = steps_to_performance(
            &glided,
            ScratchPerformanceWorld::default(),
            48_000.0,
            45.0,
            "b",
            "B",
        );
        assert!(
            sliding.performance.duration_frames < straight.performance.duration_frames,
            "a glide from 45 to 33 passes its turn faster than 33 does"
        );
        let cut_pitches = straight
            .performance
            .events
            .iter()
            .filter(|e| e.event_type.name() == "pitch")
            .count();
        let glided_pitches = sliding
            .performance
            .events
            .iter()
            .filter(|e| e.event_type.name() == "pitch")
            .count();
        assert_eq!(cut_pitches, 2, "a cut is one pitch a speed");
        assert!(
            glided_pitches > cut_pitches,
            "a glide is written down, not hidden"
        );
        // The ramp ends on the step's own speed and the log stays in order.
        let last = sliding
            .performance
            .events
            .iter()
            .filter(|e| e.event_type.name() == "pitch")
            .last()
            .unwrap();
        assert!((last.value.unwrap() - 33.3333).abs() < 1e-6);
        assert!(sliding
            .performance
            .events
            .windows(2)
            .all(|pair| pair[0].frame_offset <= pair[1].frame_offset));
        // A step that never changes speed never glides, whatever it says.
        let held = vec![Step {
            kind: StepKind::Platter,
            ring_start_frame: 0,
            rung: 1.0 / 3.0,
            rpm: 45.0,
            turns: 4,
            swing: 0.0,
            needles: true,
            glide: 4,
            wobble_depth: 0.0,
            wobble_hz: 0.0,
        }];
        let out = steps_to_performance(
            &held,
            ScratchPerformanceWorld::default(),
            48_000.0,
            45.0,
            "c",
            "C",
        );
        assert_eq!(
            out.performance.duration_frames,
            (48_000.0_f64 * 60.0 / 45.0 * 4.0).round() as i64
        );
    }

    #[test]
    fn a_bed_carries_where_it_starts_how_long_it_runs_and_its_level() {
        let steps = vec![
            Step {
                kind: StepKind::Platter,
                ring_start_frame: 0,
                rung: 1.0 / 3.0,
                rpm: 45.0,
                turns: 1,
                swing: 0.0,
                needles: true,
                glide: 0,
                wobble_depth: 0.0,
                wobble_hz: 0.0,
            },
            Step {
                kind: StepKind::Bed,
                ring_start_frame: 128_000,
                rung: 1.0 / 3.0,
                rpm: 45.0,
                turns: 3,
                swing: 0.0,
                needles: true,
                glide: 0,
                wobble_depth: 0.0,
                wobble_hz: 0.0,
            },
            Step {
                kind: StepKind::Bed,
                ring_start_frame: 192_000,
                rung: 1.0 / 4.0,
                rpm: 45.0,
                turns: 2,
                swing: 0.0,
                needles: true,
                glide: 0,
                wobble_depth: 0.0,
                wobble_hz: 0.0,
            },
            Step {
                kind: StepKind::Platter,
                ring_start_frame: 64_000,
                rung: 1.0 / 3.0,
                rpm: 45.0,
                turns: 1,
                swing: 0.0,
                needles: true,
                glide: 0,
                wobble_depth: 0.0,
                wobble_hz: 0.0,
            },
        ];
        let out = steps_to_performance(
            &steps,
            ScratchPerformanceWorld::default(),
            48_000.0,
            45.0,
            "bar",
            "BAR",
        );
        let turn = (48_000.0_f64 * 60.0 / 45.0).round() as u64;
        assert_eq!(out.beds.len(), 2);
        // Both beds were laid after the first platter turn, and both run to
        // the end of the bar.
        for bed in &out.beds {
            assert_eq!(bed.at_frame, turn);
            assert_eq!(bed.frames, turn);
        }
        assert_eq!(out.beds[0].turns, 3, "a bed keeps its own loop length");
        assert_eq!(out.beds[1].turns, 2);
        // Two voices under the platter cannot sum past it.
        assert!(
            (out.beds[0].gain - (0.5_f64).sqrt()).abs() < 1e-6,
            "gain {}",
            out.beds[0].gain
        );
    }

    #[test]
    fn swing_moves_the_music_and_not_the_seam() {
        let straight = vec![Step {
            kind: StepKind::Platter,
            ring_start_frame: 96_000,
            rung: 1.0 / 3.0,
            rpm: 45.0,
            turns: 1,
            swing: 0.0,
            needles: true,
            glide: 0,
            wobble_depth: 0.0,
            wobble_hz: 0.0,
        }];
        let mut swung = straight.clone();
        swung[0].swing = 1.0 / 16.0;
        let a = steps_to_performance(
            &straight,
            ScratchPerformanceWorld::default(),
            48_000.0,
            45.0,
            "a",
            "A",
        );
        let b = steps_to_performance(
            &swung,
            ScratchPerformanceWorld::default(),
            48_000.0,
            45.0,
            "b",
            "B",
        );
        assert_eq!(
            a.performance.duration_frames, b.performance.duration_frames,
            "the seam did not move"
        );
        let read = |out: &StepsPerformance| out.performance.events[0].position_frames.unwrap();
        assert!(
            (read(&b) - read(&a) - 48_000.0 * 60.0 / 45.0 / 16.0).abs() < 1.0,
            "the ring moved a sixteenth of a turn"
        );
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
        let target = reach(108.0, 45.0, 16.0, 90.0, &[])
            .into_iter()
            .find(|r| r.genre == "dubstep")
            .unwrap();
        let context = ProposalContext {
            frames_per_turn,
            frames_per_beat: 26_666.0,
            beat_phase_frames: None,
        };
        let first = propose_next_step(&side, &[], &target, 0, context).unwrap();
        assert!(first.reason.starts_with("drop"), "{}", first.reason);
        let second =
            propose_next_step(&side, &[first.clone()], &target, first.start_frame, context)
                .unwrap();
        assert_ne!(second.start_frame, first.start_frame);
        assert!(second.reason.starts_with("skank"), "{}", second.reason);
        assert_eq!(second.rung, target.rung);
        assert_eq!(second.rpm, target.rpm);
        // The same turn a quarter later is the same music, however well it
        // fits: a bar does not want it twice.
        let mut crowded = side.clone();
        let mut twin = side[0].clone();
        twin.start_frame = first.start_frame + (context.frames_per_turn / 4.0) as u64;
        twin.three_step = 0.99;
        crowded.push(twin);
        let third = propose_next_step(
            &crowded,
            &[first.clone()],
            &target,
            first.start_frame,
            context,
        )
        .unwrap();
        assert!(
            !same_turn(
                third.start_frame,
                first.start_frame,
                context.frames_per_turn
            ),
            "the same turn a quarter later was offered back"
        );
        let json = serde_json::to_string(&second).unwrap();
        let back: StepProposal = serde_json::from_str(&json).unwrap();
        assert_eq!(back, second);
    }

    #[test]
    fn low_confidence_proposals_use_fresh_regions_before_repeating() {
        let side: Vec<RingScore> = (0..16)
            .map(|index| RingScore {
                start_frame: index * 64_000,
                three_step: 0.3 - index as f64 * 0.005,
                lock: 0.1,
                flip: 0.1,
                smear: 0.0,
                onset_density: 0.1,
            })
            .collect();
        let target = reach(120.0, 45.0, 16.0, 90.0, &[])
            .into_iter()
            .find(|target| target.genre == "house")
            .unwrap();
        let context = ProposalContext {
            frames_per_turn: 64_000.0,
            frames_per_beat: 24_000.0,
            beat_phase_frames: None,
        };
        let mut taken = Vec::new();
        for _ in 0..16 {
            let next = propose_next_step(&side, &taken, &target, u64::MAX, context).unwrap();
            assert!(taken
                .iter()
                .all(|step: &StepProposal| step.start_frame != next.start_frame));
            taken.push(next);
        }
    }

    #[test]
    fn a_bar_of_steps_is_a_take_that_normalises() {
        let steps = vec![
            Step {
                kind: StepKind::Platter,
                ring_start_frame: 64_000,
                rung: 1.0 / 3.0,
                rpm: 33.3333,
                turns: 1,
                swing: 0.0,
                needles: true,
                glide: 0,
                wobble_depth: 0.0,
                wobble_hz: 0.0,
            },
            Step {
                kind: StepKind::Bed,
                ring_start_frame: 128_000,
                rung: 1.0 / 3.0,
                rpm: 33.3333,
                turns: 4,
                swing: 0.0,
                needles: true,
                glide: 0,
                wobble_depth: 0.0,
                wobble_hz: 0.0,
            },
            Step {
                kind: StepKind::Platter,
                ring_start_frame: 192_000,
                rung: 1.0 / 3.0,
                rpm: 33.3333,
                turns: 1,
                swing: 0.0,
                needles: true,
                glide: 0,
                wobble_depth: 0.0,
                wobble_hz: 0.0,
            },
            Step {
                kind: StepKind::Platter,
                ring_start_frame: 64_000,
                rung: 3.0 / 16.0,
                rpm: 45.0,
                turns: 2,
                swing: 0.0,
                needles: true,
                glide: 0,
                wobble_depth: 0.0,
                wobble_hz: 0.0,
            },
        ];
        let out = steps_to_performance(
            &steps,
            ScratchPerformanceWorld::default(),
            48_000.0,
            45.0,
            "bar-1",
            "BAR 1",
        );
        assert_eq!(out.beds.len(), 1);
        assert_eq!(out.beds[0].at_frame, 86_400);
        let performance = out.performance;
        assert_eq!(
            performance
                .initial_state
                .world
                .as_ref()
                .unwrap()
                .locked_groove_start,
            64_000.0
        );
        let names: Vec<&str> = performance
            .events
            .iter()
            .map(|event| event.event_type.name())
            .collect();
        assert!(names.iter().all(|name| schema::EVENT_TYPES.contains(name)));
        assert_eq!(
            names
                .iter()
                .filter(|name| **name == "locked-groove")
                .count(),
            3
        );
        assert_eq!(
            names.iter().filter(|name| **name == "pitch").count(),
            2,
            "the RPM changed once after the first"
        );
        assert_eq!(names.iter().filter(|name| **name == "vinyl-vfx").count(), 2);
        assert_eq!(performance.duration_frames, 86_400 * 2 + 128_000);
        let normalised = schema::normalize_scratch_performance(performance, 48_000.0, 48_000.0)
            .expect("the bar normalises");
        assert_eq!(normalised.events.len(), 7);
        assert!(normalised
            .events
            .windows(2)
            .all(|pair| pair[0].frame_offset <= pair[1].frame_offset));
    }
}
