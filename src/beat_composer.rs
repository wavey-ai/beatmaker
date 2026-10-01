//! Sample signatures and a bounded, model-independent composition exchange.
use crate::beat_pattern::{self, Layer, Note, Origin, PadProfile, Pattern, SourceProfile};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const PROTOCOL: &str = "bitneedle.beat-programme";
const ROLES: [&str; 4] = ["LOW", "SNAP", "TOP", "TEXTURE"];
const GENRES: [&str; 7] = [
    "house", "dub", "dubstep", "jungle", "footwork", "hiphop", "garage",
];
fn one() -> f64 {
    1.0
}
fn one_usize() -> usize {
    1
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TempoInput {
    pub bpm: f64,
    pub confidence: f64,
    #[serde(default)]
    pub fallback: bool,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TempoChoice {
    pub detected_bpm: f64,
    pub bpm: f64,
    pub multiplier: f64,
    pub confidence: f64,
    pub reason: String,
}

/// Auto chooses a useful beat-count octave. Manual tempo remains 40–220.
pub fn tempo_choice(input: TempoInput) -> TempoChoice {
    let valid = input.bpm.is_finite() && (40.0..=220.0).contains(&input.bpm);
    let uncertain =
        input.fallback || !valid || !input.confidence.is_finite() || input.confidence < 0.2;
    let detected = if valid { input.bpm } else { 120.0 };
    let (bpm, multiplier, reason) = if uncertain {
        (120.0, 1.0, "fallback")
    } else if detected < 85.0 {
        let multiplier = if detected < 42.5 { 4.0 } else { 2.0 };
        (detected * multiplier, multiplier, "doubleTime")
    } else if detected > 185.0 {
        (detected / 2.0, 0.5, "halfTime")
    } else {
        (detected, 1.0, "detected")
    };
    TempoChoice {
        detected_bpm: detected,
        bpm: (bpm * 2.0).round() / 2.0,
        multiplier,
        confidence: if uncertain {
            0.0
        } else {
            input.confidence.clamp(0.0, 1.0)
        },
        reason: reason.into(),
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SampleVoice {
    pub role: String,
    pub offset: f64,
    pub body_seconds: f64,
    pub profile: SourceProfile,
    pub pitch_hz: f64,
    pub pitch_confidence: f64,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SampleSignature {
    pub fingerprint: String,
    pub seconds: f64,
    pub rms: f64,
    pub peak: f64,
    pub profile: SourceProfile,
    pub envelope: Vec<f64>,
    pub onsets: Vec<f64>,
    pub voices: Vec<SampleVoice>,
}
fn hash(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}
fn pitch(samples: &[f32], sample_rate: f64) -> (f64, f64) {
    let stride = (sample_rate / 8000.0).floor().max(1.0) as usize;
    let rate = sample_rate / stride as f64;
    let signal: Vec<f64> = samples
        .iter()
        .step_by(stride)
        .take((rate * 0.16) as usize)
        .map(|v| f64::from(*v))
        .collect();
    if signal.len() < (rate * 0.06) as usize {
        return (0.0, 0.0);
    }
    let mean = signal.iter().sum::<f64>() / signal.len() as f64;
    let signal: Vec<_> = signal.iter().map(|value| value - mean).collect();
    let mut best = (0.0, 0.0);
    for lag in ((rate / 600.0) as usize).max(2)..((rate / 55.0) as usize).min(signal.len() / 2) {
        let (mut cross, mut left, mut right) = (0.0, 0.0, 0.0);
        for index in 0..signal.len() - lag {
            cross += signal[index] * signal[index + lag];
            left += signal[index].powi(2);
            right += signal[index + lag].powi(2);
        }
        let score = cross / (left * right).sqrt().max(1e-12);
        if score > best.1 {
            best = (rate / lag as f64, score);
        }
    }
    if best.1 < 0.7 {
        (0.0, best.1.max(0.0))
    } else {
        best
    }
}

/// Analyse each candidate attack inside the existing pad; do not move its
/// record region. Each role gets a crop that stops before the next attack.
pub fn signature(samples: &[f32], sample_rate: f64) -> Result<SampleSignature, String> {
    if !sample_rate.is_finite()
        || !(8000.0..=192000.0).contains(&sample_rate)
        || samples.len() < 64
        || samples.len() > (sample_rate * 10.0) as usize
        || samples.iter().any(|sample| !sample.is_finite())
    {
        return Err("Invalid sample signature input.".into());
    }
    let seconds = samples.len() as f64 / sample_rate;
    let hop = (sample_rate * 0.005).round().max(1.0) as usize;
    let envelope: Vec<f64> = samples
        .chunks(hop)
        .map(|block| {
            (block.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / block.len() as f64).sqrt()
        })
        .collect();
    let mut attacks = vec![(0_usize, envelope[0])];
    for index in 1..envelope.len().saturating_sub(1) {
        let rise = (envelope[index] - envelope[index - 1]).max(0.0);
        if rise > 0.002 && envelope[index] >= envelope[index + 1] * 0.7 {
            attacks.push((index * hop, rise));
        }
    }
    attacks.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut onsets = Vec::<usize>::new();
    for (frame, _) in attacks {
        if samples.len() - frame < (sample_rate * 0.025) as usize {
            continue;
        }
        if onsets
            .iter()
            .all(|previous| previous.abs_diff(frame) > (sample_rate * 0.07) as usize)
        {
            onsets.push(frame);
            if onsets.len() == 12 {
                break;
            }
        }
    }
    if onsets.is_empty() {
        onsets.push(0);
    }
    onsets.sort_unstable();
    let candidates: Vec<_> = onsets
        .iter()
        .map(|frame| {
            let from = frame.saturating_sub((sample_rate * 0.003) as usize);
            let to = (from + (sample_rate * 0.12) as usize).min(samples.len());
            let profile = beat_pattern::source_profile(&samples[from..to], sample_rate);
            let level = samples[from..to]
                .iter()
                .map(|v| f64::from(*v).powi(2))
                .sum::<f64>()
                / (to - from).max(1) as f64;
            (from, profile, level.sqrt())
        })
        .collect();
    let max_level = candidates.iter().map(|c| c.2).fold(1e-8, f64::max);
    let mut voices = Vec::new();
    for (role, name) in ROLES.iter().enumerate() {
        let rank = |candidate: &(usize, SourceProfile, f64)| {
            let p = &candidate.1;
            let colour = match role {
                0 => p.low * 0.8 + p.transient * 0.2,
                1 => p.mid * 0.65 + p.transient * 0.35,
                2 => p.high * 0.85 + p.transient * 0.15,
                _ => p.mid * 0.6 + (1.0 - p.transient) * 0.4,
            };
            colour * (candidate.2 / max_level).sqrt()
        };
        let best = candidates
            .iter()
            .max_by(|a, b| rank(a).total_cmp(&rank(b)))
            .unwrap();
        let next = onsets
            .iter()
            .copied()
            .find(|frame| *frame > best.0 + (sample_rate * 0.025) as usize)
            .unwrap_or(samples.len());
        let available = (next - best.0) as f64 / sample_rate;
        let body = [0.23_f64, 0.155, 0.065, 0.42][role]
            .min(available)
            .max(0.025);
        let to = (best.0 + (body * sample_rate) as usize).min(samples.len());
        let (pitch_hz, pitch_confidence) = if role == 3 {
            pitch(&samples[best.0..to], sample_rate)
        } else {
            (0.0, 0.0)
        };
        voices.push(SampleVoice {
            role: (*name).into(),
            offset: best.0 as f64 / samples.len() as f64,
            body_seconds: body,
            profile: best.1.clone(),
            pitch_hz,
            pitch_confidence,
        });
    }
    let mut bins = [0.0_f64; 16];
    let mut peak = 0.0_f64;
    let mut energy = 0.0;
    let mut bytes = Vec::with_capacity(samples.len() * 2);
    for (index, value) in samples.iter().enumerate() {
        let value = f64::from(*value);
        peak = peak.max(value.abs());
        energy += value * value;
        bins[(index * 16 / samples.len()).min(15)] += value * value;
        bytes.extend_from_slice(&((value.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes());
    }
    let norm = bins.iter().copied().fold(1e-12, f64::max);
    Ok(SampleSignature {
        fingerprint: hash(&bytes),
        seconds,
        rms: (energy / samples.len() as f64).sqrt(),
        peak,
        profile: beat_pattern::source_profile(samples, sample_rate),
        envelope: bins.iter().map(|value| (value / norm).sqrt()).collect(),
        onsets: onsets
            .iter()
            .map(|frame| *frame as f64 / samples.len() as f64)
            .collect(),
        voices,
    })
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ComposerPad {
    pub index: usize,
    pub start_frame: usize,
    pub frame_count: usize,
    pub rate: f64,
    pub signature: SampleSignature,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Target {
    pub bpm: f64,
    pub genre: String,
    pub bars: usize,
    pub seconds: f64,
    pub variation: u32,
    pub intention: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub record: Option<crate::beatmaker::rhythm::RecordContext>,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RequestInput {
    pub pads: Vec<ComposerPad>,
    pub target: Target,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReelEntry {
    pub pad: usize,
    pub at: f64,
    pub duration: f64,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ComposerRequest {
    pub protocol: String,
    pub version: u32,
    pub kit_id: String,
    pub request_id: String,
    pub target: Target,
    pub pads: Vec<ComposerPad>,
    pub audition_reel: Vec<ReelEntry>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Packet {
    pub request: ComposerRequest,
    pub prompt: String,
}

fn validate_target(target: &Target) -> Result<(), String> {
    if !target.bpm.is_finite()
        || !(40.0..=220.0).contains(&target.bpm)
        || !GENRES.contains(&target.genre.as_str())
        || ![1, 2, 4].contains(&target.bars)
        || !target.seconds.is_finite()
        || !(5.0..=60.0).contains(&target.seconds)
        || target.intention.chars().count() > 400
        || target.record.as_ref().is_some_and(|record| !record.valid())
    {
        return Err("Invalid composition target.".into());
    }
    Ok(())
}
pub fn request(input: RequestInput) -> Result<Packet, String> {
    validate_target(&input.target)?;
    if input.pads.is_empty() || input.pads.len() > 16 {
        return Err("A composition needs one to 16 pads.".into());
    }
    let mut seen = Vec::new();
    for pad in &input.pads {
        if pad.index >= 16
            || seen.contains(&pad.index)
            || pad.frame_count == 0
            || !pad.rate.is_finite()
            || !(0.1..=8.0).contains(&pad.rate)
            || !pad.signature.seconds.is_finite()
            || !(0.02..=600.0).contains(&pad.signature.seconds)
            || pad.signature.fingerprint.len() != 64
            || pad.signature.voices.len() != 4
        {
            return Err("Invalid composition kit.".into());
        }
        seen.push(pad.index);
    }
    let kit_id = hash(&serde_json::to_vec(&input.pads).map_err(|e| e.to_string())?);
    let request_id =
        hash(&serde_json::to_vec(&(&kit_id, &input.target)).map_err(|e| e.to_string())?);
    let mut at = 0.25;
    let audition_reel = input
        .pads
        .iter()
        .map(|pad| {
            let duration = (pad.signature.seconds / pad.rate).min(2.0);
            let entry = ReelEntry {
                pad: pad.index,
                at,
                duration,
            };
            at += duration + 0.25;
            entry
        })
        .collect();
    let request = ComposerRequest {
        protocol: PROTOCOL.into(),
        version: 1,
        kit_id,
        request_id,
        target: input.target,
        pads: input.pads,
        audition_reel,
    };
    let example = serde_json::json!({
        "protocol": PROTOCOL, "version": 1, "kitId": request.kit_id, "requestId": request.request_id,
        "bpm": request.target.bpm, "genre": request.target.genre, "bars": request.target.bars, "swing": 0.16,
        "layers": [{ "pad": request.pads[0].index, "name": "LOW", "gain": 0.9, "gate": 1.4, "offset": 0.0,
            "notes": [{"step": 0, "velocity": 0.95, "length": 1.0, "nudge": 0.0, "repeats": 1, "pitch": 0.0}] }]
    });
    let prompt = format!(
        "Compose a playable MPC sample programme. Return ONLY one JSON object in the response shape below.\n\
        Use the supplied kit; do not invent sounds, links, code, or pad numbers. Signatures describe audio but do not let you hear it. \
        If the optional kit-audition.wav is attached and you can listen, use auditionReel timestamps to identify pads. Otherwise compose from the descriptors and do not claim to have listened.\n\
        Keep kitId, requestId, bpm, genre and bars exactly as requested. The clock is 4/4, 16 steps per bar, zero-based steps across the whole phrase. \
        Compose with the full pad bank. Lead with a recurring vocal or musical chop phrase, supported by transient hits and an answering sample. Use the genre for rhythmic feel. LOW, SNAP and TOP describe sounds; they are not required lanes or a limit on pad choices. Repeat the same pad on adjacent steps for double hits and stutters; return to recognizable motifs. Distribute contrasting pads across the phrase and leave gaps. \
        Leave space. Do not put a roll on every hit. A four-bar phrase should develop through call, answer, return and turnaround. Respect the requested intention and cadence.\n\
        Sample duration is independent of record revolutions. Compose varied short transient instrument hits, then leave space for complementary vocal or musical sample layers. Do not force samples into a 1.33-second loop. Only explicitly supplied target.record describes locked-groove performance. \
        Select offsets from each pad's voices (LOW, SNAP, TOP, TEXTURE). offset is a fraction of that pad, never seconds. \
        gate is in sixteenth notes; choose it from voice.bodySeconds / pad.rate / (15 / bpm). Use short gates for drums. \
        Notes: step is an integer; velocity 0.01..1; length is a 0.2..4 gate multiplier; nudge is -0.2..0.2 sixteenth notes; \
        repeats is 1..4 equal strikes within one step; pitch is -12..12 semitones by resampling, not time-stretch. \
        Keep drum pitch at zero. Use pitched motifs only on a confident tonal TEXTURE voice; prefer root, fifth and octave. \
        When target.record is present, sourceBpm/cutRpm describes source beats per revolution. Each pad's playback revolution lasts 60/rpm seconds. \
        Use these cycles and the needle rung for hat accents and chop answers. Preserve the requested musical clock and drum anchors; one revolution is not one bar. \
        swing is 0..0.6 of a sixteenth note, applied to odd steps before nudge. \
        Maximum sixteen layers, 256 authored notes, four expanded strikes per step on average; no duplicate step in a layer. \
        Allowed layer names: LOW, SNAP, TOP, TEXTURE, PERC, CHOP, BASS. gain is 0..1; gate 0.15..8; offset 0..0.98. \
        Omit no required fields and add no extra fields. length, nudge, repeats and pitch may be omitted for defaults 1, 0, 1, 0. \
        The player loops this phrase for the short, preserving your notes and articulation. \
        The response below demonstrates syntax only; replace its single hit with your complete composition.\n\nREQUEST\n{}\n\nRESPONSE SHAPE\n{}",
        serde_json::to_string_pretty(&request).map_err(|e| e.to_string())?,
        serde_json::to_string_pretty(&example).map_err(|e| e.to_string())?,
    );
    Ok(Packet { request, prompt })
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProgrammeNote {
    pub step: usize,
    pub velocity: f64,
    #[serde(default = "one")]
    pub length: f64,
    #[serde(default)]
    pub nudge: f64,
    #[serde(default = "one_usize")]
    pub repeats: usize,
    #[serde(default)]
    pub pitch: f64,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProgrammeLayer {
    pub pad: usize,
    pub name: String,
    pub gain: f64,
    pub gate: f64,
    pub offset: f64,
    pub notes: Vec<ProgrammeNote>,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Programme {
    pub protocol: String,
    pub version: u32,
    pub kit_id: String,
    pub request_id: String,
    pub bpm: f64,
    pub genre: String,
    pub bars: usize,
    pub swing: f64,
    pub layers: Vec<ProgrammeLayer>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ImportInput {
    pub request: ComposerRequest,
    pub reply: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExportInput {
    pub request: ComposerRequest,
    pub pattern: Pattern,
}
fn in_range(value: f64, low: f64, high: f64) -> bool {
    value.is_finite() && (low..=high).contains(&value)
}
pub fn import(input: ImportInput) -> Result<Pattern, String> {
    if input.reply.len() > 65536 {
        return Err("The programme is larger than 64 KB.".into());
    }
    let expected = request(RequestInput {
        pads: input.request.pads.clone(),
        target: input.request.target.clone(),
    })?
    .request;
    if input.request.protocol != PROTOCOL
        || input.request.version != 1
        || input.request.kit_id != expected.kit_id
        || input.request.request_id != expected.request_id
    {
        return Err("This request has changed. Copy a new composition request.".into());
    }
    let raw = input.reply.trim();
    let raw = raw
        .strip_prefix("\x60\x60\x60json")
        .or_else(|| raw.strip_prefix("\x60\x60\x60"))
        .map_or(raw, |body| {
            body.trim()
                .strip_suffix("\x60\x60\x60")
                .unwrap_or(body)
                .trim()
        });
    let programme: Programme =
        serde_json::from_str(raw).map_err(|error| format!("Invalid programme JSON: {error}"))?;
    if programme.protocol != PROTOCOL || programme.version != 1 {
        return Err("Unsupported programme version.".into());
    }
    if programme.kit_id != expected.kit_id || programme.request_id != expected.request_id {
        return Err("This programme belongs to a different kit or request.".into());
    }
    if programme.bpm != expected.target.bpm
        || programme.genre != expected.target.genre
        || programme.bars != expected.target.bars
    {
        return Err("Keep the requested BPM, feel and bar count.".into());
    }
    if !in_range(programme.swing, 0.0, 0.6)
        || programme.layers.is_empty()
        || programme.layers.len() > 16
    {
        return Err("Use one to sixteen layers and swing between zero and 0.6.".into());
    }
    let steps = programme.bars * 16;
    let (mut count, mut expanded) = (0, 0);
    let mut layers = Vec::new();
    for layer in programme.layers {
        let pad = expected
            .pads
            .iter()
            .find(|pad| pad.index == layer.pad)
            .ok_or("The programme references an empty pad.")?;
        if !["LOW", "SNAP", "TOP", "TEXTURE", "PERC", "CHOP", "BASS"].contains(&layer.name.as_str())
            || !in_range(layer.gain, 0.0, 1.0)
            || !in_range(layer.gate, 0.15, 8.0)
            || !in_range(layer.offset, 0.0, 0.98)
            || pad.signature.seconds * (1.0 - layer.offset) / pad.rate < 0.005
        {
            return Err("Invalid layer role, gain, gate or source offset.".into());
        }
        let mut seen = Vec::new();
        let mut notes = Vec::new();
        for note in layer.notes {
            if note.step >= steps
                || seen.contains(&note.step)
                || !in_range(note.velocity, 0.01, 1.0)
                || !in_range(note.length, 0.2, 4.0)
                || !in_range(note.nudge, -0.2, 0.2)
                || !(1..=4).contains(&note.repeats)
                || !in_range(note.pitch, -12.0, 12.0)
            {
                return Err(format!(
                    "Invalid or duplicate note on pad {}, step {}.",
                    layer.pad + 1,
                    note.step
                ));
            }
            seen.push(note.step);
            count += 1;
            expanded += note.repeats;
            notes.push(Note {
                step: note.step,
                velocity: note.velocity,
                length: note.length,
                nudge: note.nudge,
                repeats: note.repeats,
                pitch: note.pitch,
            });
        }
        notes.sort_by_key(|note| note.step);
        layers.push(Layer {
            pad: layer.pad,
            name: layer.name,
            gain: layer.gain,
            gate: layer.gate,
            offset: layer.offset,
            muted: false,
            solo: false,
            notes,
            hook: None,
        });
    }
    if count == 0 || count > 256 || expanded > steps * 4 {
        return Err(
            "Use one to 256 notes and no more than four strikes per step on average.".into(),
        );
    }
    Ok(Pattern {
        schema_version: 2,
        genre: programme.genre,
        bpm: programme.bpm,
        bars: programme.bars,
        swing: programme.swing,
        variation: expected.target.variation,
        layers,
        origin: Origin::Model,
        record: expected.target.record,
    })
}

/// Export the current native phrase as a valid response for round-trip tests.
pub fn programme(request: &ComposerRequest, pattern: &Pattern) -> Programme {
    Programme {
        protocol: PROTOCOL.into(),
        version: 1,
        kit_id: request.kit_id.clone(),
        request_id: request.request_id.clone(),
        bpm: pattern.bpm,
        genre: pattern.genre.clone(),
        bars: pattern.bars,
        swing: pattern.swing,
        layers: pattern
            .layers
            .iter()
            .map(|layer| ProgrammeLayer {
                pad: layer.pad,
                name: layer.name.clone(),
                gain: layer.gain,
                gate: layer.gate,
                offset: layer.offset,
                notes: layer
                    .notes
                    .iter()
                    .map(|note| ProgrammeNote {
                        step: note.step,
                        velocity: note.velocity,
                        length: note.length,
                        nudge: note.nudge,
                        repeats: note.repeats,
                        pitch: note.pitch,
                    })
                    .collect(),
            })
            .collect(),
    }
}

pub fn profiles(pads: &[ComposerPad]) -> Vec<PadProfile> {
    pads.iter()
        .map(|pad| PadProfile {
            role: None,
            index: pad.index,
            profile: pad.signature.profile.clone(),
            signature: Some(pad.signature.clone()),
            rate: pad.rate,
            slice: None,
        })
        .collect()
}

pub fn reel(request: &ComposerRequest) -> crate::beatmaker::programme::Soundtrack {
    let hits = request
        .audition_reel
        .iter()
        .map(|entry| beat_pattern::Hit {
            layer: 0,
            pad: entry.pad,
            step: 0,
            at: entry.at,
            duration: entry.duration,
            velocity: 1.0,
            gain: 0.8,
            offset: 0.0,
            rate: 1.0,
            source: None,
            send: 0.0,
        })
        .collect();
    let duration = request
        .audition_reel
        .last()
        .map_or(1.0, |entry| entry.at + entry.duration + 0.25);
    crate::beatmaker::programme::Soundtrack {
        duration,
        source_start: 0.0,
        chop_mix: 1.0,
        mix_cues: Vec::new(),
        source_windows: Vec::new(),
        hits,
        fx: Default::default(),
    }
}
