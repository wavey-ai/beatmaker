//! Beatmaker arrangements, source placement, and finite stereo rendering.
use crate::beat_pattern::{self, Hit, Pattern, SourceProfile};
use serde::{Deserialize, Serialize};

fn bound(value: f64, fallback: f64, low: f64, high: f64) -> f64 {
    if value.is_finite() {
        value.clamp(low, high)
    } else {
        fallback
    }
}
fn default_seconds() -> f64 {
    15.0
}
fn one() -> f64 {
    1.0
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Analysis {
    pub duration: f64,
    pub bpm: f64,
    #[serde(default)]
    pub beat_offset: f64,
    pub energy_fps: f64,
    pub energy: Vec<f64>,
    pub profile: SourceProfile,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HighlightInput {
    pub energy: Vec<f64>,
    pub fps: f64,
    pub duration: f64,
    pub length: f64,
    pub beat_offset: f64,
    pub bpm: f64,
}

/// Select a sustained passage, then align its entrance to a source bar.
pub fn highlight(input: &HighlightInput) -> f64 {
    let duration = bound(input.duration, 0.0, 0.0, 600.0);
    let length = bound(input.length, duration, 0.01, 600.0);
    if duration <= length || input.energy.is_empty() {
        return 0.0;
    }
    let fps = bound(input.fps, 20.0, 1.0, 1000.0);
    let count = (length * fps).floor().max(1.0) as usize;
    let mut sum = vec![0.0];
    for value in input.energy.iter().take(600_000) {
        sum.push(sum.last().unwrap() + bound(*value, 0.0, 0.0, 1.0));
    }
    let beat = 60.0 / bound(input.bpm, 120.0, 40.0, 220.0);
    let (mut best, mut score) = (0.0, f64::NEG_INFINITY);
    let mut at = 0.0;
    while at <= duration - length {
        let from = ((at * fps).floor() as usize).min(sum.len() - 1);
        let to = (from + count).min(sum.len() - 1);
        let middle = (from + to) / 2;
        let mean = (sum[to] - sum[from]) / (to - from).max(1) as f64;
        let lift = (sum[to] - sum[middle]) - (sum[middle] - sum[from]);
        let rank = mean + lift.abs() / count as f64 * 0.12;
        if rank > score {
            score = rank;
            best = at;
        }
        at += beat;
    }
    let offset = bound(input.beat_offset, 0.0, 0.0, beat * 4.0);
    (((best - offset) / (beat * 4.0)).round() * beat * 4.0 + offset).clamp(0.0, duration - length)
}

pub fn choose_genre(bpm: f64, profile: &SourceProfile) -> &'static str {
    if bpm >= 155.0 {
        "jungle"
    } else if bpm < 105.0 {
        "dub"
    } else if bpm >= 135.0 && profile.low > 0.45 {
        "dubstep"
    } else {
        "house"
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SourcePlacement {
    Auto,
    Start,
    Middle,
    End,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArrangeInput {
    pub analysis: Analysis,
    pub pattern: Pattern,
    #[serde(default = "default_seconds")]
    pub seconds: f64,
    pub source_start: Option<f64>,
    pub source_placement: Option<SourcePlacement>,
    #[serde(default = "one")]
    pub chop_mix: f64,
    #[serde(default)]
    pub soundtrack_preset: Option<SoundtrackPreset>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SoundtrackPreset {
    Chops,
    ChopTune,
    Tune,
    Build,
    TuneToChops,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MixCue {
    pub at: f64,
    pub chop_mix: f64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ProgrammeHit {
    #[serde(flatten)]
    pub note: Hit,
    pub section: usize,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Section {
    pub at: f64,
    pub end: f64,
    pub name: String,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Programme {
    pub version: u32,
    pub duration: f64,
    pub bpm: f64,
    pub beat: f64,
    pub source_start: f64,
    pub chop_mix: f64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mix_cues: Vec<MixCue>,
    pub hits: Vec<ProgrammeHit>,
    pub sections: Vec<Section>,
    pub pattern: Pattern,
    pub step_times: Vec<f64>,
    pub cycle_duration: f64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub turn_cycles: Vec<super::rhythm::TurnCycle>,
}

pub fn arrange(mut input: ArrangeInput) -> Programme {
    input.pattern.bpm = bound(input.pattern.bpm, 120.0, 40.0, 220.0);
    let duration = bound(input.seconds, 15.0, 5.0, 60.0);
    let bpm = input.pattern.bpm;
    let beat = 60.0 / bpm;
    let timeline = beat_pattern::timeline(input.pattern.clone());
    let max_start = (input.analysis.duration - duration).max(0.0);
    let source_bar = 240.0 / bound(input.analysis.bpm, 120.0, 40.0, 220.0);
    let source_offset = bound(input.analysis.beat_offset, 0.0, 0.0, source_bar);
    let align = |position: f64, end: bool| {
        let bars = (position - source_offset) / source_bar;
        ((if end { bars.floor() } else { bars.round() }) * source_bar + source_offset)
            .clamp(0.0, max_start)
    };
    let selected_start = match input.source_placement {
        Some(SourcePlacement::Start) => Some(0.0),
        Some(SourcePlacement::Middle) => Some(align(max_start / 2.0, false)),
        Some(SourcePlacement::End) => Some(align(max_start, true)),
        Some(SourcePlacement::Auto) => None,
        None => input.source_start,
    };
    let source_start = selected_start
        .map(|value| bound(value, 0.0, 0.0, max_start))
        .unwrap_or_else(|| {
            highlight(&HighlightInput {
                energy: input.analysis.energy.clone(),
                fps: input.analysis.energy_fps,
                duration: input.analysis.duration,
                length: duration,
                beat_offset: input.analysis.beat_offset,
                bpm: input.analysis.bpm,
            })
        });
    // Section boundaries use whole bars where the clip length permits it.
    let mut boundaries = vec![0.0];
    for fraction in [0.2, 0.4, 0.8] {
        let target = (duration * fraction / (beat * 4.0)).round() * beat * 4.0;
        let lower = boundaries.last().unwrap() + duration * 0.1;
        let upper = duration * (fraction + 0.08);
        boundaries.push(target.clamp(lower, upper.max(lower)));
    }
    boundaries.push(duration);
    let sections: Vec<_> = ["HOOK", "BUILD", "DROP", "RELEASE"]
        .iter()
        .enumerate()
        .map(|(index, name)| Section {
            at: boundaries[index],
            end: boundaries[index + 1],
            name: (*name).into(),
        })
        .collect();
    let mix_cues = match input.soundtrack_preset {
        None => Vec::new(),
        Some(SoundtrackPreset::Chops) => vec![MixCue {
            at: 0.0,
            chop_mix: 1.0,
        }],
        Some(SoundtrackPreset::ChopTune) => vec![MixCue {
            at: 0.0,
            chop_mix: 0.65,
        }],
        Some(SoundtrackPreset::Tune) => vec![MixCue {
            at: 0.0,
            chop_mix: 0.0,
        }],
        Some(SoundtrackPreset::Build) => vec![
            MixCue {
                at: 0.0,
                chop_mix: 1.0,
            },
            MixCue {
                at: sections[1].at,
                chop_mix: 0.82,
            },
            MixCue {
                at: sections[2].at,
                chop_mix: 0.12,
            },
        ],
        Some(SoundtrackPreset::TuneToChops) => vec![
            MixCue {
                at: 0.0,
                chop_mix: 0.12,
            },
            MixCue {
                at: sections[2].at,
                chop_mix: 0.88,
            },
        ],
    };
    let chop_mix = mix_cues
        .first()
        .map_or_else(|| bound(input.chop_mix, 1.0, 0.0, 1.0), |cue| cue.chop_mix);
    let mut hits = Vec::new();
    for cycle in 0..(duration / timeline.duration_seconds).ceil() as usize {
        for original in &timeline.hits {
            let at = cycle as f64 * timeline.duration_seconds + original.at;
            if at >= duration {
                continue;
            }
            let section = sections
                .iter()
                .rposition(|section| section.at <= at)
                .unwrap_or(0);
            let role = beat_pattern::role_index(&input.pattern.layers[original.layer].name);
            let offbeat = original.step % 4;
            // Model scores and step edits retain their exact musical phrase.
            // Autopilot subtracts notes from its generated phrase by section.
            if input.pattern.origin == beat_pattern::Origin::Autopilot
                && ((section == 0
                    && ((role == 2 && offbeat != 2) || (role >= 3 && original.step % 16 >= 8)))
                    || (section == 1 && role >= 3 && (original.step + cycle) % 3 == 0)
                    || (section == 3
                        && ((role == 2 && offbeat != 2)
                            || (role >= 3 && at > duration - beat * 4.0))))
            {
                continue;
            }
            let accent = if input.pattern.origin != beat_pattern::Origin::Autopilot {
                1.0
            } else {
                match section {
                    0 => 0.92,
                    1 => 0.84 + 0.12 * (at - sections[1].at) / (sections[1].end - sections[1].at),
                    2 => 1.0,
                    _ => 0.86,
                }
            };
            let mut note = original.clone();
            note.at = at;
            note.duration = note.duration.min(duration - at);
            note.velocity *= accent;
            hits.push(ProgrammeHit { note, section });
        }
    }
    Programme {
        version: 1,
        duration,
        bpm,
        beat,
        source_start,
        chop_mix,
        mix_cues,
        hits,
        sections,
        pattern: input.pattern,
        step_times: timeline.step_times,
        cycle_duration: timeline.duration_seconds,
        turn_cycles: timeline.turn_cycles,
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pad {
    #[serde(default)]
    pub index: Option<usize>,
    pub start_frame: usize,
    pub frame_count: usize,
    #[serde(default = "one")]
    pub rate: f64,
}
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Soundtrack {
    pub duration: f64,
    pub source_start: f64,
    pub chop_mix: f64,
    #[serde(default)]
    pub mix_cues: Vec<MixCue>,
    pub hits: Vec<Hit>,
}
#[derive(Deserialize)]
pub struct AuditionInput {
    pub pattern: Option<Pattern>,
    pub pad: beat_pattern::PadProfile,
}

pub fn audition(input: AuditionInput) -> Soundtrack {
    let hit = input
        .pattern
        .and_then(|pattern| {
            beat_pattern::timeline(pattern)
                .auditions
                .into_iter()
                .find(|hit| hit.pad == input.pad.index)
        })
        .unwrap_or_else(|| Hit {
            layer: 0,
            pad: input.pad.index,
            step: 0,
            at: 0.0,
            duration: input
                .pad
                .signature
                .as_ref()
                .map_or(0.5, |signature| signature.seconds)
                / bound(input.pad.rate, 1.0, 0.1, 8.0),
            velocity: 1.0,
            gain: 0.65,
            offset: 0.0,
            rate: 1.0,
        });
    Soundtrack {
        duration: hit.duration.min(1.5).max(0.01),
        source_start: 0.0,
        chop_mix: 1.0,
        mix_cues: Vec::new(),
        hits: vec![hit],
    }
}
#[derive(Deserialize)]
pub struct RenderInput {
    pub pads: Vec<Pad>,
    #[serde(alias = "film")]
    pub programme: Soundtrack,
}

/// Finite clips use gated edges instead of the circular mixer's wrap seam.
/// Preview and export use this same stereo PCM, including rate and offset.
pub fn render(
    samples: &[i16],
    sample_rate: u32,
    channels: usize,
    input: &RenderInput,
) -> Result<Vec<f32>, String> {
    if !(8_000..=192_000).contains(&sample_rate)
        || !(1..=2).contains(&channels)
        || samples.len() < channels * 2
    {
        return Err("Invalid source audio.".into());
    }
    let programme = &input.programme;
    if !programme.duration.is_finite()
        || programme.duration <= 0.0
        || programme.duration > 60.0
        || programme.hits.len() > 10_000
        || input.pads.len() > 16
    {
        return Err("Invalid soundtrack bounds.".into());
    }
    let frames = samples.len() / channels;
    let rate = f64::from(sample_rate);
    let length = (programme.duration * rate).ceil() as usize;
    let mut out = vec![0.0_f32; length * 2];
    let wet_at = |seconds: f64| {
        let mut wet = bound(programme.chop_mix, 1.0, 0.0, 1.0);
        for cue in &programme.mix_cues {
            if !cue.at.is_finite() || !cue.chop_mix.is_finite() || seconds < cue.at {
                break;
            }
            let next = cue.chop_mix.clamp(0.0, 1.0);
            let blend = ((seconds - cue.at) / 0.08).clamp(0.0, 1.0);
            wet += (next - wet) * blend;
            if blend < 1.0 {
                break;
            }
            wet = next;
        }
        wet as f32
    };
    let source_start =
        (bound(programme.source_start, 0.0, 0.0, frames as f64 / rate) * rate).round() as usize;
    if programme.chop_mix < 1.0 || programme.mix_cues.iter().any(|cue| cue.chop_mix < 1.0) {
        for frame in 0..length.min(frames.saturating_sub(source_start)) {
            let wet = wet_at(frame as f64 / rate);
            for channel in 0..2 {
                out[frame * 2 + channel] = f32::from(
                    samples[(source_start + frame) * channels + channel.min(channels - 1)],
                ) / 32768.0
                    * (1.0 - wet);
            }
        }
    }
    let ramp = (rate * 0.004).round().max(1.0) as usize;
    for hit in &programme.hits {
        let Some(pad) = input
            .pads
            .iter()
            .find(|pad| pad.index == Some(hit.pad))
            .or_else(|| input.pads.get(hit.pad).filter(|pad| pad.index.is_none()))
        else {
            continue;
        };
        if !hit.at.is_finite() || hit.at < 0.0 || hit.at >= programme.duration {
            continue;
        }
        let speed = bound(pad.rate, 1.0, 0.1, 8.0) * bound(hit.rate, 1.0, 0.5, 2.0);
        let end = pad.start_frame.saturating_add(pad.frame_count).min(frames);
        let from = pad.start_frame.saturating_add(
            (bound(hit.offset, 0.0, 0.0, 0.99) * pad.frame_count as f64).round() as usize,
        );
        let first = (hit.at * rate).round() as usize;
        let count = length
            .saturating_sub(first)
            .min((bound(hit.duration, 0.0, 0.0, 60.0) * rate).floor() as usize)
            .min((end.saturating_sub(from.saturating_add(1)) as f64 / speed).floor() as usize);
        let gain = (bound(hit.gain, 0.0, 0.0, 1.0) * bound(hit.velocity, 0.0, 0.0, 1.0)) as f32;
        for frame in 0..count {
            let position = from as f64 + frame as f64 * speed;
            let at = position.floor() as usize;
            if at + 1 >= frames {
                break;
            }
            let fraction = (position - at as f64) as f32;
            let edge = (frame as f32 / ramp as f32)
                .min((count - 1 - frame) as f32 / ramp as f32)
                .min(1.0);
            for channel in 0..2 {
                let seat = channel.min(channels - 1);
                let a = f32::from(samples[at * channels + seat]);
                let b = f32::from(samples[(at + 1) * channels + seat]);
                out[(first + frame) * 2 + channel] += (a + (b - a) * fraction) / 32768.0
                    * gain
                    * wet_at((first + frame) as f64 / rate)
                    * edge;
            }
        }
    }
    let mut means = [0.0_f64; 2];
    for frame in out.chunks_exact(2) {
        for channel in 0..2 {
            means[channel] += f64::from(frame[channel]) / length as f64;
        }
    }
    let mut peak = 0.0_f32;
    for (index, value) in out.iter_mut().enumerate() {
        *value -= means[index % 2] as f32;
        peak = peak.max(value.abs());
    }
    let gain = if peak > 0.92 { 0.92 / peak } else { 1.0 };
    let tail = (rate * 0.08).round().max(1.0) as usize;
    for (index, frame) in out.chunks_exact_mut(2).enumerate() {
        let fade = gain
            * (index as f32 / ramp as f32)
                .min((length - 1 - index) as f32 / tail as f32)
                .min(1.0);
        for value in frame {
            *value *= fade;
        }
    }
    Ok(out)
}
