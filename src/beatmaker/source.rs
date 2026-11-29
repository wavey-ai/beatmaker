//! Source analysis and pad dealing for interactive and automated Beatmaker clients.
use super::instrument::Signals;
pub use super::stems::{Audio, Source};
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

fn mono_target(
    samples: &[i16],
    sample_rate: u32,
    channels: usize,
    target_rate: usize,
) -> Result<(Vec<f32>, f64), String> {
    if !(8000..=192000).contains(&sample_rate)
        || !(1..=2).contains(&channels)
        || samples.len() < channels * 64
        || samples.len() % channels != 0
        || samples.len() / channels > sample_rate as usize * 600
    {
        return Err("Choose audio between two seconds and ten minutes.".into());
    }
    let stride = (sample_rate as usize / target_rate.max(1)).max(1);
    let reduced_rate = f64::from(sample_rate) / stride as f64;
    let inv_scale = 1.0 / (32768.0 * channels as f64);
    if stride == 1 {
        let signal = samples
            .chunks_exact(channels)
            .map(|frame| {
                let sum: f64 = frame.iter().map(|value| f64::from(*value)).sum();
                (sum * inv_scale) as f32
            })
            .collect();
        return Ok((signal, reduced_rate));
    }
    let mut lpf = super::stems::Butterworth2Lpf::new(f64::from(sample_rate), reduced_rate * 0.45);
    let blocks = (samples.len() / channels) / stride;
    let mut signal = Vec::with_capacity(blocks);
    for block in samples.chunks_exact(stride * channels) {
        let mut sum = 0.0_f64;
        for frame in block.chunks_exact(channels) {
            let mono = frame.iter().map(|value| f64::from(*value)).sum::<f64>() * inv_scale;
            sum += lpf.process(mono);
        }
        signal.push((sum / stride as f64) as f32);
    }
    Ok((signal, reduced_rate))
}

fn mono(samples: &[i16], sample_rate: u32, channels: usize) -> Result<(Vec<f32>, f64), String> {
    mono_target(samples, sample_rate, channels, 12000)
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
    /// The feels that suit this record for an autopilot take, best first.
    pub feels: Vec<String>,
    pub geometry: Geometry,
    pub waveform: Vec<f32>,
    /// Psychoacoustic harmonic key, Camelot code, and 12-bin chroma profile.
    pub harmony: crate::psychoacoustics::HarmonyProfile,
    /// Measured human groove pocket (swing ratio, grid tightness, layback).
    pub pocket: crate::psychoacoustics::GroovePocket,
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
    analyse_audio(&Audio::new(samples, channels, None)?, sample_rate, format)
}

/// `analyse` from the mix and, when present, its stems. The tempo is read
/// from the drums, and the vocals give a level curve of their own.
pub fn analyse_audio(audio: &Audio, sample_rate: u32, format: &str) -> Result<SourceRead, String> {
    let (samples, channels) = (audio.mix, audio.channels);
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
    let curve = |signal: &[f32]| -> Vec<f64> {
        signal
            .chunks((rate / energy_fps).round() as usize)
            .map(|block| {
                (block
                    .iter()
                    .map(|value| f64::from(*value).powi(2))
                    .sum::<f64>()
                    / block.len() as f64)
                    .sqrt()
            })
            .collect()
    };
    let energy = curve(&signal);
    let drums = audio
        .has_stems()
        .then(|| audio.mono(Source::Drums, sample_rate).0);
    let vocal_energy = if audio.has_stems() {
        curve(&audio.mono(Source::Vocals, sample_rate).0)
    } else {
        Vec::new()
    };
    let rms = |signal: &[f32]| {
        (signal.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / signal.len().max(1) as f64)
            .sqrt()
    };
    // The drums alone carry the clearest pulse, when they are audible.
    let beat_signal = drums
        .as_deref()
        .filter(|drums| rms(drums) > rms(&signal) * 0.12)
        .unwrap_or(&signal);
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
    let tempo = crate::detect_tempo(&beat_signal[from..end], rate, 60.0, 200.0);
    let choice = composer::tempo_choice(composer::TempoInput {
        bpm: tempo.bpm,
        confidence: tempo.confidence,
        fallback: tempo.fallback != 0,
    });
    let bpm = choice.bpm;
    // Project the measured downbeat phase back to t = 0 using the unrounded
    // detected tempo period first so rounding or octave-shifting `choice.bpm`
    // does not introduce phase drift when `start` is far into the track.
    let from_seconds = from as f64 / rate;
    let raw_beat = if tempo.fallback == 0 && tempo.bpm.is_finite() && tempo.bpm > 0.0 {
        60.0 / tempo.bpm
    } else {
        60.0 / bpm
    };
    let beat_offset = (from_seconds + tempo.beat_offset_seconds)
        .rem_euclid(raw_beat)
        .rem_euclid(60.0 / bpm);
    let profile = pattern::source_profile(&signal, rate);
    let genre = programme::choose_genre(bpm, &profile).to_string();
    let feels: Vec<String> = programme::promo_feels(bpm, tempo.bpm, &profile)
        .into_iter()
        .map(String::from)
        .collect();
    // Feed 22.05/24 kHz band-limited audio to `needle_fit::onset_envelope`
    // rather than upsampling the 12 kHz analysis signal back to 22.05 kHz.
    let (envelope, fps) = if sample_rate > 22_050 {
        let (onset_signal, onset_rate) = mono_target(samples, sample_rate, channels, 22_050)?;
        needle_fit::onset_envelope(&onset_signal, onset_rate)
    } else {
        needle_fit::onset_envelope(&signal, rate)
    };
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
    let harmony = crate::psychoacoustics::analyze_harmony(&signal[from..end], rate);
    let pocket_onsets: Vec<f64> = crate::detect_onsets(&beat_signal[from..end], rate, 256)
        .into_iter()
        .map(|seconds| from_seconds + seconds)
        .collect();
    let pocket = crate::psychoacoustics::analyze_groove_pocket(&pocket_onsets, bpm, beat_offset);
    let rung = document.target.as_ref().map_or(0.25, |target| target.rung);
    Ok(SourceRead {
        analysis: SourceAnalysis {
            audio: programme::Analysis {
                duration,
                bpm,
                beat_offset,
                energy_fps,
                energy,
                profile,
                vocal_energy,
                stems: audio.has_stems(),
            },
            play_bpm: bpm,
            confidence: choice.confidence,
            fallback: choice.reason == "fallback",
            feels,
            tempo: choice,
            genre,
            geometry,
            waveform: crate::waveform_envelope(&signal, 480),
            harmony,
            pocket,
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
    // The deck's own resolution: a thirty-second of a turn, so a promo deals
    // from the same rings the deck would.
    let step = (g.frames_per_turn / 32.0)
        .round()
        .max((last as f64 / 12000.0).ceil()) as u64;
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
    /// Ring starts to lay first, in order: the hook's bar downbeats. A lead
    /// ring takes the side's score nearest its start.
    #[serde(default)]
    pub lead: Vec<u64>,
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
        || input.lead.len() > 16
    {
        return Err("Invalid Beatmaker deal.".into());
    }
    let mut lead = input.lead.clone().into_iter();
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
        // The hook's bars come first; a lead ring already laid is skipped.
        let led = lead.by_ref().find(|&start| {
            document.steps.iter().all(|step| {
                (start as f64 - step.ring_start_frame as f64).abs() >= context.frames_per_turn * 0.2
            })
        });
        if let Some(start) = led {
            if let Some(nearest) = side
                .iter()
                .min_by_key(|score| score.start_frame.abs_diff(start))
                .cloned()
            {
                let mut score = nearest;
                score.start_frame = start;
                document = transition_beatmaker(BeatmakerTransitionInput {
                    document,
                    action: BeatmakerAction::LockRing {
                        id: id.clone(),
                        score,
                        rung: None,
                        rpm: None,
                        step_kind: None,
                        turns: Some(1),
                        needles: Some(input.needles),
                    },
                })
                .document;
                if let Some(step) = document.steps.iter().find(|step| step.id == id) {
                    dealt.push(step.clone());
                }
                continue;
            }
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
    /// The source's tempo octave. With it, an instrument kit includes the
    /// record's hook cut into beat slices; without it, sample fragments.
    #[serde(default)]
    pub bpm: Option<f64>,
    #[serde(default)]
    pub beat_offset: Option<f64>,
    /// The hook the deck dealt from; without it, the strongest hook for
    /// `variation` is found from `bpm`.
    #[serde(default)]
    pub hook: Option<SourceHook>,
    /// The dealt rings, as [start, frame count] in source frames. Drum hits
    /// are cut from inside them.
    #[serde(default)]
    pub regions: Vec<[u64; 2]>,
}

/// A two-bar hook on the record's own grid, in source frames.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceHook {
    /// Nine points: the eight beats of the two bars, then the end.
    pub beats: Vec<u64>,
    pub beat_frames: f64,
    pub bpm: f64,
    /// Relative strength, 1 for the strongest hook of the record.
    pub score: f64,
    /// Each slice's vocal level against the mix's, 0 to 1. Empty without stems.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub vocals: Vec<f64>,
    /// The sample rate of `beats` and `beat_frames`. Zero in hooks from
    /// older hosts.
    #[serde(default)]
    pub rate: f64,
    /// Where the voice starts in each slice, as a fraction of the slice.
    /// Empty without stems.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub voice_onsets: Vec<f64>,
    /// Where each slice's voice lets go, as a fraction of the slice: past 1
    /// when its last word runs over the beat. Empty in hooks from older hosts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub voice_releases: Vec<f64>,
}

/// Mono samples at any rate, reduced by the same stride as the sampler's.
fn analysis_signal(samples: &[f32], sample_rate: f64) -> (Vec<f32>, f64, usize) {
    let stride = ((sample_rate / 12000.0) as usize).max(1);
    let signal = samples
        .chunks_exact(stride)
        .map(|block| block.iter().sum::<f32>() / stride as f32)
        .collect();
    (signal, sample_rate / stride as f64, stride)
}

/// `hooks` from interleaved PCM, reduced as the sampler reduces it.
pub fn hooks_pcm(
    samples: &[i16],
    sample_rate: u32,
    channels: usize,
    bpm: f64,
    beat_offset: f64,
) -> Result<Vec<SourceHook>, String> {
    hooks_audio(
        &Audio::new(samples, channels, None)?,
        sample_rate,
        bpm,
        beat_offset,
    )
}

/// `hooks` from the mix and, when present, its stems. The drums set the grid
/// and the vocals make a passage a hook.
pub fn hooks_audio(
    audio: &Audio,
    sample_rate: u32,
    bpm: f64,
    beat_offset: f64,
) -> Result<Vec<SourceHook>, String> {
    let (signal, rate) = mono(audio.mix, sample_rate, audio.channels)?;
    let stems = audio.has_stems().then(|| {
        (
            audio.mono(Source::Drums, sample_rate).0,
            audio.mono(Source::Vocals, sample_rate).0,
        )
    });
    let signals = Signals {
        mix: &signal,
        drums: stems.as_ref().map(|(drums, _)| drums.as_slice()),
        vocals: stems.as_ref().map(|(_, vocals)| vocals.as_slice()),
    };
    let stride = f64::from(sample_rate) / rate;
    Ok(
        super::instrument::find_hooks(signals, rate, super::instrument::Clock { bpm, beat_offset })
            .into_iter()
            .map(|hook| SourceHook {
                beats: hook
                    .beats
                    .iter()
                    .map(|&at| (at as f64 * stride).round() as u64)
                    .collect(),
                beat_frames: hook.beat * stride,
                bpm: 60.0 * rate / hook.beat,
                score: hook.score,
                vocals: hook.vocals,
                rate: f64::from(sample_rate),
                voice_onsets: hook.voice_onsets,
                voice_releases: hook.voice_releases,
            })
            .collect(),
    )
}

/// Up to three distinct hooks of a record, strongest first: the passages
/// it comes back to, each starting on a downbeat of a locally refitted
/// grid. The deck deals its first pads from one; the promo cuts its
/// slices from the same one.
pub fn hooks(samples: &[f32], sample_rate: f64, bpm: f64, beat_offset: f64) -> Vec<SourceHook> {
    if !sample_rate.is_finite()
        || !(8000.0..=192000.0).contains(&sample_rate)
        || samples.len() > sample_rate as usize * 1200
        || !bpm.is_finite()
    {
        return Vec::new();
    }
    let (signal, rate, stride) = analysis_signal(samples, sample_rate);
    let clock = super::instrument::Clock { bpm, beat_offset };
    super::instrument::find_hooks(Signals::mix(&signal), rate, clock)
        .into_iter()
        .map(|hook| SourceHook {
            beats: hook.beats.iter().map(|&at| (at * stride) as u64).collect(),
            beat_frames: hook.beat * stride as f64,
            bpm: 60.0 * rate / hook.beat,
            score: hook.score,
            vocals: hook.vocals,
            rate: sample_rate,
            voice_onsets: hook.voice_onsets,
            voice_releases: hook.voice_releases,
        })
        .collect()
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
    /// The beat this pad holds in the record's hook, counted from its downbeat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slice: Option<usize>,
    /// How far past its beat a slice runs, as a share of the beat: 1 when it
    /// ends on the beat, more when its voice's last word runs over it.
    #[serde(default = "unit", skip_serializing_if = "is_unit")]
    pub release: f64,
    /// What the pad plays: the mix, or a stem when the host has stems.
    #[serde(default, skip_serializing_if = "is_mix")]
    pub source: Source,
}

fn is_mix(source: &Source) -> bool {
    *source == Source::Mix
}

fn unit() -> f64 {
    1.0
}

fn is_unit(value: &f64) -> bool {
    *value == 1.0
}

pub fn pads(
    samples: &[i16],
    sample_rate: u32,
    channels: usize,
    input: PadsInput,
) -> Result<Vec<SamplePad>, String> {
    pads_audio(&Audio::new(samples, channels, None)?, sample_rate, input)
}

/// `pads` from the mix and, when present, its stems. An instrument kit then
/// cuts its drums from the drums stem.
pub fn pads_audio(
    audio: &Audio,
    sample_rate: u32,
    input: PadsInput,
) -> Result<Vec<SamplePad>, String> {
    let (samples, channels) = (audio.mix, audio.channels);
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
        let to_signal = |frame: u64| ((frame as f64 / stride).round() as usize).min(signal.len());
        let drums = audio
            .has_stems()
            .then(|| audio.mono(Source::Drums, sample_rate).0);
        let needs_hook_search = !matches!(
            &input.hook,
            Some(hook) if hook.beats.len() == super::instrument::HOOK_SLICES + 1
        ) && input.bpm.is_some();
        let vocals = (audio.has_stems() && needs_hook_search)
            .then(|| audio.mono(Source::Vocals, sample_rate).0);
        let signals = Signals {
            mix: &signal,
            drums: drums.as_deref(),
            vocals: vocals.as_deref(),
        };
        let hook = match (&input.hook, input.bpm) {
            (Some(hook), _) if hook.beats.len() == super::instrument::HOOK_SLICES + 1 => {
                Some(super::instrument::Hook {
                    beats: hook.beats.iter().map(|&at| to_signal(at)).collect(),
                    beat: hook.beat_frames / stride,
                    score: hook.score,
                    vocals: hook.vocals.clone(),
                    voice_onsets: hook.voice_onsets.clone(),
                    voice_releases: hook.voice_releases.clone(),
                })
            }
            (_, Some(bpm)) => {
                let clock = super::instrument::Clock {
                    bpm,
                    beat_offset: input.beat_offset.unwrap_or(0.0),
                };
                let mut found = super::instrument::find_hooks(signals, rate, clock);
                (!found.is_empty()).then(|| {
                    let seat = input.variation as usize % found.len();
                    found.swap_remove(seat)
                })
            }
            _ => None,
        };
        if input.regions.len() > 16 {
            return Err("Invalid Beatmaker kit.".into());
        }
        let regions: Vec<(usize, usize)> = input
            .regions
            .iter()
            .map(|&[start, count]| (to_signal(start), to_signal(start.saturating_add(count))))
            .filter(|(from, end)| end > from)
            .collect();
        let mut pads = super::instrument::build(
            signals,
            rate,
            sample_rate,
            frames,
            input.variation,
            hook,
            &regions,
        )?;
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
                slice: None,
                release: 1.0,
                source: Source::Mix,
            })
        })
        .collect()
}
