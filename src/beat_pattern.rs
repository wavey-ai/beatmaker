//! Bounded sample-pattern generation and editing for the beatmaker.
use serde::{Deserialize, Serialize};
use std::f64::consts::PI;

const MAX_LAYERS: usize = 8;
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
    let low_alpha = 1.0 - (-2.0 * PI * 180.0 / sample_rate).exp();
    let high_alpha = 1.0 - (-2.0 * PI * 2200.0 / sample_rate).exp();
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
            low_pass += low_alpha * (value - low_pass);
            high_pass += high_alpha * (value - high_pass);
            low += low_pass * low_pass;
            mid += (high_pass - low_pass).powi(2);
            high += (value - high_pass).powi(2);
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
    pub index: usize,
    pub profile: SourceProfile,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Note {
    pub step: usize,
    pub velocity: f64,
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
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GenerateInput {
    pub genre: String,
    pub bpm: f64,
    pub pads: Vec<PadProfile>,
    #[serde(default)]
    pub variation: u32,
}

fn finite(value: f64, fallback: f64, low: f64, high: f64) -> f64 {
    if value.is_finite() {
        value.clamp(low, high)
    } else {
        fallback
    }
}

pub fn generate(input: GenerateInput) -> Pattern {
    let genre = match input.genre.as_str() {
        "house" | "dub" | "dubstep" | "jungle" | "footwork" => input.genre,
        _ => "house".into(),
    };
    let mut pattern = Pattern {
        schema_version: 1,
        genre: genre.clone(),
        bpm: finite(input.bpm, 120.0, 40.0, 220.0),
        bars: 2,
        swing: match genre.as_str() {
            "house" => 0.12,
            "jungle" => 0.08,
            "dub" => 0.16,
            _ => 0.0,
        },
        variation: input.variation,
        layers: Vec::new(),
    };
    let mut used = Vec::new();
    for (role, name) in ["LOW", "SNAP", "TOP", "TEXTURE"].iter().enumerate() {
        let rank = |pad: &PadProfile| {
            let p = &pad.profile;
            match role {
                0 => p.low * 0.8 + p.transient * 0.2,
                1 => p.mid * 0.55 + p.transient * 0.45,
                2 => p.high * 0.8 + p.transient * 0.2,
                _ => p.mid * 0.4 + (1.0 - p.transient) * 0.6,
            }
        };
        let Some(pad) = input
            .pads
            .iter()
            .filter(|pad| pad.index < 16 && !used.contains(&pad.index))
            .max_by(|a, b| rank(a).total_cmp(&rank(b)))
        else {
            break;
        };
        used.push(pad.index);
        let base: &[usize] = match (genre.as_str(), role) {
            ("house", 0) => &[0, 4, 8, 12],
            ("house", 1) => &[4, 12],
            ("house", 2) => &[2, 6, 10, 14],
            ("house", _) => &[7, 15],
            ("dub", 0) => &[8],
            ("dub", 1) => &[8],
            ("dub", 2) => &[0, 2, 4, 6, 8, 10, 12, 14],
            ("dub", _) => &[2, 6, 10, 14],
            ("dubstep", 0) => &[0, 6, 11],
            ("dubstep", 1) => &[8],
            ("dubstep", 2) => &[0, 2, 4, 6, 8, 10, 12, 14],
            ("dubstep", _) => &[7, 15],
            ("jungle", 0) => &[0, 6, 10],
            ("jungle", 1) => &[4, 12],
            ("jungle", 2) => &[0, 2, 3, 6, 8, 10, 11, 14],
            ("jungle", _) => &[7, 9, 15],
            ("footwork", 0) => &[0, 3, 6, 10, 14],
            ("footwork", 1) => &[4, 11, 12],
            ("footwork", 2) => &[0, 2, 5, 8, 10, 13, 15],
            _ => &[3, 7, 14],
        };
        let mut notes = Vec::new();
        for bar in 0..pattern.bars {
            for &step in base {
                let accent = match role {
                    0 => {
                        if step % 4 == 0 {
                            0.96
                        } else {
                            0.78
                        }
                    }
                    1 => 0.9,
                    2 => {
                        if step % 4 == 2 {
                            0.7
                        } else {
                            0.46
                        }
                    }
                    _ => 0.48,
                };
                notes.push(Note {
                    step: bar * 16 + step,
                    velocity: accent,
                });
            }
            if bar == 1 && input.variation % 3 != 0 {
                let step = match role {
                    0 => 15,
                    1 => {
                        if genre == "jungle" {
                            14
                        } else {
                            11
                        }
                    }
                    2 => 15,
                    _ => 13,
                };
                if !notes.iter().any(|note| note.step == 16 + step) {
                    notes.push(Note {
                        step: 16 + step,
                        velocity: if role == 1 { 0.36 } else { 0.55 },
                    });
                }
            }
            if bar == 1 && input.variation % 3 == 2 && role >= 2 {
                notes.retain(|note| note.step != 16 + base[0]);
            }
        }
        notes.sort_by_key(|note| note.step);
        pattern.layers.push(Layer {
            pad: pad.index,
            name: (*name).into(),
            gain: [0.9, 0.8, 0.55, 0.45][role],
            gate: [1.7, 1.25, 0.55, 1.0][role],
            offset: finite(pad.profile.onset_ratio, 0.0, 0.0, 0.9),
            muted: false,
            solo: false,
            notes,
        });
    }
    pattern
}

#[derive(Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Action {
    SetTempo {
        bpm: f64,
    },
    SetSwing {
        swing: f64,
    },
    SetBars {
        bars: usize,
    },
    ToggleStep {
        layer: usize,
        step: usize,
    },
    Record {
        pad: usize,
        step: usize,
        velocity: f64,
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
            },
        });
    }
    match input.action {
        Action::VaryLayer { layer } => {
            if layer < pattern.layers.len() {
                pattern.variation = pattern.variation.wrapping_add(1);
                let generated = generate(GenerateInput {
                    genre: pattern.genre.clone(),
                    bpm: pattern.bpm,
                    variation: pattern.variation,
                    pads: (0..4)
                        .map(|index| PadProfile {
                            index,
                            profile: SourceProfile::default(),
                        })
                        .collect(),
                });
                let generated = edit(EditInput {
                    pattern: generated,
                    action: Action::SetBars { bars: pattern.bars },
                });
                pattern.layers[layer].notes = generated.layers[layer.min(3)].notes.clone();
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
                        velocity: n.velocity,
                    }));
                }
            }
        }
        Action::ToggleStep { layer, step } => {
            if let Some(layer) = pattern.layers.get_mut(layer) {
                if let Some(index) = layer.notes.iter().position(|n| n.step == step) {
                    layer.notes.remove(index);
                } else {
                    layer.notes.push(Note {
                        step,
                        velocity: 0.85,
                    });
                }
            }
        }
        Action::Record {
            pad,
            step,
            velocity,
        } => {
            if !pattern.layers.iter().any(|layer| layer.pad == pad)
                && pattern.layers.len() < MAX_LAYERS
                && pad < 16
            {
                pattern.layers.push(empty_layer(pad));
            }
            if let Some(layer) = pattern.layers.iter_mut().find(|layer| layer.pad == pad) {
                layer.notes.retain(|n| n.step != step);
                layer.notes.push(Note {
                    step,
                    velocity: finite(velocity, 0.8, 0.01, 1.0),
                });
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
    }
}

#[derive(Serialize)]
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
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Timeline {
    pub step_seconds: f64,
    pub duration_seconds: f64,
    pub step_times: Vec<f64>,
    pub hits: Vec<Hit>,
    pub auditions: Vec<Hit>,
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
    // Leave summing headroom for full-scale samples. Muting or soloing must
    // not change the remaining layers' levels.
    let gain_sum: f64 = pattern
        .layers
        .iter()
        .take(MAX_LAYERS)
        .map(|layer| finite(layer.gain, 0.8, 0.0, 1.0))
        .sum();
    let headroom = 0.85 / gain_sum.max(1.0);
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
            gain: finite(layer.gain, 0.8, 0.0, 1.0) * headroom,
            offset: finite(layer.offset, 0.0, 0.0, 0.99),
        });
        if layer.muted || (solo && !layer.solo) {
            continue;
        }
        let mut notes: Vec<_> = layer
            .notes
            .iter()
            .filter(|note| note.step < steps)
            .collect();
        notes.sort_by_key(|note| note.step);
        notes.dedup_by_key(|note| note.step);
        for (i, note) in notes.iter().enumerate() {
            let start = at(note.step);
            let end = notes
                .get(i + 1)
                .map(|next| at(next.step))
                .unwrap_or(duration_seconds);
            hits.push(Hit {
                layer: index,
                pad: layer.pad,
                step: note.step,
                at: start,
                duration: (finite(layer.gate, 1.0, 0.15, 8.0) * step_seconds).min(end - start),
                velocity: finite(note.velocity, 0.8, 0.01, 1.0),
                gain: finite(layer.gain, 0.8, 0.0, 1.0) * headroom,
                offset: finite(layer.offset, 0.0, 0.0, 0.99),
            });
        }
    }
    hits.sort_by(|a, b| a.at.total_cmp(&b.at).then(a.layer.cmp(&b.layer)));
    Timeline {
        step_seconds,
        duration_seconds,
        step_times: (0..steps).map(at).collect(),
        hits,
        auditions,
    }
}
