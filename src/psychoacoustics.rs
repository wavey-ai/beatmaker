//! Deterministic psychoacoustic analysis and steering for Wavey's MPC.
//!
//! Pure signal processing and auditory perception — zero trained models,
//! zero black-box generation. Every measurement is deterministic across iOS
//! native and browser WASM targets:
//!
//! - Harmonic chroma & Krumhansl-Schmuckler tonal key detection, scale-locked
//!   16-level pitch layouts, and two-record harmonic compatibility.
//! - Perceptual attack center (P-center) estimation so slow-rise chops and
//!   sharp transients feel equally tight on the beat.
//! - ITU-R BS.1770 K-weighted perceptual loudness, four critical-band zones,
//!   and deterministic kit loudness/unmasking balance.
//! - Human groove pocket & swing-ratio measurement from real onset timings.

use serde::{Deserialize, Serialize};
use std::f64::consts::PI;

const NOTE_NAMES: [&str; 12] = [
    "C", "C#", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B",
];
const CAMELOT_MAJOR: [&str; 12] = [
    "8B", "3B", "10B", "5B", "12B", "7B", "2B", "9B", "4B", "11B", "6B", "1B",
];
const CAMELOT_MINOR: [&str; 12] = [
    "5A", "12A", "7A", "2A", "9A", "4A", "11A", "6A", "1A", "8A", "3A", "10A",
];

// Krumhansl-Schmuckler tonal hierarchy profiles.
const PROFILE_MAJOR: [f64; 12] = [
    6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88,
];
const PROFILE_MINOR: [f64; 12] = [
    6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17,
];

const SCALE_MAJOR: [i8; 7] = [0, 2, 4, 5, 7, 9, 11];
const SCALE_MINOR: [i8; 7] = [0, 2, 3, 5, 7, 8, 10];
const PENTATONIC_MAJOR: [i8; 5] = [0, 2, 4, 7, 9];
const PENTATONIC_MINOR: [i8; 5] = [0, 3, 5, 7, 10];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    Major,
    Minor,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PitchLayout {
    /// Diatonic scale degrees of the detected key across 16 pads.
    Scale,
    /// Five-note pentatonic intervals across 16 pads (zero harmonic clash).
    Pentatonic,
    /// Full chromatic semitones (-4..=+11, root anchored on pad 4).
    Chromatic,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PitchPad {
    pub pad: usize,
    pub semitones: i8,
    pub rate: f64,
    pub note: String,
    pub in_scale: bool,
    pub anchor: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HarmonyProfile {
    pub tonic: u8,
    pub mode: Mode,
    pub key: String,
    pub camelot: String,
    pub confidence: f64,
    pub chroma: [f64; 12],
}

impl Default for HarmonyProfile {
    fn default() -> Self {
        Self {
            tonic: 0,
            mode: Mode::Minor,
            key: String::new(),
            camelot: String::new(),
            confidence: 0.0,
            chroma: [0.0; 12],
        }
    }
}

impl HarmonyProfile {
    pub fn detected(&self) -> bool {
        !self.key.is_empty() && self.confidence > 0.0
    }

    /// Generates 16 playable pitch steps steered by this record's detected key.
    ///
    /// Pad 0 starts on the tonic (for scale/pentatonic) or -4 semitones (for
    /// chromatic, keeping original pitch at pad 4). Tonic and fifth degrees
    /// are flagged as `anchor` so pad surfaces can guide the player's hands
    /// without blocking creative tension.
    pub fn pitch_pads(&self, layout: PitchLayout) -> Vec<PitchPad> {
        let tonic = usize::from(self.tonic % 12);
        let diatonic: &[i8] = match self.mode {
            Mode::Major => &SCALE_MAJOR,
            Mode::Minor => &SCALE_MINOR,
        };
        let semitones: [i8; 16] = match layout {
            PitchLayout::Scale => {
                let mut out = [0_i8; 16];
                for (index, slot) in out.iter_mut().enumerate() {
                    let octave = (index / diatonic.len()) as i8;
                    let degree = diatonic[index % diatonic.len()];
                    *slot = octave * 12 + degree;
                }
                out
            }
            PitchLayout::Pentatonic => {
                let penta: &[i8] = match self.mode {
                    Mode::Major => &PENTATONIC_MAJOR,
                    Mode::Minor => &PENTATONIC_MINOR,
                };
                let mut out = [0_i8; 16];
                for (index, slot) in out.iter_mut().enumerate() {
                    let octave = (index / penta.len()) as i8;
                    let degree = penta[index % penta.len()];
                    *slot = octave * 12 + degree;
                }
                out
            }
            PitchLayout::Chromatic => {
                let mut out = [0_i8; 16];
                for (index, slot) in out.iter_mut().enumerate() {
                    *slot = index as i8 - 4;
                }
                out
            }
        };

        semitones
            .iter()
            .enumerate()
            .map(|(pad, &st)| {
                let pc = (tonic as i32 + i32::from(st)).rem_euclid(12) as usize;
                let rel = i32::from(st).rem_euclid(12) as i8;
                let in_scale = diatonic.contains(&rel);
                let anchor = rel == 0 || rel == 7;
                PitchPad {
                    pad,
                    semitones: st,
                    rate: 2.0_f64.powf(f64::from(st) / 12.0),
                    note: NOTE_NAMES[pc].to_string(),
                    in_scale,
                    anchor,
                }
            })
            .collect()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HarmonicFit {
    /// 0..=1 natural harmonic compatibility without pitching.
    pub compatibility: f64,
    /// Minimal semitone shift (-6..=+6) to lock incoming record into reference key.
    pub recommended_semitones: i8,
    /// Playback speed ratio corresponding to `recommended_semitones`.
    pub recommended_rate: f64,
    /// Plain-language harmonic relationship.
    pub relation: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PerceptualAttack {
    /// First energy rise above the onset floor, in milliseconds.
    pub onset_ms: f64,
    /// Psychoacoustic P-center (perceived rhythmic moment), in milliseconds.
    pub p_center_ms: f64,
    /// Frames of pre-roll so the perceived hit lands directly on the beat.
    pub pre_roll_frames: usize,
    /// 0..=1 transient sharpness (1 = instant click/rim, 0 = slow swell).
    pub sharpness: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpectralBands {
    /// Sub & kick fundamental (< 140 Hz).
    pub sub: f64,
    /// Warmth & mud clash zone (140 – 450 Hz).
    pub low_mid: f64,
    /// Vocal, snare crack & melodic presence (450 – 3500 Hz).
    pub presence: f64,
    /// Hi-hats, transient air & shimmer (> 3500 Hz).
    pub air: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PadAcoustics {
    pub loudness_lufs: f64,
    pub peak_db: f64,
    pub crest_db: f64,
    pub bands: SpectralBands,
    pub attack: PerceptualAttack,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PadBalance {
    pub pad: usize,
    /// Recommended perceptual gain trim in dB so pads hit with equal weight.
    pub gain_db: f64,
    /// Optional high-pass cutoff (Hz) to clear sub rumble on non-bass pads.
    pub high_pass_hz: Option<f64>,
    /// Optional low-mid unmasking dip (negative dB) around 260 Hz.
    pub low_mid_dip_db: f64,
    /// Gentle stereo placement (-0.35..=+0.35); sub-heavy voices stay centered.
    pub suggested_pan: f64,
    /// Pre-roll frames from P-center analysis for pocket-tight triggering.
    pub pre_roll_frames: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MaskingClash {
    pub pad_a: usize,
    pub pad_b: usize,
    pub band: String,
    pub severity: f64,
    pub advice: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KitBalance {
    pub target_lufs: f64,
    pub pads: Vec<PadBalance>,
    pub clashes: Vec<MaskingClash>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroovePocket {
    /// Measured off-beat swing ratio (0.50 = straight, ~0.60–0.66 = triplet).
    pub swing_ratio: f64,
    /// Mapped to Beatmaker's 0.0..=0.60 swing control.
    pub swing_amount: f64,
    /// 0..=1 rhythmic tightness of source onsets against the grid.
    pub tightness: f64,
    /// Natural backbeat layback in milliseconds (0..=12 ms).
    pub layback_ms: f64,
}

// ── FFT & harmonic analysis ─────────────────────────────────────────────────

fn fft_in_place(re: &mut [f64], im: &mut [f64]) {
    let n = re.len();
    debug_assert!(n.is_power_of_two() && im.len() == n);
    let mut j = 0_usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2_usize;
    while len <= n {
        let half = len >> 1;
        let angle = -2.0 * PI / len as f64;
        let (wr, wi) = (angle.cos(), angle.sin());
        let mut start = 0;
        while start < n {
            let (mut cr, mut ci) = (1.0, 0.0);
            for k in 0..half {
                let a = start + k;
                let b = a + half;
                let tr = re[b] * cr - im[b] * ci;
                let ti = re[b] * ci + im[b] * cr;
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
                let next_cr = cr * wr - ci * wi;
                ci = cr * wi + ci * wr;
                cr = next_cr;
            }
            start += len;
        }
        len <<= 1;
    }
}

fn pearson(a: &[f64; 12], b: &[f64; 12]) -> f64 {
    let mean_a = a.iter().sum::<f64>() / 12.0;
    let mean_b = b.iter().sum::<f64>() / 12.0;
    let (mut num, mut da, mut db) = (0.0, 0.0, 0.0);
    for i in 0..12 {
        let xa = a[i] - mean_a;
        let xb = b[i] - mean_b;
        num += xa * xb;
        da += xa * xa;
        db += xb * xb;
    }
    if da > 1e-12 && db > 1e-12 {
        num / (da * db).sqrt()
    } else {
        0.0
    }
}

/// Estimates the musical key, mode, Camelot code, and 12-bin chroma profile
/// of a mono signal using perceptual pitch-salience spectral peaks.
pub fn analyze_harmony(samples: &[f32], sample_rate: f64) -> HarmonyProfile {
    if samples.len() < 1024 || !sample_rate.is_finite() || sample_rate < 4000.0 {
        return HarmonyProfile::default();
    }

    // Target ~11–12 kHz analysis rate so an 8192-point FFT resolves bass notes
    // to ~1.4 Hz while keeping runtime well under a few milliseconds.
    let stride = (sample_rate / 11_025.0).round().max(1.0) as usize;
    let rate = sample_rate / stride as f64;
    let decimated: Vec<f64> = if stride == 1 {
        samples.iter().map(|&v| f64::from(v)).collect()
    } else {
        // Simple low-pass average per stride block avoids aliasing above 5 kHz.
        samples
            .chunks_exact(stride)
            .map(|c| c.iter().map(|&v| f64::from(v)).sum::<f64>() / stride as f64)
            .collect()
    };

    let n: usize = if decimated.len() >= 8192 {
        8192
    } else if decimated.len() >= 4096 {
        4096
    } else if decimated.len() >= 2048 {
        2048
    } else {
        1024
    };
    if decimated.len() < n {
        return HarmonyProfile::default();
    }

    let hop = ((decimated.len() - n) / 120).max(n / 2);
    let win: Vec<f64> = (0..n)
        .map(|i| 0.5 - 0.5 * (2.0 * PI * i as f64 / n as f64).cos())
        .collect();
    let mut re = vec![0.0_f64; n];
    let mut im = vec![0.0_f64; n];
    let mut chroma = [0.0_f64; 12];

    let lo = ((55.0 * n as f64 / rate).ceil() as usize).max(2);
    let hi = ((1800.0 * n as f64 / rate).floor() as usize).min(n / 2 - 2);
    if lo >= hi {
        return HarmonyProfile::default();
    }

    let mut start = 0;
    let mut frames_used = 0_usize;
    while start + n <= decimated.len() {
        for i in 0..n {
            re[i] = decimated[start + i] * win[i];
            im[i] = 0.0;
        }
        fft_in_place(&mut re, &mut im);

        let mut frame = [0.0_f64; 12];
        let mut prev = re[lo - 1].hypot(im[lo - 1]);
        let mut cur = re[lo].hypot(im[lo]);
        for k in lo..=hi {
            let next = re[k + 1].hypot(im[k + 1]);
            if cur > prev && cur >= next && cur > 1e-6 {
                let den = prev - 2.0 * cur + next;
                let offset = if den.abs() > 1e-12 {
                    (0.5 * (prev - next) / den).clamp(-0.5, 0.5)
                } else {
                    0.0
                };
                let freq = (k as f64 + offset) * rate / n as f64;
                if freq > 30.0 {
                    let midi = 69.0 + 12.0 * (freq / 440.0).log2();
                    let nearest = midi.round();
                    let dist = (midi - nearest).abs();
                    if dist < 0.42 {
                        let pc = (nearest as i32).rem_euclid(12) as usize;
                        // Perceptual compression (sqrt) + tuning focus.
                        frame[pc] += cur.sqrt() * (1.0 - dist * 2.0).max(0.0);
                    }
                }
            }
            prev = cur;
            cur = next;
        }
        let sum: f64 = frame.iter().sum();
        if sum > 1e-9 {
            for i in 0..12 {
                chroma[i] += frame[i] / sum;
            }
            frames_used += 1;
        }
        start += hop;
    }

    if frames_used == 0 {
        return HarmonyProfile::default();
    }

    let total: f64 = chroma.iter().sum();
    if total > 1e-9 {
        for v in &mut chroma {
            *v /= total;
        }
    }

    let mut best_score = f64::NEG_INFINITY;
    let mut second_score = f64::NEG_INFINITY;
    let mut best_tonic = 0_u8;
    let mut best_mode = Mode::Major;

    for root in 0..12 {
        let mut rotated = [0.0_f64; 12];
        for i in 0..12 {
            rotated[i] = chroma[(i + root) % 12];
        }
        for (mode, profile) in [(Mode::Major, &PROFILE_MAJOR), (Mode::Minor, &PROFILE_MINOR)] {
            let score = pearson(&rotated, profile);
            if score > best_score {
                second_score = best_score;
                best_score = score;
                best_tonic = root as u8;
                best_mode = mode;
            } else if score > second_score {
                second_score = score;
            }
        }
    }

    if best_score <= 0.12 {
        return HarmonyProfile {
            chroma,
            ..HarmonyProfile::default()
        };
    }

    let margin = (best_score - second_score.max(0.0)).max(0.0);
    let confidence = (best_score * 0.75 + margin * 1.25).clamp(0.0, 1.0);
    let root = usize::from(best_tonic);
    let (key, camelot) = match best_mode {
        Mode::Major => (NOTE_NAMES[root].to_string(), CAMELOT_MAJOR[root].to_string()),
        Mode::Minor => (
            format!("{}m", NOTE_NAMES[root]),
            CAMELOT_MINOR[root].to_string(),
        ),
    };

    HarmonyProfile {
        tonic: best_tonic,
        mode: best_mode,
        key,
        camelot,
        confidence,
        chroma,
    }
}

/// Evaluates how cleanly two records fit harmonically and finds the minimal
/// semitone shift to lock an incoming record into the reference key.
pub fn harmonic_fit(reference: &HarmonyProfile, incoming: &HarmonyProfile) -> HarmonicFit {
    if !reference.detected() || !incoming.detected() {
        return HarmonicFit {
            compatibility: 0.5,
            recommended_semitones: 0,
            recommended_rate: 1.0,
            relation: "Unpitched / percussive".into(),
        };
    }

    // Effective major-equivalent tonic aligns relative major/minor (e.g. Am <-> C).
    let major_equiv = |p: &HarmonyProfile| -> i32 {
        match p.mode {
            Mode::Major => i32::from(p.tonic),
            Mode::Minor => (i32::from(p.tonic) + 3) % 12,
        }
    };
    let ref_maj = major_equiv(reference);
    let inc_maj = major_equiv(incoming);
    let diff = (ref_maj - inc_maj).rem_euclid(12);
    let shift = if diff > 6 { diff - 12 } else { diff } as i8;

    // Cosine similarity of the two normalized chroma distributions.
    let dot: f64 = reference
        .chroma
        .iter()
        .zip(&incoming.chroma)
        .map(|(a, b)| a * b)
        .sum();
    let norm_a = reference.chroma.iter().map(|v| v * v).sum::<f64>().sqrt();
    let norm_b = incoming.chroma.iter().map(|v| v * v).sum::<f64>().sqrt();
    let chroma_sim = if norm_a > 1e-9 && norm_b > 1e-9 {
        (dot / (norm_a * norm_b)).clamp(0.0, 1.0)
    } else {
        0.5
    };

    let (wheel_score, relation) = match diff {
        0 if reference.mode == incoming.mode => (1.0, "Same key".to_string()),
        0 => (0.95, "Relative key".to_string()),
        7 => (0.88, "Fifth (energy lift)".to_string()),
        5 => (0.88, "Fourth (warm resolution)".to_string()),
        2 | 10 => (0.62, format!("Shift {:+} st to lock", shift)),
        _ => (0.35, format!("Shift {:+} st to lock", shift)),
    };

    let compatibility = (wheel_score * 0.65 + chroma_sim * 0.35).clamp(0.0, 1.0);
    let recommended_semitones = if diff == 0 { 0 } else { shift };
    let recommended_rate = 2.0_f64.powf(f64::from(recommended_semitones) / 12.0);

    HarmonicFit {
        compatibility,
        recommended_semitones,
        recommended_rate,
        relation,
    }
}

// ── Perceptual attack center (P-center) ─────────────────────────────────────

/// Estimates a sample's psychoacoustic P-center (the moment listeners perceive
/// the rhythmic beat landing) over its opening attack window.
pub fn perceptual_attack_offset(samples: &[f32], sample_rate: f64) -> PerceptualAttack {
    if samples.len() < 16 || !sample_rate.is_finite() || sample_rate <= 0.0 {
        return PerceptualAttack::default();
    }

    let hop = ((sample_rate * 0.002).round() as usize).max(1);
    let scan_frames = ((sample_rate * 0.140).round() as usize).min(samples.len());
    let env: Vec<f64> = samples[..scan_frames]
        .chunks(hop)
        .map(|chunk| {
            let energy: f64 = chunk.iter().map(|&v| f64::from(v) * f64::from(v)).sum();
            (energy / chunk.len().max(1) as f64).sqrt()
        })
        .collect();

    let (peak_idx, peak_val) = env
        .iter()
        .copied()
        .enumerate()
        .fold((0_usize, 0.0_f64), |best, item| {
            if item.1 > best.1 {
                item
            } else {
                best
            }
        });
    if peak_val <= 1e-6 {
        return PerceptualAttack::default();
    }

    // Onset floor = 10% of peak energy before the peak.
    let onset_floor = peak_val * 0.10;
    let mut onset_idx = peak_idx;
    while onset_idx > 0 && env[onset_idx - 1] >= onset_floor {
        onset_idx -= 1;
    }

    // Energy-weighted rise centroid between onset and peak, blended with the
    // classic 50% rise-time P-center model (Gordon 1987 / Danielsen 2019).
    let (mut slope_weight, mut slope_pos) = (0.0_f64, 0.0_f64);
    for idx in onset_idx..=peak_idx {
        let prev = if idx > 0 { env[idx - 1] } else { 0.0 };
        let rise = (env[idx] - prev).max(0.0);
        if rise > 0.0 {
            slope_weight += rise;
            slope_pos += rise * idx as f64;
        }
    }
    let hop_ms = hop as f64 * 1000.0 / sample_rate;
    let onset_ms = onset_idx as f64 * hop_ms;
    let peak_ms = peak_idx as f64 * hop_ms;
    let rise_ms = (peak_ms - onset_ms).max(0.0);

    let slope_ms = if slope_weight > 1e-9 {
        (slope_pos / slope_weight) * hop_ms
    } else {
        onset_ms + rise_ms * 0.5
    };
    let p_center_ms = (0.5 * (onset_ms + rise_ms * 0.5) + 0.5 * slope_ms).clamp(0.0, 45.0);
    let pre_roll_frames = ((p_center_ms / 1000.0) * sample_rate).round() as usize;
    // A <= 4 ms rise reads as razor-sharp (1.0); >= 35 ms reads as a soft bloom.
    let sharpness = (1.0 - ((rise_ms - 4.0) / 31.0)).clamp(0.0, 1.0);

    PerceptualAttack {
        onset_ms,
        p_center_ms,
        pre_roll_frames,
        sharpness,
    }
}

// ── ITU-R BS.1770 K-weighting & critical-band balance ───────────────────────

#[derive(Clone, Copy)]
struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1: f64,
    z2: f64,
}

impl Biquad {
    fn new(b0: f64, b1: f64, b2: f64, a1: f64, a2: f64) -> Self {
        Self {
            b0,
            b1,
            b2,
            a1,
            a2,
            z1: 0.0,
            z2: 0.0,
        }
    }

    fn lowpass(freq: f64, sample_rate: f64) -> Self {
        let w = 2.0 * PI * freq.clamp(10.0, sample_rate * 0.45) / sample_rate;
        let cs = w.cos();
        let al = w.sin() / (2.0 * std::f64::consts::FRAC_1_SQRT_2);
        let a0 = 1.0 + al;
        let b0 = (1.0 - cs) * 0.5;
        Self::new(b0 / a0, (1.0 - cs) / a0, b0 / a0, -2.0 * cs / a0, (1.0 - al) / a0)
    }

    fn highpass(freq: f64, sample_rate: f64) -> Self {
        let w = 2.0 * PI * freq.clamp(10.0, sample_rate * 0.45) / sample_rate;
        let cs = w.cos();
        let al = w.sin() / (2.0 * std::f64::consts::FRAC_1_SQRT_2);
        let a0 = 1.0 + al;
        let b0 = (1.0 + cs) * 0.5;
        Self::new(
            b0 / a0,
            -(1.0 + cs) / a0,
            b0 / a0,
            -2.0 * cs / a0,
            (1.0 - al) / a0,
        )
    }

    /// ITU-R BS.1770 stage-1 head acoustics high-shelf (+4 dB above ~1681 Hz).
    fn k_shelf(sample_rate: f64) -> Self {
        let f0 = 1681.974450955533_f64.min(sample_rate * 0.42);
        let db = 3.999843853973347_f64;
        let q = 0.7071752369554196_f64;
        let k = (PI * f0 / sample_rate).tan();
        let vh = 10.0_f64.powf(db / 20.0);
        let vb = vh.powf(0.4996667741545416);
        let a0 = 1.0 + k / q + k * k;
        Self::new(
            (vh + vb * k / q + k * k) / a0,
            2.0 * (k * k - vh) / a0,
            (vh - vb * k / q + k * k) / a0,
            2.0 * (k * k - 1.0) / a0,
            (1.0 - k / q + k * k) / a0,
        )
    }

    /// ITU-R BS.1770 stage-2 RLB high-pass (~38 Hz).
    fn k_rlb(sample_rate: f64) -> Self {
        let f0 = 38.13547087602444_f64;
        let q = 0.5003270373238773_f64;
        let k = (PI * f0 / sample_rate).tan();
        let a0 = 1.0 + k / q + k * k;
        Self::new(
            1.0 / a0,
            -2.0 / a0,
            1.0 / a0,
            2.0 * (k * k - 1.0) / a0,
            (1.0 - k / q + k * k) / a0,
        )
    }

    #[inline]
    fn tick(&mut self, x: f64) -> f64 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }
}

/// Measures a single pad's K-weighted perceived loudness, crest factor,
/// four critical-band zones, and psychoacoustic P-center.
pub fn analyze_pad_acoustics(samples: &[f32], sample_rate: f64) -> PadAcoustics {
    if samples.is_empty() || !sample_rate.is_finite() || sample_rate < 4000.0 {
        return PadAcoustics::default();
    }

    let mut shelf = Biquad::k_shelf(sample_rate);
    let mut rlb = Biquad::k_rlb(sample_rate);
    let mut lp_sub = Biquad::lowpass(140.0, sample_rate);
    let mut hp_low_mid = Biquad::highpass(140.0, sample_rate);
    let mut lp_low_mid = Biquad::lowpass(450.0, sample_rate);
    let mut hp_pres = Biquad::highpass(450.0, sample_rate);
    let mut lp_pres = Biquad::lowpass(3500.0, sample_rate);
    let mut hp_air = Biquad::highpass(3500.0, sample_rate);

    let mut peak = 0.0_f64;
    let mut raw_sq = 0.0_f64;
    let mut k_sq = 0.0_f64;
    let (mut e_sub, mut e_lm, mut e_pres, mut e_air) = (0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64);

    // Measure over active audio (skip trailing silence so long pad tails don't
    // artificially drag down perceived hit loudness).
    let max_abs = samples
        .iter()
        .fold(0.0_f32, |m, &v| m.max(v.abs()));
    if max_abs <= 1e-6 {
        return PadAcoustics {
            loudness_lufs: -70.0,
            peak_db: -120.0,
            crest_db: 0.0,
            bands: SpectralBands::default(),
            attack: PerceptualAttack::default(),
        };
    }
    let active_floor = f64::from(max_abs) * 0.03;
    let mut active_count = 0_usize;

    for &sample in samples {
        let x = f64::from(sample);
        peak = peak.max(x.abs());
        let kw = rlb.tick(shelf.tick(x));

        let sub = lp_sub.tick(x);
        let lm = lp_low_mid.tick(hp_low_mid.tick(x));
        let pres = lp_pres.tick(hp_pres.tick(x));
        let air = hp_air.tick(x);

        if x.abs() >= active_floor || kw.abs() >= active_floor * 0.5 {
            raw_sq += x * x;
            k_sq += kw * kw;
            active_count += 1;
        }
        e_sub += sub * sub;
        e_lm += lm * lm;
        e_pres += pres * pres;
        e_air += air * air;
    }

    let denom = active_count.max(1) as f64;
    let rms = (raw_sq / denom).sqrt().max(1e-6);
    let k_mean = (k_sq / denom).max(1e-12);
    // BS.1770 loudness equation: -0.691 + 10 * log10(mean square).
    let loudness_lufs = (-0.691 + 10.0 * k_mean.log10()).clamp(-70.0, 0.0);
    let peak_db = 20.0 * peak.max(1e-6).log10();
    let crest_db = (peak_db - 20.0 * rms.log10()).max(0.0);

    let band_total = (e_sub + e_lm + e_pres + e_air).max(1e-12);
    let bands = SpectralBands {
        sub: e_sub / band_total,
        low_mid: e_lm / band_total,
        presence: e_pres / band_total,
        air: e_air / band_total,
    };

    PadAcoustics {
        loudness_lufs,
        peak_db,
        crest_db,
        bands,
        attack: perceptual_attack_offset(samples, sample_rate),
    }
}

/// Computes deterministic perceptual gain trims, unmasking EQ suggestions,
/// stereo placement, and critical-band clash warnings across a pad kit.
pub fn balance_kit(pads: &[PadAcoustics]) -> KitBalance {
    if pads.is_empty() {
        return KitBalance::default();
    }

    let mut audible: Vec<f64> = pads
        .iter()
        .map(|p| p.loudness_lufs)
        .filter(|&l| l > -60.0)
        .collect();
    if audible.is_empty() {
        return KitBalance::default();
    }
    audible.sort_by(|a, b| a.total_cmp(b));
    let target_lufs = audible[audible.len() / 2];

    let kit_has_sub = pads.iter().any(|p| p.bands.sub >= 0.35);
    let mud_heavy_count = pads.iter().filter(|p| p.bands.low_mid >= 0.35).count();

    let mut pan_toggle = -1.0_f64;
    let mut balances = Vec::with_capacity(pads.len());
    for (index, pad) in pads.iter().enumerate() {
        if pad.loudness_lufs <= -60.0 {
            balances.push(PadBalance {
                pad: index,
                gain_db: 0.0,
                high_pass_hz: None,
                low_mid_dip_db: 0.0,
                suggested_pan: 0.0,
                pre_roll_frames: pad.attack.pre_roll_frames,
            });
            continue;
        }

        // Perceptual tilt: bright hats/air voices sound aggressively loud at the
        // same LUFS as a kick, so gently back off air-dominant pads (~2.5 dB).
        let air_offset = -pad.bands.air * 2.5;
        let raw_gain = (target_lufs + air_offset) - pad.loudness_lufs;
        // Never push a pad above -1 dBFS peak headroom.
        let max_safe_gain = (-1.0 - pad.peak_db).max(-12.0);
        let gain_db = raw_gain.min(max_safe_gain).clamp(-12.0, 12.0);

        let high_pass_hz = if kit_has_sub && pad.bands.sub < 0.18 && pad.bands.sub > 0.03 {
            Some(if pad.bands.air > 0.45 { 180.0 } else { 105.0 })
        } else {
            None
        };

        let low_mid_dip_db = if mud_heavy_count >= 2 && pad.bands.low_mid >= 0.35 && pad.bands.sub < 0.35 {
            -((pad.bands.low_mid - 0.25) * 6.0).clamp(1.0, 3.5)
        } else {
            0.0
        };

        // Keep sub & kick voices dead center; gently fan mid/air voices for width.
        let suggested_pan = if pad.bands.sub >= 0.30 {
            0.0
        } else {
            let spread = (0.14 + pad.bands.air * 0.22).min(0.35);
            let p = spread * pan_toggle;
            pan_toggle = -pan_toggle;
            p
        };

        balances.push(PadBalance {
            pad: index,
            gain_db,
            high_pass_hz,
            low_mid_dip_db,
            suggested_pan,
            pre_roll_frames: pad.attack.pre_roll_frames,
        });
    }

    // Identify pairs of pads competing directly in Sub or Low-Mid masking bands.
    let mut clashes = Vec::new();
    for a in 0..pads.len() {
        if pads[a].loudness_lufs <= -60.0 {
            continue;
        }
        for b in (a + 1)..pads.len() {
            if pads[b].loudness_lufs <= -60.0 {
                continue;
            }
            let sub_overlap = pads[a].bands.sub.min(pads[b].bands.sub);
            let lm_overlap = pads[a].bands.low_mid.min(pads[b].bands.low_mid);
            if sub_overlap >= 0.40 {
                clashes.push(MaskingClash {
                    pad_a: a,
                    pad_b: b,
                    band: "sub".into(),
                    severity: sub_overlap.clamp(0.0, 1.0),
                    advice: "Competing sub energy (<140 Hz): choke together or high-pass one pad."
                        .into(),
                });
            } else if lm_overlap >= 0.42 {
                clashes.push(MaskingClash {
                    pad_a: a,
                    pad_b: b,
                    band: "lowMid".into(),
                    severity: lm_overlap.clamp(0.0, 1.0),
                    advice: "Competing low-mid body (140–450 Hz): dip ~2 dB or pan apart.".into(),
                });
            }
        }
    }

    KitBalance {
        target_lufs,
        pads: balances,
        clashes,
    }
}

// ── Groove pocket & human swing measurement ─────────────────────────────────

/// Measures a record's natural human swing ratio, grid tightness, and backbeat
/// layback from its detected onset times (in seconds) and tempo.
pub fn analyze_groove_pocket(onsets_seconds: &[f64], bpm: f64, beat_offset_seconds: f64) -> GroovePocket {
    if onsets_seconds.len() < 8 || !bpm.is_finite() || !(40.0..=220.0).contains(&bpm) {
        return GroovePocket {
            swing_ratio: 0.5,
            swing_amount: 0.0,
            tightness: 0.5,
            layback_ms: 0.0,
        };
    }

    let beat = 60.0 / bpm;
    let eighth = beat * 0.5;
    let mut offbeat_phases = Vec::new();
    let mut grid_errors = Vec::new();

    for &t in onsets_seconds {
        if !t.is_finite() {
            continue;
        }
        let in_beat = (t - beat_offset_seconds).rem_euclid(beat) / beat;
        // Collect hits landing near the off-beat (roughly 0.36..0.72 of a beat)
        // to measure actual eighth-note swing placement.
        if (0.36..=0.72).contains(&in_beat) {
            offbeat_phases.push(in_beat);
        }
        let nearest_eighth = ((t - beat_offset_seconds) / eighth).round() * eighth;
        let err = ((t - beat_offset_seconds) - nearest_eighth).abs() / eighth;
        grid_errors.push(err);
    }

    let swing_ratio = if offbeat_phases.len() >= 4 {
        offbeat_phases.sort_by(|a, b| a.total_cmp(b));
        offbeat_phases[offbeat_phases.len() / 2].clamp(0.50, 0.68)
    } else {
        0.50
    };
    // Map [0.50 .. 0.667] swing ratio cleanly onto Beatmaker's [0.0 .. 0.60] swing control.
    let swing_amount = (((swing_ratio - 0.50) / 0.167) * 0.60).clamp(0.0, 0.60);

    let tightness = if grid_errors.is_empty() {
        0.5
    } else {
        grid_errors.sort_by(|a, b| a.total_cmp(b));
        let median_err = grid_errors[grid_errors.len() / 2];
        (1.0 - (median_err / 0.22)).clamp(0.0, 1.0)
    };

    // Slower, looser grooves carry more natural snare layback; crisp fast tracks stay tight.
    let tempo_factor = ((135.0 - bpm) / 55.0).clamp(0.0, 1.0);
    let layback_ms = ((1.0 - tightness) * 6.0 + tempo_factor * 5.0).clamp(0.0, 12.0);

    GroovePocket {
        swing_ratio,
        swing_amount,
        tightness,
        layback_ms,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chord(freqs: &[f64], sr: f64, seconds: f64) -> Vec<f32> {
        let len = (sr * seconds) as usize;
        let mut out = vec![0.0_f32; len];
        for (i, slot) in out.iter_mut().enumerate() {
            let t = i as f64 / sr;
            let mut sum = 0.0;
            for &f in freqs {
                sum += (2.0 * PI * f * t).sin()
                    + 0.45 * (2.0 * PI * f * 2.0 * t).sin()
                    + 0.2 * (2.0 * PI * f * 3.0 * t).sin();
            }
            *slot = (sum / (freqs.len() as f64 * 1.8)) as f32;
        }
        out
    }

    #[test]
    fn detects_minor_and_major_keys_and_builds_scale_locked_pads() {
        // A minor triad: A2 (110), C3 (130.81), E3 (164.81), A3 (220), E4 (329.63)
        let am = chord(&[110.0, 130.81, 164.81, 220.0, 329.63], 12_000.0, 3.0);
        let h = analyze_harmony(&am, 12_000.0);
        assert!(h.detected(), "expected key detection for A minor chord");
        assert_eq!(h.key, "Am");
        assert_eq!(h.camelot, "8A");
        assert!(h.confidence > 0.4);

        let scale_pads = h.pitch_pads(PitchLayout::Scale);
        assert_eq!(scale_pads.len(), 16);
        assert_eq!(scale_pads[0].semitones, 0);
        assert!(scale_pads[0].anchor);
        assert_eq!(scale_pads[7].semitones, 12);
        assert!(scale_pads.iter().all(|p| p.in_scale));

        let penta = h.pitch_pads(PitchLayout::Pentatonic);
        assert_eq!(penta[0].semitones, 0);
        assert_eq!(penta[1].semitones, 3);
        assert_eq!(penta[5].semitones, 12);
    }

    #[test]
    fn harmonic_fit_recognizes_relative_keys_and_recommends_minimal_shift() {
        let am = analyze_harmony(&chord(&[110.0, 130.81, 164.81, 220.0], 12_000.0, 2.5), 12_000.0);
        let c_maj = analyze_harmony(&chord(&[130.81, 164.81, 196.0, 261.63], 12_000.0, 2.5), 12_000.0);
        let fit_rel = harmonic_fit(&am, &c_maj);
        assert_eq!(fit_rel.recommended_semitones, 0);
        assert!(fit_rel.compatibility > 0.8);

        let bm = analyze_harmony(&chord(&[123.47, 146.83, 185.0, 246.94], 12_000.0, 2.5), 12_000.0);
        let fit_shift = harmonic_fit(&am, &bm);
        assert_eq!(fit_shift.recommended_semitones, -2);
    }

    #[test]
    fn p_center_distinguishes_sharp_transient_from_slow_swell() {
        let sr = 48_000.0;
        let len = (sr * 0.2) as usize;
        // Sharp rimshot: instant attack at 0 ms.
        let mut sharp = vec![0.0_f32; len];
        for (i, slot) in sharp.iter_mut().enumerate() {
            let t = i as f64 / sr;
            *slot = ((2.0 * PI * 900.0 * t).sin() * (-t / 0.015).exp()) as f32;
        }
        // Slow vocal/brass swell: 30 ms linear attack ramp.
        let mut slow = vec![0.0_f32; len];
        for (i, slot) in slow.iter_mut().enumerate() {
            let t = i as f64 / sr;
            let env = (t / 0.032).min(1.0) * (-(t - 0.032).max(0.0) / 0.08).exp();
            *slot = ((2.0 * PI * 260.0 * t).sin() * env) as f32;
        }

        let a_sharp = perceptual_attack_offset(&sharp, sr);
        let a_slow = perceptual_attack_offset(&slow, sr);
        assert!(a_sharp.p_center_ms < 5.0);
        assert!(a_slow.p_center_ms > a_sharp.p_center_ms + 8.0);
        assert!(a_sharp.sharpness > a_slow.sharpness + 0.4);
    }

    #[test]
    fn k_weighted_balance_flags_sub_clash_and_high_passes_non_sub_pads() {
        let sr = 48_000.0;
        let make = |freq: f64, amp: f64| -> Vec<f32> {
            (0..9600)
                .map(|i| (amp * (2.0 * PI * freq * i as f64 / sr).sin()) as f32)
                .collect()
        };
        let kick = analyze_pad_acoustics(&make(65.0, 0.7), sr);
        let bass = analyze_pad_acoustics(&make(80.0, 0.65), sr);
        // Bright hat with slight 70 Hz rumble bleed.
        let hat_sig: Vec<f32> = (0..9600)
            .map(|i| {
                let t = i as f64 / sr;
                (0.25 * (2.0 * PI * 6500.0 * t).sin() + 0.08 * (2.0 * PI * 70.0 * t).sin()) as f32
            })
            .collect();
        let hat = analyze_pad_acoustics(&hat_sig, sr);

        assert!(kick.bands.sub > 0.7);
        assert!(hat.bands.air > 0.7);

        let balance = balance_kit(&[kick, bass, hat]);
        assert_eq!(balance.pads.len(), 3);
        assert_eq!(balance.pads[0].suggested_pan, 0.0);
        assert!(balance.pads[2].high_pass_hz.is_some());
        assert!(balance.clashes.iter().any(|c| c.band == "sub" && c.pad_a == 0 && c.pad_b == 1));
    }

    #[test]
    fn groove_pocket_measures_straight_vs_swung_onsets() {
        let bpm = 100.0;
        let beat = 60.0 / bpm;
        let mut straight = Vec::new();
        let mut swung = Vec::new();
        for bar in 0..8 {
            let base = bar as f64 * beat;
            straight.push(base);
            straight.push(base + beat * 0.50);
            swung.push(base);
            swung.push(base + beat * 0.62);
        }
        let p_straight = analyze_groove_pocket(&straight, bpm, 0.0);
        let p_swung = analyze_groove_pocket(&swung, bpm, 0.0);
        assert!((p_straight.swing_ratio - 0.50).abs() < 0.02);
        assert!((p_swung.swing_ratio - 0.62).abs() < 0.02);
        assert!(p_swung.swing_amount > p_straight.swing_amount + 0.30);
    }
}
