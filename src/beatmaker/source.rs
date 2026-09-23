//! Source analysis and pad dealing for interactive and automated Beatmaker clients.
use super::{
    composer, pattern, programme, propose_beatmaker, transition_beatmaker, BeatmakerAction,
    BeatmakerDocument, BeatmakerProposeInput, BeatmakerStep, BeatmakerTransitionInput,
};
use crate::needle_fit::{self, ProposalContext, RingScore};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Geometry {
    pub format: String,
    pub rpm: f64,
    pub sample_rate: f64,
    pub frames_per_turn: f64,
    pub seconds_per_turn: f64,
}

pub fn geometry(format: &str, sample_rate: f64) -> Result<Geometry, String> {
    let rpm = match format {
        "lp" => 100.0 / 3.0,
        "ten" | "single45" => 45.0,
        _ => return Err("The source needs a known record geometry.".into()),
    };
    if !sample_rate.is_finite() || !(8000.0..=192000.0).contains(&sample_rate) {
        return Err("Invalid source sample rate.".into());
    }
    Ok(Geometry {
        format: format.into(),
        rpm,
        sample_rate,
        frames_per_turn: sample_rate * 60.0 / rpm,
        seconds_per_turn: 60.0 / rpm,
    })
}

/// Analyze the rendered pad voice. Offsets remain relative to its complete buffer.
pub fn pad_signature(
    samples: &[f32],
    sample_rate: f64,
    channels: usize,
) -> Result<Option<composer::SampleSignature>, String> {
    if !sample_rate.is_finite()
        || !(8000.0..=192000.0).contains(&sample_rate)
        || !(1..=2).contains(&channels)
        || samples.len() < 2 * channels
        || samples.len() % channels != 0
        || samples.len() as f64 / channels as f64 > sample_rate * 600.0
    {
        return Err("Invalid pad audio.".into());
    }
    let frames = samples.len() / channels;
    let stride = (sample_rate / 12000.0).floor().max(1.0) as usize;
    let rate = sample_rate / stride as f64;
    let signal: Vec<f32> = samples
        .chunks_exact(stride * channels)
        .take((rate * 10.0) as usize)
        .map(|block| block.iter().sum::<f32>() / block.len() as f32)
        .collect();
    if signal.len() < 64 {
        return Ok(None);
    }
    let mut signature = composer::signature(&signal, rate)?;
    let fraction = signal.len() as f64 * stride as f64 / frames as f64;
    signature.profile.onset_ratio *= fraction;
    for voice in &mut signature.voices {
        voice.offset *= fraction;
    }
    for onset in &mut signature.onsets {
        *onset *= fraction;
    }
    signature.seconds = frames as f64 / sample_rate;
    Ok(Some(signature))
}

fn mono(samples: &[i16], sample_rate: u32, channels: usize) -> Result<(Vec<f32>, f64), String> {
    if !(8000..=192000).contains(&sample_rate)
        || !(1..=2).contains(&channels)
        || samples.len() < channels * 64
        || samples.len() % channels != 0
        || samples.len() / channels > sample_rate as usize * 600
    {
        return Err("Choose audio between two seconds and ten minutes.".into());
    }
    let stride = (sample_rate as usize / 12000).max(1);
    let signal = samples
        .chunks_exact(stride * channels)
        .map(|block| {
            block
                .iter()
                .map(|value| f32::from(*value) / 32768.0)
                .sum::<f32>()
                / block.len() as f32
        })
        .collect();
    Ok((signal, f64::from(sample_rate) / stride as f64))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceAnalysis {
    #[serde(flatten)]
    pub audio: programme::Analysis,
    pub play_bpm: f64,
    pub tempo: composer::TempoChoice,
    pub confidence: f64,
    pub fallback: bool,
    pub genre: String,
    pub geometry: Geometry,
    pub waveform: Vec<f32>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceRead {
    pub analysis: SourceAnalysis,
    pub document: BeatmakerDocument,
    pub envelope: Vec<f32>,
    pub fps: f64,
    pub frames: usize,
    pub rung: f64,
}

pub fn analyse(
    samples: &[i16],
    sample_rate: u32,
    channels: usize,
    format: &str,
) -> Result<SourceRead, String> {
    let geometry = geometry(format, f64::from(sample_rate))?;
    let (signal, rate) = mono(samples, sample_rate, channels)?;
    let frames = samples.len() / channels;
    let duration = frames as f64 / f64::from(sample_rate);
    if duration < 2.0 {
        return Err("Give the beatfinder at least two seconds of audio.".into());
    }
    if signal
        .iter()
        .fold(0.0_f32, |peak, value| peak.max(value.abs()))
        < 0.0001
    {
        return Err("This track is silent. Choose a track with audible sounds to chop.".into());
    }
    let energy_fps = 20.0;
    let energy: Vec<f64> = signal
        .chunks((rate / energy_fps).round() as usize)
        .map(|block| {
            (block
                .iter()
                .map(|value| f64::from(*value).powi(2))
                .sum::<f64>()
                / block.len() as f64)
                .sqrt()
        })
        .collect();
    let length = duration.min(90.0);
    let start = programme::highlight(&programme::HighlightInput {
        energy: energy.clone(),
        fps: energy_fps,
        duration,
        length,
        beat_offset: 0.0,
        bpm: 120.0,
    });
    let from = (start * rate).floor() as usize;
    let end = (((start + length) * rate).floor() as usize).min(signal.len());
    let tempo = crate::detect_tempo(&signal[from..end], rate, 60.0, 200.0);
    let choice = composer::tempo_choice(composer::TempoInput {
        bpm: tempo.bpm,
        confidence: tempo.confidence,
        fallback: tempo.fallback != 0,
    });
    let bpm = choice.bpm;
    let profile = pattern::source_profile(&signal, rate);
    let genre = programme::choose_genre(bpm, &profile).to_string();
    let (envelope, fps) = needle_fit::onset_envelope(&signal, rate);
    let rung_fits = needle_fit::rung_fits(&envelope, fps, bpm, geometry.rpm);
    let document = transition_beatmaker(BeatmakerTransitionInput {
        document: BeatmakerDocument::new(bpm, geometry.rpm),
        action: BeatmakerAction::SetTarget {
            genre: genre.clone(),
            fader_min_rpm: geometry.rpm * 0.8,
            fader_max_rpm: geometry.rpm * 1.2,
            rung_fits,
        },
    })
    .document;
    let rung = document.target.as_ref().map_or(0.25, |target| target.rung);
    Ok(SourceRead {
        analysis: SourceAnalysis {
            audio: programme::Analysis {
                duration,
                bpm,
                beat_offset: (start + tempo.beat_offset_seconds).rem_euclid(60.0 / bpm),
                energy_fps,
                energy,
                profile,
            },
            play_bpm: bpm,
            confidence: choice.confidence,
            fallback: choice.reason == "fallback",
            tempo: choice,
            genre,
            geometry,
            waveform: crate::waveform_envelope(&signal, 480),
        },
        document,
        envelope,
        fps,
        frames,
        rung,
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanInput {
    pub geometry: Geometry,
    pub frames: usize,
    pub fps: f64,
    pub rung: f64,
    #[serde(default)]
    pub from_frame: u64,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanRegion {
    pub index: usize,
    pub start_frame: u64,
    pub frame_count: usize,
    pub score: RingScore,
    pub rung: f64,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanBatch {
    pub scores: Vec<RingScore>,
    pub regions: Vec<ScanRegion>,
    pub through_frame: u64,
    pub next_frame: Option<u64>,
}

pub fn scan(envelope: &[f32], input: ScanInput) -> Result<ScanBatch, String> {
    let g = geometry(&input.geometry.format, input.geometry.sample_rate)?;
    if input.frames as f64 > g.sample_rate * 600.0
        || input.frames < g.frames_per_turn.ceil() as usize
        || !input.fps.is_finite()
        || !(1.0..=1000.0).contains(&input.fps)
        || envelope.len() > 600_000
        || !input.rung.is_finite()
    {
        return Err("Invalid Beatmaker scan.".into());
    }
    let last = input
        .frames
        .saturating_sub(g.frames_per_turn.ceil() as usize + 1) as u64;
    let step = (g.frames_per_turn / 4.0)
        .round()
        .max((last as f64 / 1400.0).ceil()) as u64;
    let from = input.from_frame.min(last);
    let end = last.min(from.saturating_add(step * 127));
    let scores = needle_fit::phase_scan(
        envelope,
        input.fps,
        g.sample_rate,
        g.frames_per_turn,
        input.rung,
        from,
        end - from,
        step,
    );
    let mut ranked = scores.clone();
    ranked.sort_by(|a, b| {
        b.three_step
            .total_cmp(&a.three_step)
            .then(a.start_frame.cmp(&b.start_frame))
    });
    let regions = ranked
        .into_iter()
        .take(4)
        .enumerate()
        .map(|(index, score)| ScanRegion {
            index,
            start_frame: score.start_frame,
            frame_count: g.frames_per_turn.round() as usize,
            score,
            rung: input.rung,
        })
        .collect();
    let next = from + step * 128;
    Ok(ScanBatch {
        scores,
        regions,
        through_frame: end,
        next_frame: (next <= last).then_some(next),
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DealInput {
    pub document: BeatmakerDocument,
    pub side: Vec<RingScore>,
    pub context: ProposalContext,
    pub ids: Vec<String>,
    #[serde(default)]
    pub avoid: Vec<u64>,
    #[serde(default)]
    pub needles: bool,
}
#[derive(Serialize)]
pub struct Deal {
    pub document: BeatmakerDocument,
    pub dealt: Vec<BeatmakerStep>,
}

/// The same proposal and reducer serve the manual deal and automated clients.
pub fn deal(input: DealInput) -> Result<Deal, String> {
    if !input.context.frames_per_turn.is_finite()
        || input.context.frames_per_turn < 1.0
        || !input.context.frames_per_beat.is_finite()
        || input.context.frames_per_beat < 1.0
        || input.side.len() > 100_000
        || input.avoid.len() > 64
        || input.ids.len() > 16
    {
        return Err("Invalid Beatmaker deal.".into());
    }
    let context = input.context;
    let mut document = input.document;
    let mut side: Vec<_> = input
        .side
        .into_iter()
        .filter(|score| {
            score.three_step.is_finite()
                && input.avoid.iter().all(|start| {
                    (score.start_frame as f64 - *start as f64).abs() > context.frames_per_turn * 0.9
                })
        })
        .collect();
    let mut dealt = Vec::new();
    for id in input.ids {
        if id.is_empty() || id.len() > 128 || document.steps.iter().any(|step| step.id == id) {
            continue;
        }
        side.retain(|score| {
            document.steps.iter().all(|step| {
                (score.start_frame as f64 - step.ring_start_frame as f64).abs()
                    >= context.frames_per_turn * 0.2
            })
        });
        if side.is_empty() {
            break;
        }
        document = propose_beatmaker(BeatmakerProposeInput {
            document,
            side: side.clone(),
            needle_frame: u64::MAX / 2,
            context,
        })
        .document;
        let action = if let Some(proposal) = document.proposal.as_ref() {
            let Some(score) = side
                .iter()
                .find(|score| score.start_frame == proposal.start_frame)
            else {
                break;
            };
            BeatmakerAction::TakeProposal {
                id: id.clone(),
                score: score.clone(),
                needles: Some(input.needles),
            }
        } else {
            let score = side
                .iter()
                .max_by(|a, b| {
                    a.three_step
                        .total_cmp(&b.three_step)
                        .then(b.start_frame.cmp(&a.start_frame))
                })
                .unwrap()
                .clone();
            BeatmakerAction::LockRing {
                id: id.clone(),
                score,
                rung: None,
                rpm: None,
                step_kind: None,
                turns: Some(1),
                needles: Some(input.needles),
            }
        };
        document = transition_beatmaker(BeatmakerTransitionInput { document, action }).document;
        let Some(step) = document.steps.iter().find(|step| step.id == id) else {
            break;
        };
        dealt.push(step.clone());
    }
    Ok(Deal { document, dealt })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PadsInput {
    #[serde(default)]
    pub instrument: bool,
    #[serde(default)]
    pub variation: u32,
    #[serde(default)]
    pub steps: Vec<BeatmakerStep>,
    pub cut_rpm: f64,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SamplePad {
    pub index: usize,
    pub start_frame: usize,
    pub frame_count: usize,
    pub rate: f64,
    pub profile: pattern::SourceProfile,
    pub signature: composer::SampleSignature,
    pub waveform: Vec<f32>,
    pub role: String,
    pub ring: f64,
    pub score: f64,
    pub rung: f64,
}

pub fn pads(
    samples: &[i16],
    sample_rate: u32,
    channels: usize,
    input: PadsInput,
) -> Result<Vec<SamplePad>, String> {
    if input.steps.len() > 16
        || !input.cut_rpm.is_finite()
        || !(16.0..=90.0).contains(&input.cut_rpm)
    {
        return Err("Invalid Beatmaker kit.".into());
    }
    let (signal, rate) = mono(samples, sample_rate, channels)?;
    let frames = samples.len() / channels;
    let frames_per_turn = f64::from(sample_rate) * 60.0 / input.cut_rpm;
    let stride = f64::from(sample_rate) / rate;
    if input.instrument {
        let mut pads =
            super::instrument::build(&signal, rate, sample_rate, frames, input.variation)?;
        for pad in &mut pads {
            pad.ring = pad.start_frame as f64 / frames_per_turn;
        }
        return Ok(pads);
    }
    input
        .steps
        .iter()
        .enumerate()
        .map(|(index, step)| {
            let start_frame =
                usize::try_from(step.ring_start_frame).map_err(|_| "Invalid pad region.")?;
            if start_frame >= frames
                || step.needles
                || step.glide != 0
                || step.wobble_depth != 0.0
                || step.swing != 0.0
            {
                return Err("Render this pad's performance before using its samples.".into());
            }
            let frame_count = (frames_per_turn.round() as usize).min(frames - start_frame);
            let from = ((start_frame as f64 / stride).floor() as usize).min(signal.len());
            let end =
                (((start_frame + frame_count) as f64 / stride).floor() as usize).min(signal.len());
            let slice = &signal[from..end];
            let signature =
                pad_signature(slice, rate, 1)?.ok_or("This pad is too short to analyze.")?;
            let profile = signature.profile.clone();
            let role = if profile.low > 0.5 {
                "LOW"
            } else if profile.high > 0.28 {
                "TOP"
            } else if profile.transient > 0.35 {
                "SNAP"
            } else {
                "TEXTURE"
            };
            Ok(SamplePad {
                index,
                start_frame,
                frame_count,
                rate: step.rpm / input.cut_rpm,
                profile,
                signature,
                waveform: crate::waveform_envelope(slice, 40),
                role: role.into(),
                ring: start_frame as f64 / frames_per_turn,
                score: step.score.three_step,
                rung: step.rung,
            })
        })
        .collect()
}
