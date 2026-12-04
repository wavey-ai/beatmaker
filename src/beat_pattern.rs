//! Bounded sample-pattern generation and editing for the beatmaker.
use crate::beatmaker::rhythm::{self, RecordContext, TurnCycle};
use serde::{Deserialize, Serialize};
use std::f64::consts::PI;

const MAX_LAYERS: usize = 16;
const STEPS_PER_BAR: usize = 16;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceProfile {
    pub low: f64,
    pub mid: f64,
    pub high: f64,
    pub transient: f64,
    pub onset_ratio: f64,
}

pub fn source_profile(samples: &[f32], sample_rate: f64) -> SourceProfile {
    if samples.len() < 2 || !sample_rate.is_finite() || sample_rate <= 0.0 {
        return SourceProfile::default();
    }
    // Trapezoidal filters preserve the high band's gain at analysis rates.
    // A one-pole exponential smoother attenuated the high residual at 12 kHz.
    let coefficient = |frequency: f64| {
        let g = (PI * frequency.min(sample_rate * 0.45) / sample_rate).tan();
        g / (1.0 + g)
    };
    let low_alpha = coefficient(180.0);
    let high_alpha = coefficient(2200.0);
    let (mut low_pass, mut high_pass) = (0.0, 0.0);
    let (mut low, mut mid, mut high, mut energy, mut peak) = (0.0, 0.0, 0.0, 0.0, 0.0_f64);
    let hop = (sample_rate * 0.005).round().max(1.0) as usize;
    let (mut previous, mut strongest, mut onset) = (0.0, 0.0, 0);
    for (block_index, block) in samples.chunks(hop).enumerate() {
        let mut block_energy = 0.0;
        for &sample in block {
            let value = if sample.is_finite() {
                f64::from(sample)
            } else {
                0.0
            };
            let low_delta = low_alpha * (value - low_pass);
            let high_delta = high_alpha * (value - high_pass);
            let low_sample = low_pass + low_delta;
            let high_sample = high_pass + high_delta;
            low_pass = low_sample + low_delta;
            high_pass = high_sample + high_delta;
            low += low_sample * low_sample;
            mid += (high_sample - low_sample).powi(2);
            high += (value - high_sample).powi(2);
            energy += value * value;
            block_energy += value * value;
            peak = peak.max(value.abs());
        }
        let rms = (block_energy / block.len() as f64).sqrt();
        let rise = (rms - previous).max(0.0);
        if rise > strongest {
            strongest = rise;
            onset = block_index * hop;
        }
        previous = rms;
    }
    let total = (low + mid + high).max(1e-12);
    let rms = (energy / samples.len() as f64).sqrt().max(1e-9);
    SourceProfile {
        low: low / total,
        mid: mid / total,
        high: high / total,
        transient: ((peak / rms - 1.0) / 7.0).clamp(0.0, 1.0),
        onset_ratio: onset.saturating_sub((sample_rate * 0.003) as usize) as f64
            / samples.len() as f64,
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PadProfile {
    #[serde(default)]
    pub role: Option<String>,
    pub index: usize,
    pub profile: SourceProfile,
    #[serde(default)]
    pub signature: Option<crate::beat_composer::SampleSignature>,
    #[serde(default = "one")]
    pub rate: f64,
    /// The beat this pad holds in the record's hook.
    #[serde(default)]
    pub slice: Option<usize>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Note {
    pub step: usize,
    pub velocity: f64,
    /// Gate multiplier. A ghost and an accent can use different lengths.
    #[serde(default = "one")]
    pub length: f64,
    /// Fractions of one sixteenth note, before swing.
    #[serde(default)]
    pub nudge: f64,
    #[serde(default = "one_usize")]
    pub repeats: usize,
    /// Resampling in semitones. Zero preserves the pad's tuning.
    #[serde(default)]
    pub pitch: f64,
}
impl Note {
    fn new(step: usize, velocity: f64) -> Self {
        Self {
            step,
            velocity,
            length: 1.0,
            nudge: 0.0,
            repeats: 1,
            pitch: 0.0,
        }
    }
}
fn one() -> f64 {
    1.0
}
fn one_usize() -> usize {
    1
}
fn two() -> usize {
    2
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Origin {
    Autopilot,
    Model,
    #[default]
    Edited,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Layer {
    pub pad: usize,
    pub name: String,
    pub gain: f64,
    pub gate: f64,
    pub offset: f64,
    pub muted: bool,
    pub solo: bool,
    pub notes: Vec<Note>,
    /// The hook beat this layer plays, when its pad is a slice of the hook.
    /// The model exchange omits it; the layer's role there is CHOP.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hook: Option<usize>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pattern {
    pub schema_version: u32,
    pub genre: String,
    pub bpm: f64,
    pub bars: usize,
    pub swing: f64,
    pub variation: u32,
    pub layers: Vec<Layer>,
    #[serde(default)]
    pub origin: Origin,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub record: Option<RecordContext>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GenerateInput {
    pub genre: String,
    pub bpm: f64,
    pub pads: Vec<PadProfile>,
    #[serde(default)]
    pub variation: u32,
    #[serde(default = "two")]
    pub bars: usize,
    #[serde(default)]
    pub record: Option<RecordContext>,
}

fn finite(value: f64, fallback: f64, low: f64, high: f64) -> f64 {
    if value.is_finite() {
        value.clamp(low, high)
    } else {
        fallback
    }
}

pub fn role_index(name: &str) -> usize {
    match name {
        "LOW" | "BASS" => 0,
        "SNAP" => 1,
        "TOP" | "PERC" => 2,
        _ => 3,
    }
}

pub fn generate(input: GenerateInput) -> Pattern {
    let genre = match input.genre.as_str() {
        "house" | "dub" | "dubstep" | "jungle" | "footwork" | "hiphop" | "garage" => input.genre,
        _ => "house".into(),
    };
    let mut pattern = Pattern {
        schema_version: 2,
        genre: genre.clone(),
        bpm: finite(input.bpm, 120.0, 40.0, 220.0),
        bars: input.bars.clamp(1, 4),
        swing: match genre.as_str() {
            "house" => 0.12,
            "jungle" => 0.08,
            "dubstep" => 0.10,
            "dub" => 0.22,
            "hiphop" => 0.28,
            "garage" => 0.30,
            _ => 0.0,
        },
        variation: input.variation,
        layers: Vec::new(),
        origin: Origin::Autopilot,
        record: input.record.filter(RecordContext::valid),
    };
    let prepared = input.pads.iter().any(|pad| pad.role.is_some());
    if prepared && pattern.record.is_none() {
        return instrument_phrase(pattern, &input.pads);
    }
    let mut used = Vec::new();
    for (role, name) in ["LOW", "SNAP", "TOP", "TEXTURE"].iter().enumerate() {
        let role_name = if prepared && role == 3 { "CHOP" } else { name };
        let rank = |pad: &PadProfile| {
            let p = pad
                .signature
                .as_ref()
                .and_then(|s| s.voices.get(role))
                .map_or(&pad.profile, |voice| &voice.profile);
            match role {
                0 => p.low * 0.8 + p.transient * 0.2,
                1 => p.mid * 0.55 + p.transient * 0.45,
                2 => p.high * 0.8 + p.transient * 0.2,
                _ => p.mid * 0.4 + (1.0 - p.transient) * 0.6,
            }
        };
        let mut candidates: Vec<_> = input
            .pads
            .iter()
            .filter(|pad| pad.index < 16 && !used.contains(&pad.index))
            .filter(|pad| !prepared || pad.role.as_deref() == Some(role_name))
            .filter(|pad| {
                [
                    pad.profile.low,
                    pad.profile.mid,
                    pad.profile.high,
                    pad.profile.transient,
                ]
                .iter()
                .all(|value| value.is_finite())
            })
            .collect();
        candidates.sort_by(|a, b| rank(b).total_cmp(&rank(a)).then(a.index.cmp(&b.index)));
        let Some(best) = candidates.first() else {
            continue;
        };
        // Variations keep the sound's role. Only candidates near the best
        // score can replace it; unrelated bands cannot enter by chance.
        let minimum = rank(best) - 0.12;
        candidates.retain(|pad| rank(pad) >= minimum);
        candidates.truncate(3);
        let choice = if input.variation == 0 {
            0
        } else {
            (input.variation as usize + role) % candidates.len()
        };
        let pad = candidates[choice];
        used.push(pad.index);
        let voice = pad.signature.as_ref().and_then(|s| s.voices.get(role));
        let pitched = role == 3
            && voice.is_some_and(|v| v.pitch_confidence > 0.82 && v.profile.transient < 0.45);
        let mut notes = Vec::new();
        for bar in 0..pattern.bars {
            notes.extend(phrase_bar(&genre, role, bar, input.variation, pitched));
        }
        if let Some(cycle) = pattern
            .record
            .as_ref()
            .and_then(|record| rhythm::cycle(record, pad.index, pattern.bpm))
        {
            rhythm::shape(
                &mut notes,
                role,
                pattern.bars,
                &cycle,
                voice.map_or(pad.profile.onset_ratio, |v| v.offset),
            );
        }
        notes.sort_by_key(|note| note.step);
        let step_seconds = 15.0 / pattern.bpm;
        let seconds = voice.map_or([0.21, 0.145, 0.065, 0.34][role], |v| v.body_seconds)
            / finite(pad.rate, 1.0, 0.1, 8.0);
        pattern.layers.push(Layer {
            pad: pad.index,
            name: role_name.into(),
            gain: [0.96, 0.86, 0.5, 0.54][role],
            gate: (seconds / step_seconds).clamp(0.15, 8.0),
            offset: finite(
                voice.map_or(pad.profile.onset_ratio, |v| v.offset),
                0.0,
                0.0,
                0.98,
            ),
            muted: false,
            solo: false,
            notes,
            hook: None,
        });
    }

    pattern
}

fn pad_layer(pad: &PadProfile, bpm: f64) -> Layer {
    let role = match pad.role.as_deref() {
        Some("SLICE") | None => "CHOP",
        Some(role) => role,
    };
    let seconds =
        pad.signature.as_ref().map_or(0.125, |s| s.seconds) / finite(pad.rate, 1.0, 0.1, 8.0);
    Layer {
        pad: pad.index,
        name: role.into(),
        gain: [0.64, 0.52, 0.28, 0.8][role_index(role)],
        gate: (seconds / (15.0 / bpm)).clamp(0.15, 8.0),
        offset: 0.0,
        muted: false,
        solo: false,
        notes: Vec::new(),
        hook: pad.slice.filter(|_| pad.role.as_deref() == Some("SLICE")),
    }
}

fn whole_sample_note(
    layer: &Layer,
    pad: &PadProfile,
    bpm: f64,
    step: usize,
    velocity: f64,
) -> Note {
    let mut note = Note::new(step, velocity);
    let seconds =
        pad.signature.as_ref().map_or(0.125, |s| s.seconds) / finite(pad.rate, 1.0, 0.1, 8.0);
    note.length = (seconds / (layer.gate * 15.0 / bpm)).clamp(0.2, 4.0);
    note
}

/// Hook flips for the second two bars. Each beat names the slice it plays
/// and its strikes as (step within the beat, length in steps). Every beat
/// is covered: a flip retriggers a slice rather than leaving a hole.
const FLIPS: [[(usize, &[(usize, f64)]); 8]; 4] = [
    [
        (0, &[(0, 4.0)]),
        (1, &[(0, 4.0)]),
        (0, &[(0, 2.0), (2, 2.0)]),
        (3, &[(0, 4.0)]),
        (4, &[(0, 4.0)]),
        (5, &[(0, 4.0)]),
        (6, &[(0, 1.5), (2, 1.5)]),
        (7, &[(0, 1.0), (1, 1.0), (2, 1.0), (3, 1.0)]),
    ],
    [
        (4, &[(0, 4.0)]),
        (5, &[(0, 4.0)]),
        (6, &[(0, 4.0)]),
        (7, &[(0, 4.0)]),
        (0, &[(0, 4.0)]),
        (1, &[(0, 4.0)]),
        (2, &[(0, 2.0), (2, 2.0)]),
        (3, &[(0, 2.0), (2, 1.0), (3, 1.0)]),
    ],
    [
        (0, &[(0, 4.0)]),
        (0, &[(0, 2.0), (2, 2.0)]),
        (2, &[(0, 4.0)]),
        (1, &[(0, 3.0), (3, 1.0)]),
        (4, &[(0, 4.0)]),
        (4, &[(0, 2.0), (2, 1.0), (3, 1.0)]),
        (6, &[(0, 4.0)]),
        (7, &[(0, 1.0), (1, 1.0), (2, 1.0), (3, 1.0)]),
    ],
    [
        (0, &[(0, 4.0)]),
        (1, &[(0, 4.0)]),
        (2, &[(0, 4.0)]),
        (3, &[(0, 4.0)]),
        (2, &[(0, 4.0)]),
        (1, &[(0, 4.0)]),
        (0, &[(0, 2.0), (2, 2.0)]),
        (7, &[(0, 2.0), (2, 1.0), (3, 1.0)]),
    ],
];

/// A hook kit: the record's hook straight for two bars, then flipped for
/// two, over one main kit. Fill voices take ghosts, pickups and open hats,
/// so the groove keeps its identity from bar to bar.
fn hook_phrase(mut pattern: Pattern, pads: &[PadProfile]) -> Pattern {
    let variation = pattern.variation as usize;
    let genre = pattern.genre.clone();
    let group = |name: &str| -> Vec<&PadProfile> {
        pads.iter()
            .filter(|p| p.index < 16 && p.role.as_deref() == Some(name))
            .collect()
    };
    let add = |pattern: &mut Pattern, pad: &PadProfile| -> usize {
        pattern
            .layers
            .iter()
            .position(|layer| layer.pad == pad.index)
            .unwrap_or_else(|| {
                pattern.layers.push(pad_layer(pad, pattern.bpm));
                pattern.layers.len() - 1
            })
    };
    for (role, name) in ["LOW", "SNAP", "TOP"].iter().enumerate() {
        let voices = group(name);
        let Some(main) = voices.first() else {
            continue;
        };
        let index = add(&mut pattern, main);
        for bar in 0..pattern.bars {
            let notes = phrase_bar(&genre, role, bar, pattern.variation, false);
            pattern.layers[index].notes.extend(notes);
        }
        let Some(fill) = voices.get(1) else {
            continue;
        };
        let index = add(&mut pattern, fill);
        pattern.layers[index].gain *= 0.85;
        for bar in 0..pattern.bars {
            let steps: &[(usize, f64)] = match (role, bar % 2 == 1, genre.as_str()) {
                // A second kick answers the phrase with a pickup.
                (0, true, _) => &[(14, 0.62)],
                // Ghost snares fill the answer bars.
                (1, true, "house") => &[(7, 0.3), (15, 0.26)],
                (1, true, _) => &[(7, 0.28), (9, 0.24), (15, 0.3)],
                (1, false, "dub" | "dubstep") => &[(14, 0.3)],
                (1, false, _) => &[(10, 0.22)],
                // Open hats on the offbeat for the four-on-the-floor feels.
                (2, _, "house" | "garage") => &[(2, 0.5), (6, 0.46), (10, 0.5), (14, 0.46)],
                (2, _, _) => &[(14, 0.44)],
                _ => &[],
            };
            for &(step, velocity) in steps {
                let mut note = Note::new(bar * 16 + step, velocity);
                note.length = if role == 2 { 2.2 } else { 0.8 };
                pattern.layers[index].notes.push(note);
            }
        }
    }
    let mut slices: Vec<&PadProfile> = pads
        .iter()
        .filter(|p| p.index < 16 && p.role.as_deref() == Some("SLICE") && p.slice.is_some())
        .collect();
    slices.sort_by_key(|p| p.slice);
    let flip = &FLIPS[variation % FLIPS.len()];
    for bar in 0..pattern.bars {
        for beat in 0..4 {
            let seat = (bar % 2) * 4 + beat;
            let (slice, strikes): (usize, &[(usize, f64)]) = if bar % 4 < 2 {
                (seat, &[(0, 4.0)])
            } else {
                flip[seat]
            };
            let Some(pad) = slices.iter().find(|p| p.slice == Some(slice)) else {
                continue;
            };
            let index = add(&mut pattern, pad);
            let gate = pattern.layers[index].gate;
            for (strike, &(offset, steps)) in strikes.iter().enumerate() {
                let mut note = Note::new(
                    bar * 16 + beat * 4 + offset,
                    if strike == 0 { 0.9 } else { 0.74 },
                );
                note.length = (steps / gate).clamp(0.2, 4.0);
                pattern.layers[index].notes.push(note);
            }
        }
    }
    pattern.layers.sort_by_key(|layer| layer.pad);
    for layer in &mut pattern.layers {
        layer.notes.sort_by_key(|note| note.step);
        layer.notes.dedup_by_key(|note| note.step);
    }
    pattern
}

/// Sample motifs lead the phrase. Transient pads share each rhythmic part across bars.
fn instrument_phrase(mut pattern: Pattern, pads: &[PadProfile]) -> Pattern {
    if pads.iter().any(|pad| pad.role.as_deref() == Some("SLICE")) {
        return hook_phrase(pattern, pads);
    }
    let variation = pattern.variation as usize;
    for (role, name) in ["LOW", "SNAP", "TOP"].iter().enumerate() {
        let group: Vec<_> = pads
            .iter()
            .filter(|p| p.index < 16 && p.role.as_deref() == Some(name))
            .collect();
        if group.is_empty() {
            continue;
        }
        for bar in 0..pattern.bars {
            let pad = group[(bar + variation) % group.len()];
            let index = pattern
                .layers
                .iter()
                .position(|layer| layer.pad == pad.index)
                .unwrap_or_else(|| {
                    pattern.layers.push(pad_layer(pad, pattern.bpm));
                    pattern.layers.len() - 1
                });
            pattern.layers[index].notes.extend(phrase_bar(
                &pattern.genre,
                role,
                bar,
                pattern.variation,
                false,
            ));
        }
    }
    let mut samples: Vec<_> = pads
        .iter()
        .filter(|p| p.index < 16 && p.role.as_deref() == Some("CHOP"))
        .collect();
    samples.sort_by(|a, b| {
        a.signature
            .as_ref()
            .map_or(0.0, |s| s.seconds)
            .total_cmp(&b.signature.as_ref().map_or(0.0, |s| s.seconds))
            .then(a.index.cmp(&b.index))
    });
    let motif_count = samples.len().min(2);
    for bar in 0..pattern.bars {
        if motif_count == 0 {
            break;
        }
        let pad = samples[(bar + variation) % motif_count];
        let index = pattern
            .layers
            .iter()
            .position(|layer| layer.pad == pad.index)
            .unwrap_or_else(|| {
                pattern.layers.push(pad_layer(pad, pattern.bpm));
                pattern.layers.len() - 1
            });
        let steps = if bar % 2 == 0 {
            [0, 1, 6, 7, 10]
        } else {
            [2, 3, 8, 9, 14]
        };
        for (seat, step) in steps.into_iter().enumerate() {
            if bar % 4 == 3 && step >= 12 {
                continue;
            }
            let mut note = whole_sample_note(
                &pattern.layers[index],
                pad,
                pattern.bpm,
                bar * 16 + step,
                [0.88, 0.58, 0.78, 0.48, 0.64][seat],
            );
            if seat == 2 && (bar + variation) % 2 == 1 {
                note.repeats = 2;
            }
            pattern.layers[index].notes.push(note);
        }
    }
    for (seat, pad) in samples.iter().skip(motif_count).enumerate() {
        if pattern.layers.len() == MAX_LAYERS {
            break;
        }
        let mut layer = pad_layer(pad, pattern.bpm);
        layer.gain = 0.45;
        for bar in (seat % 2..pattern.bars).step_by(2) {
            let note = whole_sample_note(&layer, pad, pattern.bpm, bar * 16 + 11, 0.68);
            layer.notes.push(note);
        }
        if !layer.notes.is_empty() {
            pattern.layers.push(layer);
        }
    }
    pattern.layers.sort_by_key(|layer| layer.pad);
    for layer in &mut pattern.layers {
        layer.notes.sort_by_key(|note| note.step);
    }
    pattern
}

/// Four-bar call, answer, return and turnaround. Downbeats and backbeats
/// stay fixed; pickups and ghost notes vary around those anchors.
fn phrase_bar(genre: &str, role: usize, bar: usize, variation: u32, pitched: bool) -> Vec<Note> {
    let answer = bar % 2 == 1;
    let turnaround = bar % 4 == 3;
    let variant = variation as usize % 3;
    let base: &[usize] = match (genre, role, answer) {
        ("house", 0, _) => &[0, 4, 8, 12],
        ("dub", 0, false) => &[8],
        ("dub", 0, true) => &[6, 8],
        ("dubstep", 0, false) => &[0, 6, 11],
        ("dubstep", 0, true) => &[0, 3, 10],
        ("hiphop", 0, false) => &[0, 7, 10],
        ("hiphop", 0, true) => &[0, 6, 10, 14],
        ("garage", 0, false) => &[0, 6, 10],
        ("garage", 0, true) => &[0, 7, 10, 14],
        ("jungle", 0, false) => &[0, 2, 10],
        ("jungle", 0, true) => &[0, 2, 10, 11],
        ("footwork", 0, false) => &[0, 3, 6, 10],
        ("footwork", 0, true) => &[0, 3, 8, 11, 14],
        ("dub" | "dubstep", 1, _) => &[8],
        ("jungle", 1, false) => &[4, 7, 9, 12],
        ("jungle", 1, true) => &[4, 7, 9, 14],
        ("footwork", 1, true) => &[4, 11, 12],
        (_, 1, _) => &[4, 12],
        ("house", 2, _) => &[0, 2, 4, 6, 8, 10, 12, 14],
        ("dub", 2, false) => &[0, 2, 6, 8, 10, 14],
        ("dub", 2, true) => &[2, 6, 10, 11, 14],
        ("dubstep", 2, false) => &[2, 6, 10, 14],
        ("dubstep", 2, true) => &[0, 3, 6, 10, 14],
        ("garage", 2, false) => &[2, 3, 6, 10, 11, 14],
        ("garage", 2, true) => &[2, 3, 6, 7, 10, 11, 14],
        ("hiphop", 2, false) => &[0, 2, 4, 6, 7, 8, 10, 12, 14],
        ("hiphop", 2, true) => &[0, 2, 4, 6, 8, 10, 12, 14, 15],
        ("jungle", 2, false) => &[0, 2, 3, 6, 8, 10, 11, 14],
        ("jungle", 2, true) => &[0, 2, 5, 6, 8, 10, 13, 14],
        ("footwork", 2, false) => &[0, 2, 5, 8, 10, 13],
        ("footwork", 2, true) => &[0, 3, 5, 8, 11, 13, 15],
        (_, 2, _) => &[0, 2, 4, 6, 8, 10, 12, 14],
        ("dub", _, _) => &[2, 6, 10, 14],
        ("garage", _, false) => &[0, 3, 10],
        ("garage", _, true) => &[2, 7, 14],
        (_, _, false) => &[0, 6, 10],
        (_, _, true) => &[2, 7, 14],
    };
    let mut notes = Vec::new();
    for (index, &step) in base.iter().enumerate() {
        // The hook leaves the last beat of its turnaround for the drums.
        if turnaround && role == 3 && step >= 12 {
            continue;
        }
        let velocity = match role {
            0 => {
                if step % 4 == 0 {
                    0.97
                } else {
                    0.76
                }
            }
            1 => {
                if step == 11 || (genre == "jungle" && (step == 7 || step == 9)) {
                    0.36
                } else {
                    0.91
                }
            }
            2 => {
                if step % 4 == 2 {
                    0.69
                } else if step % 2 == 1 {
                    0.34
                } else {
                    0.47
                }
            }
            _ => {
                if index == 0 {
                    0.8
                } else {
                    0.58
                }
            }
        };
        let mut note = Note::new(bar * 16 + step, velocity);
        note.length = match role {
            0 => {
                if step % 4 == 0 {
                    1.0
                } else {
                    0.73
                }
            }
            1 => {
                if step == 11 || (genre == "jungle" && (step == 7 || step == 9)) {
                    0.52
                } else {
                    1.0
                }
            }
            2 => {
                if step % 4 == 2 {
                    1.12
                } else {
                    0.64
                }
            }
            _ => {
                if index == 0 {
                    1.25
                } else {
                    0.6
                }
            }
        };
        note.nudge = match (genre, role) {
            ("hiphop", 1) => 0.09,
            ("garage", 1) => 0.03,
            ("hiphop" | "dub", 3) => 0.06,
            (_, 2) if step % 4 == 0 => 0.015 * ((bar + index + variant) % 3) as f64,
            _ => 0.0,
        };
        if pitched {
            note.pitch = match (bar % 4, index) {
                (0 | 2, 1) => 7.0,
                (1 | 3, 1) => -12.0,
                (2, 2) => 12.0,
                _ => 0.0,
            };
        }
        notes.push(note);
    }
    let pickup = match role {
        0 if genre != "house" && answer && variant == 1 => Some(15),
        1 if genre != "dub" && (answer || variant == 2) => Some(if genre == "dubstep" {
            7
        } else if variant == 1 {
            3
        } else {
            11
        }),
        2 if answer || variant == 1 => Some(if turnaround { 15 } else { 7 }),
        _ => None,
    };
    if let Some(step) = pickup {
        if !notes.iter().any(|note| note.step % 16 == step) {
            let mut note = Note::new(bar * 16 + step, if role == 1 { 0.29 } else { 0.4 });
            note.length = 0.5;
            notes.push(note);
        }
    }
    if turnaround && (role == 1 || role == 2) {
        let step = if role == 1 { 14 } else { 15 };
        notes.retain(|note| note.step % 16 != step);
        let mut fill = Note::new(bar * 16 + step, if role == 1 { 0.52 } else { 0.59 });
        fill.repeats = if genre == "footwork" && role == 2 {
            3
        } else {
            2
        };
        fill.length = 0.7;
        notes.push(fill);
    }
    notes
}

#[derive(Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Action {
    SetRecord {
        record: Option<RecordContext>,
    },
    SetTempo {
        bpm: f64,
    },
    SetSwing {
        swing: f64,
    },
    SetBars {
        bars: usize,
    },
    TogglePadStep {
        pad: usize,
        step: usize,
        #[serde(default)]
        profile: Option<PadProfile>,
    },
    ToggleStep {
        layer: usize,
        step: usize,
    },
    Record {
        pad: usize,
        step: usize,
        velocity: f64,
        #[serde(default)]
        pitch: f64,
        #[serde(default)]
        nudge: f64,
    },
    RecordAt {
        pad: usize,
        seconds: f64,
        velocity: f64,
    },
    SetLayer {
        layer: usize,
        #[serde(default)]
        gain: Option<f64>,
        #[serde(default)]
        gate: Option<f64>,
        #[serde(default)]
        muted: Option<bool>,
        #[serde(default)]
        solo: Option<bool>,
        #[serde(default)]
        pad: Option<usize>,
    },
    ClearLayer {
        layer: usize,
    },
    VaryLayer {
        layer: usize,
    },
    AddLayer {
        pad: usize,
    },
}
#[derive(Deserialize)]
pub struct EditInput {
    pub pattern: Pattern,
    pub action: Action,
}

pub fn edit(input: EditInput) -> Pattern {
    let mut pattern = input.pattern;
    if matches!(
        &input.action,
        Action::ToggleStep { .. }
            | Action::TogglePadStep { .. }
            | Action::Record { .. }
            | Action::RecordAt { .. }
            | Action::ClearLayer { .. }
            | Action::AddLayer { .. }
    ) {
        pattern.origin = Origin::Edited;
    }
    pattern.bars = pattern.bars.clamp(1, 4);
    pattern.layers.truncate(MAX_LAYERS);
    if let Action::RecordAt {
        pad,
        seconds,
        velocity,
    } = input.action
    {
        let clock = timeline(pattern.clone());
        let position = finite(seconds, 0.0, 0.0, f64::MAX) % clock.duration_seconds;
        let step = clock
            .step_times
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| {
                let distance = |at: f64| {
                    let d = (position - at).abs();
                    d.min(clock.duration_seconds - d)
                };
                distance(**a).total_cmp(&distance(**b))
            })
            .map(|(step, _)| step)
            .unwrap_or(0);
        return edit(EditInput {
            pattern,
            action: Action::Record {
                pad,
                step,
                velocity,
                pitch: 0.0,
                nudge: 0.0,
            },
        });
    }
    match input.action {
        Action::SetRecord { record } => pattern.record = record.filter(RecordContext::valid),
        Action::VaryLayer { layer } => {
            if layer < pattern.layers.len() {
                pattern.variation = pattern.variation.wrapping_add(1);
                let voice = &pattern.layers[layer];
                let role = role_index(&voice.name);
                let pitched = voice.notes.iter().any(|note| note.pitch != 0.0);
                let mut notes: Vec<_> = (0..pattern.bars)
                    .flat_map(|bar| {
                        phrase_bar(&pattern.genre, role, bar, pattern.variation, pitched)
                    })
                    .collect();
                if let Some(cycle) = pattern
                    .record
                    .as_ref()
                    .and_then(|record| rhythm::cycle(record, voice.pad, pattern.bpm))
                {
                    rhythm::shape(&mut notes, role, pattern.bars, &cycle, voice.offset);
                }
                pattern.layers[layer].notes = notes;
            }
        }
        Action::SetTempo { bpm } => pattern.bpm = finite(bpm, 120.0, 40.0, 220.0),
        Action::SetSwing { swing } => pattern.swing = finite(swing, 0.0, 0.0, 0.6),
        Action::SetBars { bars } => {
            let old = pattern.bars * 16;
            pattern.bars = bars.clamp(1, 4);
            for layer in &mut pattern.layers {
                let notes = layer.notes.clone();
                for shift in (old..pattern.bars * 16).step_by(old) {
                    layer.notes.extend(notes.iter().map(|n| Note {
                        step: n.step + shift,
                        ..n.clone()
                    }));
                }
            }
        }
        Action::TogglePadStep { pad, step, profile } => {
            if pad < 16 {
                let present = pattern
                    .layers
                    .iter()
                    .any(|layer| layer.pad == pad && layer.notes.iter().any(|n| n.step == step));
                if present {
                    for layer in pattern.layers.iter_mut().filter(|layer| layer.pad == pad) {
                        layer.notes.retain(|note| note.step != step);
                    }
                } else {
                    let profile = profile.filter(|p| p.index == pad);
                    if !pattern.layers.iter().any(|layer| layer.pad == pad)
                        && pattern.layers.len() < MAX_LAYERS
                    {
                        let layer = profile
                            .as_ref()
                            .map_or_else(|| empty_layer(pad), |p| pad_layer(p, pattern.bpm));
                        pattern.layers.push(layer);
                    }
                    if let Some(layer) = pattern.layers.iter_mut().find(|layer| layer.pad == pad) {
                        let note = profile.as_ref().map_or_else(
                            || Note::new(step, 0.85),
                            |p| whole_sample_note(layer, p, pattern.bpm, step, 0.85),
                        );
                        layer.notes.push(note);
                    }
                }
            }
        }
        Action::ToggleStep { layer, step } => {
            if let Some(layer) = pattern.layers.get_mut(layer) {
                if let Some(index) = layer.notes.iter().position(|n| n.step == step) {
                    layer.notes.remove(index);
                } else {
                    layer.notes.push(Note::new(step, 0.85));
                }
            }
        }
        Action::Record {
            pad,
            step,
            velocity,
            pitch,
            nudge,
        } => {
            if !pattern.layers.iter().any(|layer| layer.pad == pad)
                && pattern.layers.len() < MAX_LAYERS
                && pad < 16
            {
                pattern.layers.push(empty_layer(pad));
            }
            if let Some(layer) = pattern.layers.iter_mut().find(|layer| layer.pad == pad) {
                layer.notes.retain(|n| n.step != step);
                let mut note = Note::new(step, finite(velocity, 0.8, 0.01, 1.0));
                note.pitch = finite(pitch, 0.0, -24.0, 24.0);
                note.nudge = finite(nudge, 0.0, -0.48, 0.48);
                layer.notes.push(note);
            }
        }
        Action::SetLayer {
            layer,
            gain,
            gate,
            muted,
            solo,
            pad,
        } => {
            if let Some(layer) = pattern.layers.get_mut(layer) {
                if let Some(value) = gain {
                    layer.gain = finite(value, 0.8, 0.0, 1.0);
                }
                if let Some(value) = gate {
                    layer.gate = finite(value, 1.0, 0.15, 8.0);
                }
                if let Some(value) = muted {
                    layer.muted = value;
                }
                if let Some(value) = solo {
                    layer.solo = value;
                }
                if let Some(value) = pad {
                    layer.pad = value.min(15);
                    layer.offset = 0.0;
                }
            }
        }
        Action::ClearLayer { layer } => {
            if let Some(layer) = pattern.layers.get_mut(layer) {
                layer.notes.clear();
            }
        }
        Action::AddLayer { pad } => {
            if pattern.layers.len() < MAX_LAYERS && pad < 16 {
                pattern.layers.push(empty_layer(pad));
            }
        }
        Action::RecordAt { .. } => unreachable!(),
    }
    let steps = pattern.bars * STEPS_PER_BAR;
    for layer in &mut pattern.layers {
        layer.notes.retain(|note| note.step < steps);
        layer.notes.sort_by_key(|note| note.step);
        layer.notes.dedup_by_key(|note| note.step);
        layer.notes.truncate(steps);
    }
    pattern
}
fn empty_layer(pad: usize) -> Layer {
    Layer {
        pad,
        name: format!("PAD {:02}", pad + 1),
        gain: 0.8,
        gate: 1.0,
        offset: 0.0,
        muted: false,
        solo: false,
        notes: Vec::new(),
        hook: None,
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hit {
    pub layer: usize,
    pub pad: usize,
    pub step: usize,
    pub at: f64,
    pub duration: f64,
    pub velocity: f64,
    pub gain: f64,
    pub offset: f64,
    #[serde(default = "one")]
    pub rate: f64,
    /// Plays the pad's region from this source instead of the pad's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<crate::beatmaker::stems::Source>,
    /// Level sent to the reverb, 0 to 1.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub send: f64,
}

fn is_zero(value: &f64) -> bool {
    *value == 0.0
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Timeline {
    pub step_seconds: f64,
    pub duration_seconds: f64,
    pub step_times: Vec<f64>,
    pub hits: Vec<Hit>,
    pub auditions: Vec<Hit>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub turn_cycles: Vec<TurnCycle>,
}

/// The live scheduler and saved session use identical note times and gates.
pub fn timeline(pattern: Pattern) -> Timeline {
    let step_seconds = 60.0 / finite(pattern.bpm, 120.0, 40.0, 220.0) / 4.0;
    let steps = pattern.bars.clamp(1, 4) * STEPS_PER_BAR;
    let swing = finite(pattern.swing, 0.0, 0.0, 0.6);
    let at = |step: usize| (step as f64 + if step % 2 == 1 { swing } else { 0.0 }) * step_seconds;
    let duration_seconds = steps as f64 * step_seconds;
    let solo = pattern
        .layers
        .iter()
        .take(MAX_LAYERS)
        .any(|layer| layer.solo);
    let mut hits = Vec::new();
    let mut auditions = Vec::new();
    for (index, layer) in pattern.layers.iter().take(MAX_LAYERS).enumerate() {
        if layer.pad >= 16 {
            continue;
        }
        // Pads audition the same crop and level that overdub will record,
        // including when the layer is muted or has no notes yet.
        auditions.push(Hit {
            layer: index,
            pad: layer.pad,
            step: 0,
            at: 0.0,
            duration: finite(layer.gate, 1.0, 0.15, 8.0) * step_seconds,
            velocity: 1.0,
            gain: finite(layer.gain, 0.8, 0.0, 1.0),
            offset: finite(layer.offset, 0.0, 0.0, 0.99),
            rate: 1.0,
            source: None,
            send: 0.0,
        });
        let mut notes: Vec<_> = layer
            .notes
            .iter()
            .filter(|note| note.step < steps)
            .collect();
        notes.sort_by_key(|note| note.step);
        notes.dedup_by_key(|note| note.step);
        for (i, note) in notes.iter().enumerate() {
            let start = (at(note.step) + finite(note.nudge, 0.0, -0.48, 0.48) * step_seconds)
                .clamp(0.0, duration_seconds - 0.001);
            let end = notes
                .get(i + 1)
                .map(|next| {
                    (at(next.step) + finite(next.nudge, 0.0, -0.48, 0.48) * step_seconds)
                        .max(start + 0.001)
                })
                .unwrap_or(duration_seconds);
            let repeats = note.repeats.clamp(1, 4);
            let interval = ((end - start).min(step_seconds) / repeats as f64).max(0.001);
            for repeat in 0..repeats {
                let repeat_start = start + repeat as f64 * interval;
                hits.push(Hit {
                    layer: index,
                    pad: layer.pad,
                    step: note.step,
                    at: repeat_start,
                    duration: (finite(layer.gate, 1.0, 0.15, 8.0)
                        * finite(note.length, 1.0, 0.2, 4.0)
                        * step_seconds)
                        .min(if repeats > 1 {
                            interval * 0.92
                        } else {
                            end - start
                        })
                        .min(duration_seconds - repeat_start),
                    velocity: finite(note.velocity, 0.8, 0.01, 1.0)
                        * if repeats > 1 {
                            0.72 + 0.28 * repeat as f64 / (repeats - 1) as f64
                        } else {
                            1.0
                        },
                    gain: finite(layer.gain, 0.8, 0.0, 1.0),
                    offset: finite(layer.offset, 0.0, 0.0, 0.99),
                    rate: 2.0_f64.powf(finite(note.pitch, 0.0, -12.0, 12.0) / 12.0),
                    source: None,
                    send: 0.0,
                });
            }
        }
    }
    // Alternate pads share headroom. Muting keeps the authored balance stable.
    let mut edges: Vec<_> = hits
        .iter()
        .flat_map(|hit| [(hit.at, hit.gain), (hit.at + hit.duration, -hit.gain)])
        .collect();
    edges.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let (mut sum, mut peak) = (0.0_f64, 1.0_f64);
    for (_, gain) in edges {
        sum += gain;
        peak = peak.max(sum);
    }
    let headroom = 0.85 / peak;
    for hit in hits.iter_mut().chain(auditions.iter_mut()) {
        hit.gain *= headroom;
    }
    hits.retain(|hit| {
        let layer = &pattern.layers[hit.layer];
        !layer.muted && (!solo || layer.solo)
    });
    hits.sort_by(|a, b| a.at.total_cmp(&b.at).then(a.layer.cmp(&b.layer)));
    Timeline {
        step_seconds,
        duration_seconds,
        step_times: (0..steps).map(at).collect(),
        hits,
        auditions,
        turn_cycles: pattern.record.as_ref().map_or_else(Vec::new, |record| {
            pattern
                .layers
                .iter()
                .take(MAX_LAYERS)
                .filter_map(|layer| rhythm::cycle(record, layer.pad, pattern.bpm))
                .collect()
        }),
    }
}
