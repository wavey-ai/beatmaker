//! Beatmaker arrangements, source placement, and finite stereo rendering.
use super::source::SourceHook;
use super::stems::{Audio, Source};
pub use super::styles::Style;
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
    /// The vocals stem's level at `energy_fps`. Empty without stems.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub vocal_energy: Vec<f64>,
    /// The host supplied the record's stems.
    #[serde(default)]
    pub stems: bool,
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

/// The feels that suit a record, best first. A doubled tempo reads as a
/// half-time feel, because that is how the record's own pulse is heard.
pub fn promo_feels(bpm: f64, detected_bpm: f64, profile: &SourceProfile) -> Vec<&'static str> {
    let doubled = detected_bpm.is_finite() && detected_bpm > 0.0 && bpm > detected_bpm * 1.5;
    let heavy = profile.low > 0.45;
    let busy = profile.transient > 0.35;
    if doubled {
        return if heavy {
            vec!["dubstep", "dub", "jungle"]
        } else {
            vec!["dubstep", "hiphop", "footwork"]
        };
    }
    match bpm {
        b if b < 100.0 => {
            if heavy {
                vec!["dub", "hiphop"]
            } else {
                vec!["hiphop", "dub"]
            }
        }
        b if b < 118.0 => vec!["hiphop", "house"],
        b if b < 128.0 => {
            if busy {
                vec!["house", "garage", "hiphop"]
            } else {
                vec!["house", "hiphop"]
            }
        }
        b if b < 138.0 => vec!["garage", "house"],
        b if b < 152.0 => {
            if heavy {
                vec!["dubstep", "garage"]
            } else {
                vec!["garage", "dubstep", "footwork"]
            }
        }
        b if b < 166.0 => vec!["jungle", "footwork"],
        _ => vec!["jungle", "footwork", "dubstep"],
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
    /// The promo style. Older drafts name a `soundtrack_preset` instead.
    #[serde(default)]
    pub style: Option<Style>,
    /// The hook the kit was cut from, so the record can be played from it.
    #[serde(default)]
    pub hook: Option<SourceHook>,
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

/// A short, placed quote of the source. The TUNE arrangement is built from
/// these instead of one continuous pass, so the tune is heard as samples with
/// transitions rather than as linear playback.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceWindow {
    pub at: f64,
    pub source_start: f64,
    pub duration: f64,
    /// What the window plays. The vocals go to the vocal bus, the rest to
    /// the music bus.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<Source>,
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub gain: f64,
    /// Playback speed: the source bar stretched to the pattern's bar.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub rate: f64,
    /// Fade in and out, in seconds.
    #[serde(default = "window_fade", skip_serializing_if = "is_window_fade")]
    pub fade: f64,
}

impl SourceWindow {
    /// A window of the mix at its own speed, with the default fade.
    pub fn new(at: f64, source_start: f64, duration: f64) -> Self {
        Self {
            at,
            source_start,
            duration,
            source: None,
            gain: 1.0,
            rate: 1.0,
            fade: window_fade(),
        }
    }
}

fn is_one(value: &f64) -> bool {
    *value == 1.0
}
fn window_fade() -> f64 {
    0.02
}
fn is_window_fade(value: &f64) -> bool {
    *value == 0.02
}

/// A turntable move on a stretch of the record.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ScratchKind {
    /// Forward and back with the fader open.
    Baby,
    /// Forward and back, cut on the return.
    Forward,
    /// The fader cuts the sound off as the hand turns: a chirp.
    Chirp,
    /// A slow push with the fader flicked open and shut.
    Transformer,
    /// The record pulled back hard, out of the mix.
    Backspin,
}

/// A scratch: `source_start` is where the hand holds the record, `depth`
/// how far one stroke moves it, and `period` how long one stroke takes.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Scratch {
    pub at: f64,
    pub duration: f64,
    pub source_start: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<Source>,
    pub kind: ScratchKind,
    pub period: f64,
    pub depth: f64,
    pub gain: f64,
}

/// A pad played backwards so that it ends at `at + duration`: a riser.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReverseHit {
    pub at: f64,
    pub pad: usize,
    pub duration: f64,
    pub gain: f64,
}

/// Mix automation that the finite renderer applies after the hits.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Fx {
    /// Low-pass cutoff points on the music bus, as (seconds, hertz).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub filter: Vec<[f64; 2]>,
    /// Pads on the music bus: the hook slices. Other pads are drums.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub music: Vec<usize>,
    /// Spans where each kick ducks the music bus, as (from, to, depth).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub duck: Vec<[f64; 3]>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kicks: Vec<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reverse: Vec<ReverseHit>,
    /// Spans of silence before a drop, as (from, to).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gaps: Vec<[f64; 2]>,
    /// A tape stop: the whole mix slows to a halt from `[0]` to `[1]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop: Option<[f64; 2]>,
    /// Bus compression, saturation, loudness and a true-peak ceiling.
    #[serde(default)]
    pub master: bool,
    /// Low-pass cutoff points on the vocal bus, as (seconds, hertz).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub vocal_filter: Vec<[f64; 2]>,
    /// Spans where the vocals duck the music bus, as (from, to, depth):
    /// the words sit on top of the record rather than inside it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub vocal_duck: Vec<[f64; 3]>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scratches: Vec<Scratch>,
    /// The music bus's level against the beat's, in dB. The renderer
    /// measures both and sets the music bus to it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub balance: Option<f64>,
    /// The vocal bus's level against the music bus's (or the beat's), in dB.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vocal_balance: Option<f64>,
    /// Reverb decay, in seconds, for hits with a send.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reverb: Option<f64>,
}

impl Fx {
    pub fn is_empty(&self) -> bool {
        self.filter.is_empty()
            && self.music.is_empty()
            && self.duck.is_empty()
            && self.reverse.is_empty()
            && self.gaps.is_empty()
            && self.stop.is_none()
            && !self.master
            && self.vocal_filter.is_empty()
            && self.vocal_duck.is_empty()
            && self.scratches.is_empty()
            && self.balance.is_none()
            && self.vocal_balance.is_none()
            && self.reverb.is_none()
    }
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub source_windows: Vec<SourceWindow>,
    pub hits: Vec<ProgrammeHit>,
    pub sections: Vec<Section>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<Style>,
    pub pattern: Pattern,
    pub step_times: Vec<f64>,
    pub cycle_duration: f64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub turn_cycles: Vec<super::rhythm::TurnCycle>,
    #[serde(default, skip_serializing_if = "Fx::is_empty")]
    pub fx: Fx,
}

/// The tune's real phrases, read off the source's own energy: contiguous
/// passages that hold above the tune's average, merged across small dips,
/// snapped to the source bar grid and cut to 2–8 bars. These are the
/// substantial statements TUNE ONLY plays; a fixed slice is not a phrase.
fn tune_phrases(analysis: &Analysis, source_bar: f64, source_offset: f64) -> Vec<(f64, f64)> {
    let duration = bound(analysis.duration, 0.0, 0.0, 600.0);
    if duration < source_bar * 2.0 || analysis.energy.is_empty() {
        return Vec::new();
    }
    let fps = bound(analysis.energy_fps, 20.0, 1.0, 1000.0);
    let energy: Vec<f64> = analysis
        .energy
        .iter()
        .take(600_000)
        .map(|value| bound(*value, 0.0, 0.0, 1.0))
        .collect();
    let mean = energy.iter().sum::<f64>() / energy.len() as f64;
    let threshold = mean * 1.02;
    let mut regions: Vec<(usize, usize)> = Vec::new();
    let mut from: Option<usize> = None;
    for (index, value) in energy.iter().enumerate() {
        if *value >= threshold {
            if from.is_none() {
                from = Some(index);
            }
        } else if let Some(start) = from.take() {
            regions.push((start, index));
        }
    }
    if let Some(start) = from {
        regions.push((start, energy.len()));
    }
    // A breath inside a phrase is not a new phrase: merge across a bar.
    let bar_frames = source_bar * fps;
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for region in regions {
        if let Some(last) = merged.last_mut() {
            if (region.0 as f64 - last.1 as f64) < bar_frames {
                last.1 = region.1;
                continue;
            }
        }
        merged.push(region);
    }
    let mut phrases = Vec::new();
    for (start, end) in merged {
        let start_seconds = start as f64 / fps;
        let bars = ((end as f64 / fps - start_seconds) / source_bar)
            .round()
            .max(0.0);
        if bars < 2.0 {
            continue;
        }
        let mut at =
            ((start_seconds - source_offset) / source_bar).round() * source_bar + source_offset;
        let mut remaining = bars.min(64.0);
        while remaining >= 2.0 {
            let take = remaining.min(8.0);
            let length = take * source_bar;
            if at + length > duration + 1e-6 {
                at = (duration - length).max(0.0);
                if at + length > duration + 1e-6 {
                    break;
                }
            }
            phrases.push((at, length));
            at += length;
            remaining -= take;
        }
    }
    phrases
}

/// TUNE ONLY is the whole tune, sampled: the detected phrases, opened on the
/// hook and answered by the others in turn, each placed as a substantial
/// window with a short chop gap and faded transitions between. The tune is
/// never read start to end, and a phrase is never a fragment.
fn tune_windows(
    analysis: &Analysis,
    duration: f64,
    beat: f64,
    source_bar: f64,
    source_offset: f64,
    variation: u32,
) -> Vec<SourceWindow> {
    let phrases = tune_phrases(analysis, source_bar, source_offset);
    if phrases.is_empty() {
        return Vec::new();
    }
    let fps = bound(analysis.energy_fps, 20.0, 1.0, 1000.0);
    let score = |(at, length): (f64, f64)| {
        let from = ((at * fps).floor() as usize).min(analysis.energy.len());
        let to = (((at + length) * fps).ceil() as usize).min(analysis.energy.len());
        if to <= from {
            return 0.0;
        }
        analysis.energy[from..to]
            .iter()
            .map(|value| bound(*value, 0.0, 0.0, 1.0))
            .sum::<f64>()
            / (to - from) as f64
    };
    let mut ranked: Vec<(f64, (f64, f64))> = phrases
        .iter()
        .map(|phrase| (score(*phrase), *phrase))
        .collect();
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
    let hook = ranked[0].1;
    let mut rest: Vec<(f64, f64)> = ranked
        .into_iter()
        .skip(1)
        .map(|(_, phrase)| phrase)
        .collect();
    if rest.len() > 1 {
        let count = rest.len();
        rest.rotate_left((variation as usize) % count);
    }
    // Call-and-response: the hook opens the tune and answers every other
    // phrase, so the tune is stated, left, and stated again.
    let mut playlist = Vec::new();
    for phrase in rest {
        playlist.push(hook);
        playlist.push(phrase);
    }
    if playlist.is_empty() {
        playlist.push(hook);
    }
    let gap = beat * 2.0;
    let mut windows = Vec::new();
    let mut at = 0.0;
    let mut index = 0usize;
    while at < duration - beat * 0.25 && index < 64 {
        let phrase = playlist[index % playlist.len()];
        let length = phrase.1.min(duration - at);
        // A phrase is a phrase: never place a fragment.
        if length >= source_bar * 2.0 {
            windows.push(SourceWindow::new(at, phrase.0, length));
        }
        at += length + gap;
        index += 1;
    }
    windows
}

impl SoundtrackPreset {
    /// The style that replaced each soundtrack preset.
    pub fn style(self) -> Style {
        match self {
            SoundtrackPreset::Chops => Style::Chop,
            SoundtrackPreset::ChopTune
            | SoundtrackPreset::Build
            | SoundtrackPreset::TuneToChops => Style::Mashup,
            SoundtrackPreset::Tune => Style::Cinematic,
        }
    }
}

pub fn arrange(mut input: ArrangeInput) -> Programme {
    input.pattern.bpm = bound(input.pattern.bpm, 120.0, 40.0, 220.0);
    let duration = bound(input.seconds, 15.0, 5.0, 60.0);
    let hook_kit = input
        .pattern
        .layers
        .iter()
        .any(|layer| layer.hook.is_some());
    let style = input
        .style
        .or_else(|| input.soundtrack_preset.map(SoundtrackPreset::style));
    let hook = input
        .hook
        .clone()
        .filter(|hook| hook.rate > 0.0 && hook.beats.len() == 9 && hook.beat_frames > 0.0);
    // A style that plays the record takes the record's own tempo, so the
    // record and the kit share one clock without stretching either.
    if let (Some(style), Some(hook)) = (style, &hook) {
        if hook_kit && style.plays_record() && (40.0..=220.0).contains(&hook.bpm) {
            input.pattern.bpm = (hook.bpm * 100.0).round() / 100.0;
        }
    }
    if hook_kit {
        return styled(input, style.unwrap_or_default(), hook, duration);
    }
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
    let preset = input.soundtrack_preset.or(match style {
        Some(Style::Mashup) => Some(SoundtrackPreset::ChopTune),
        Some(Style::Cinematic) => Some(SoundtrackPreset::Tune),
        Some(_) => Some(SoundtrackPreset::Chops),
        None => None,
    });
    let source_windows = match preset {
        Some(SoundtrackPreset::Tune) => tune_windows(
            &input.analysis,
            duration,
            beat,
            source_bar,
            source_offset,
            input.pattern.variation,
        ),
        _ => Vec::new(),
    };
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
    let mix_cues = match preset {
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
            chop_mix: 0.55,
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
    let fx = Fx {
        master: true,
        ..Fx::default()
    };
    let cycles = (duration / timeline.duration_seconds).ceil() as usize;
    for cycle in 0..cycles {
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
        source_windows,
        hits,
        sections,
        style,
        pattern: input.pattern,
        step_times: timeline.step_times,
        cycle_duration: timeline.duration_seconds,
        turn_cycles: timeline.turn_cycles,
        fx,
    }
}

/// A hook kit arranged by its style.
fn styled(input: ArrangeInput, style: Style, hook: Option<SourceHook>, duration: f64) -> Programme {
    let timeline = beat_pattern::timeline(input.pattern.clone());
    let record = super::styles::Record {
        hook: hook.as_ref(),
        stems: input.analysis.stems,
        duration: input.analysis.duration,
    };
    let arranged = super::styles::arrange(style, &input.pattern, &timeline, duration, &record);
    let source_start = hook
        .as_ref()
        .map_or(0.0, |hook| hook.beats[0] as f64 / hook.rate)
        .clamp(0.0, input.analysis.duration.max(0.0));
    Programme {
        version: 1,
        duration,
        bpm: input.pattern.bpm,
        beat: 60.0 / input.pattern.bpm,
        source_start,
        chop_mix: 1.0,
        mix_cues: Vec::new(),
        source_windows: arranged.windows,
        hits: arranged.hits,
        sections: arranged.sections,
        style: Some(style),
        pattern: input.pattern,
        step_times: timeline.step_times,
        cycle_duration: timeline.duration_seconds,
        turn_cycles: timeline.turn_cycles,
        fx: arranged.fx,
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
    #[serde(default)]
    pub source: Source,
    /// How far past its beat a slice runs, as a share of the beat.
    #[serde(default = "one")]
    pub release: f64,
}
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Soundtrack {
    pub duration: f64,
    pub source_start: f64,
    pub chop_mix: f64,
    #[serde(default)]
    pub mix_cues: Vec<MixCue>,
    #[serde(default)]
    pub source_windows: Vec<SourceWindow>,
    pub hits: Vec<Hit>,
    #[serde(default)]
    pub fx: Fx,
}
#[derive(Deserialize)]
pub struct AuditionInput {
    pub pattern: Option<Pattern>,
    pub pad: beat_pattern::PadProfile,
}

pub fn audition(input: AuditionInput) -> Soundtrack {
    let prepared = input.pad.role.is_some()
        && input
            .pattern
            .as_ref()
            .is_none_or(|pattern| pattern.record.is_none());
    let hit = input
        .pattern
        .filter(|_| !prepared)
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
            source: None,
            send: 0.0,
        });
    Soundtrack {
        duration: hit
            .duration
            .min(if prepared { 10.0 } else { 1.5 })
            .max(0.01),
        source_start: 0.0,
        chop_mix: 1.0,
        mix_cues: Vec::new(),
        source_windows: Vec::new(),
        hits: vec![hit],
        fx: Fx::default(),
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
    render_audio(&Audio::new(samples, channels, None)?, sample_rate, input)
}

/// 4-point Hermite (Catmull-Rom) cubic interpolation between `y1` (t=0) and `y2` (t=1).
#[inline]
fn hermite4(y0: f32, y1: f32, y2: f32, y3: f32, t: f32) -> f32 {
    let c0 = y1;
    let c1 = 0.5 * (y2 - y0);
    let c2 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
    let c3 = 0.5 * (y3 - y0) + 1.5 * (y1 - y2);
    ((c3 * t + c2) * t + c1) * t + c0
}

/// Smooth S-curve ramp from 0 to 1 over `t` in `[0, 1]`.
#[inline]
fn half_cosine(t: f32) -> f32 {
    0.5 - 0.5 * (std::f32::consts::PI * t.clamp(0.0, 1.0)).cos()
}

/// One sample of `source` at a fractional frame, 4-point Hermite cubic interpolated.
#[inline]
fn read(audio: &Audio, source: Source, position: f64, channel: usize) -> f32 {
    let at = position.floor();
    if at < 0.0 {
        return 0.0;
    }
    let at = at as usize;
    if at + 1 >= audio.frames {
        return 0.0;
    }
    let fraction = (position - at as f64) as f32;
    let y0 = audio.sample(source, at.saturating_sub(1), channel);
    let y1 = audio.sample(source, at, channel);
    let y2 = audio.sample(source, at + 1, channel);
    let y3 = audio.sample(source, (at + 2).min(audio.frames - 1), channel);
    hermite4(y0, y1, y2, y3, fraction)
}

/// RMS of the 50 ms blocks of a stereo bus that are not silent.
fn active_level(bus: &[f32], rate: f64) -> f64 {
    let block = ((rate * 0.05) as usize).max(1) * 2;
    let levels: Vec<f64> = bus
        .chunks(block)
        .map(|chunk| chunk.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / chunk.len() as f64)
        .filter(|energy| *energy > 1e-8)
        .collect();
    if levels.is_empty() {
        0.0
    } else {
        (levels.iter().sum::<f64>() / levels.len() as f64).sqrt()
    }
}

/// `render` from the mix and, when present, its stems. Each pad, hit,
/// window and scratch plays its own source. The beat stays dry; the music
/// bus takes the filter, the kick's duck and the vocals' duck; the vocal bus
/// sits on top; hits with a send feed one reverb.
pub fn render_audio(
    audio: &Audio,
    sample_rate: u32,
    input: &RenderInput,
) -> Result<Vec<f32>, String> {
    if !(8_000..=192_000).contains(&sample_rate) || audio.frames < 2 {
        return Err("Invalid source audio.".into());
    }
    let programme = &input.programme;
    let fx = &programme.fx;
    if !programme.duration.is_finite()
        || programme.duration <= 0.0
        || programme.duration > 60.0
        || programme.hits.len() > 10_000
        || programme.source_windows.len() > 4_096
        || input.pads.len() > 16
        || fx.filter.len() > 256
        || fx.vocal_filter.len() > 256
        || fx.duck.len() > 64
        || fx.vocal_duck.len() > 64
        || fx.kicks.len() > 4_096
        || fx.reverse.len() > 64
        || fx.gaps.len() > 64
        || fx.scratches.len() > 256
    {
        return Err("Invalid soundtrack bounds.".into());
    }
    let frames = audio.frames;
    let rate = f64::from(sample_rate);
    let length = (programme.duration * rate).ceil() as usize;
    let mut out = vec![0.0_f32; length * 2];
    let mut music = vec![0.0_f32; length * 2];
    // Lazily allocate the vocal and reverb-send buses only when actually used.
    let mut vocal: Vec<f32> = Vec::new();
    let mut send: Vec<f32> = Vec::new();
    let has_reverb = fx.reverb.is_some_and(|decay| decay.is_finite() && decay > 0.0);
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
    // Placed windows replace the continuous pass: when a soundtrack is
    // sampled, the source is only heard in its quoted windows.
    if programme.source_windows.is_empty()
        && (programme.chop_mix < 1.0 || programme.mix_cues.iter().any(|cue| cue.chop_mix < 1.0))
    {
        for frame in 0..length.min(frames.saturating_sub(source_start)) {
            let wet = wet_at(frame as f64 / rate);
            for channel in 0..2 {
                music[frame * 2 + channel] =
                    audio.sample(Source::Mix, source_start + frame, channel) * (1.0 - wet);
            }
        }
    }
    // Each quoted window fades in and out, so one sample gives way to the
    // next instead of clicking straight from one part of the tune to another.
    for window in &programme.source_windows {
        if !window.at.is_finite()
            || !window.source_start.is_finite()
            || !window.duration.is_finite()
            || window.at < 0.0
            || window.at >= programme.duration
            || window.duration <= 0.0
        {
            continue;
        }
        let source = window.source.unwrap_or_default();
        let target = if source.is_vocal() {
            if vocal.is_empty() {
                vocal.resize(length * 2, 0.0);
            }
            &mut vocal
        } else {
            &mut music
        };
        let speed = bound(window.rate, 1.0, 0.5, 2.0);
        let gain = bound(window.gain, 1.0, 0.0, 4.0) as f32;
        let ramp = (bound(window.fade, 0.02, 0.001, 8.0) * rate)
            .round()
            .max(1.0) as usize;
        let first = (window.at * rate).round() as usize;
        let from = bound(window.source_start, 0.0, -60.0, frames as f64 / rate) * rate;
        let count = ((window.duration * rate).floor() as usize).min(length.saturating_sub(first));
        for frame in 0..count {
            let fade_in = if frame < ramp {
                half_cosine(frame as f32 / ramp as f32)
            } else {
                1.0
            };
            let rem = count - 1 - frame;
            let fade_out = if rem < ramp {
                half_cosine(rem as f32 / ramp as f32)
            } else {
                1.0
            };
            let edge = fade_in * fade_out;
            let position = from + frame as f64 * speed;
            for channel in 0..2 {
                target[(first + frame) * 2 + channel] +=
                    read(audio, source, position, channel) * gain * edge;
            }
        }
    }
    // Split attack (0.5 ms half-cosine) from release (4 ms half-cosine) so
    // drum kicks, snares and hats keep their full transient snap.
    let attack_ramp = (rate * 0.0005).round().max(1.0) as usize;
    let release_ramp = (rate * 0.004).round().max(1.0) as usize;
    // When each lane strikes next, so a slice's release runs only as far as
    // the lane is free.
    let mut lanes: std::collections::HashMap<usize, Vec<f64>> = std::collections::HashMap::new();
    for hit in &programme.hits {
        lanes.entry(hit.layer).or_default().push(hit.at);
    }
    for ats in lanes.values_mut() {
        ats.sort_by(|a, b| a.total_cmp(b));
    }
    let find_pad = |index: usize| {
        input
            .pads
            .iter()
            .find(|pad| pad.index == Some(index))
            .or_else(|| input.pads.get(index).filter(|pad| pad.index.is_none()))
    };
    for hit in &programme.hits {
        let Some(pad) = find_pad(hit.pad) else {
            continue;
        };
        if !hit.at.is_finite() || hit.at < 0.0 || hit.at >= programme.duration {
            continue;
        }
        let source = hit.source.unwrap_or(pad.source);
        let target = if source.is_vocal() {
            if vocal.is_empty() {
                vocal.resize(length * 2, 0.0);
            }
            &mut vocal
        } else if fx.music.contains(&hit.pad) {
            &mut music
        } else {
            &mut out
        };
        let speed = bound(pad.rate, 1.0, 0.1, 8.0) * bound(hit.rate, 1.0, 0.5, 2.0);
        let end = pad.start_frame.saturating_add(pad.frame_count).min(frames);
        let from = pad.start_frame.saturating_add(
            (bound(hit.offset, 0.0, 0.0, 0.99) * pad.frame_count as f64).round() as usize,
        );
        let first = (hit.at * rate).round() as usize;
        let available =
            (end.saturating_sub(from.saturating_add(1)) as f64 / speed).floor() as usize;
        let gated = (bound(hit.duration, 0.0, 0.0, 60.0) * rate).floor() as usize;
        // A slice keeps its last syllable: a gate that reaches the slice's
        // beat runs on into the voice's release, as far as the lane is free.
        let release = bound(pad.release, 1.0, 1.0, 1.5);
        let gated = if release > 1.0 {
            let nominal = (pad.frame_count as f64 / release / speed).round() as usize;
            let tail = (pad.frame_count as f64 / speed) as usize - nominal;
            if tail > 0 && gated + release_ramp * 2 >= nominal {
                let free = lanes
                    .get(&hit.layer)
                    .and_then(|ats| ats.iter().copied().find(|&at| at > hit.at + 1e-6))
                    .map_or(usize::MAX, |at| ((at - hit.at) * rate) as usize)
                    .saturating_sub(release_ramp);
                (gated + tail).min(free.max(gated))
            } else {
                gated
            }
        } else {
            gated
        };
        // A gate that ends before its sample does fades over the release ramp
        // past the gate, so consecutive slices crossfade instead of dipping.
        let (body, count) = if gated + release_ramp <= available {
            (gated, gated + release_ramp)
        } else {
            (available.saturating_sub(release_ramp), available)
        };
        let count = count.min(length.saturating_sub(first));
        let gain = (bound(hit.gain, 0.0, 0.0, 1.0) * bound(hit.velocity, 0.0, 0.0, 1.0)) as f32;
        let sent = if has_reverb {
            bound(hit.send, 0.0, 0.0, 1.0) as f32
        } else {
            0.0
        };
        if sent > 0.0 && send.is_empty() {
            send.resize(length * 2, 0.0);
        }
        for frame in 0..count {
            let position = from as f64 + frame as f64 * speed;
            let attack = if frame < attack_ramp {
                half_cosine(frame as f32 / attack_ramp as f32)
            } else {
                1.0
            };
            let release_env = if frame >= body {
                half_cosine(1.0 - ((frame - body) as f32 / release_ramp as f32).min(1.0))
            } else {
                1.0
            };
            let edge = attack * release_env;
            let wet = wet_at((first + frame) as f64 / rate);
            for channel in 0..2 {
                let value = read(audio, source, position, channel) * gain * wet * edge;
                target[(first + frame) * 2 + channel] += value;
                if sent > 0.0 {
                    send[(first + frame) * 2 + channel] += value * sent;
                }
            }
        }
    }
    for scratch in &fx.scratches {
        scratch_into(&mut out, audio, rate, scratch);
    }
    // The renderer sets the bed and the vocals against the beat it hears,
    // so a loud master and a quiet kit balance the same way.
    let beat_level = active_level(&out, rate);
    if let Some(balance) = fx.balance.filter(|db| db.is_finite()) {
        let level = active_level(&music, rate);
        if beat_level > 1e-6 && level > 1e-6 {
            let gain = (10f64.powf(balance.clamp(-40.0, 20.0) / 20.0) * beat_level / level) as f32;
            music.iter_mut().for_each(|value| *value *= gain);
        }
    }
    if !vocal.is_empty() {
        if let Some(balance) = fx.vocal_balance.filter(|db| db.is_finite()) {
            let reference = active_level(&music, rate).max(beat_level);
            let level = active_level(&vocal, rate);
            if reference > 1e-6 && level > 1e-6 {
                let gain =
                    (10f64.powf(balance.clamp(-40.0, 20.0) / 20.0) * reference / level) as f32;
                vocal.iter_mut().for_each(|value| *value *= gain);
            }
        }
    }
    filter_bus(&mut music, rate, &fx.filter);
    duck_bus(&mut music, rate, &fx.duck, &fx.kicks);
    if !vocal.is_empty() {
        vocal_duck(&mut music, &vocal, rate, &fx.vocal_duck);
        filter_bus(&mut vocal, rate, &fx.vocal_filter);
    }
    if !send.is_empty() {
        if let Some(decay) = fx.reverb.filter(|decay| decay.is_finite() && *decay > 0.0) {
            reverb(&mut send, rate, decay.clamp(0.2, 8.0));
            for (value, wet) in out.iter_mut().zip(&send) {
                *value += wet;
            }
        }
    }
    if vocal.is_empty() {
        for (value, tune) in out.iter_mut().zip(&music) {
            *value += tune;
        }
    } else {
        for ((value, tune), voice) in out.iter_mut().zip(&music).zip(&vocal) {
            *value += tune + voice;
        }
    }
    // A riser swells as it runs backwards into its landing point, with a
    // 2.5 ms cosine fade-out at the tip so it never clicks on the drop seam.
    let riser_fade = (rate * 0.0025).round().max(1.0) as usize;
    for riser in &fx.reverse {
        let Some(pad) = find_pad(riser.pad) else {
            continue;
        };
        if !riser.at.is_finite() || !riser.duration.is_finite() || riser.at < 0.0 {
            continue;
        }
        let first = (riser.at * rate).round() as usize;
        let end = pad.start_frame.saturating_add(pad.frame_count).min(frames);
        let count = ((riser.duration.clamp(0.0, 4.0) * rate) as usize)
            .min(end.saturating_sub(pad.start_frame))
            .min(length.saturating_sub(first));
        let gain = bound(riser.gain, 0.0, 0.0, 1.0) as f32;
        for frame in 0..count {
            let swell = ((frame + 1) as f32 / count as f32).powi(2);
            let rem = count - 1 - frame;
            let tail_env = if rem < riser_fade {
                half_cosine(rem as f32 / riser_fade as f32)
            } else {
                1.0
            };
            let source = end - 1 - frame;
            for channel in 0..2 {
                out[(first + frame) * 2 + channel] +=
                    audio.sample(pad.source, source, channel) * gain * swell * tail_env;
            }
        }
    }
    if let Some([from, to]) = fx.stop {
        tape_stop(&mut out, rate, from, to);
    }
    let gate_ramp = (rate * 0.003).round().max(1.0) as f64;
    for gap in &fx.gaps {
        if !gap[0].is_finite() || !gap[1].is_finite() || gap[1] <= gap[0] {
            continue;
        }
        let (from, to) = (
            (gap[0] * rate) as usize,
            ((gap[1] * rate) as usize).min(length),
        );
        let lead = from.saturating_sub(gate_ramp as usize);
        for frame in lead..to {
            let level = if frame < from {
                half_cosine(((from - frame) as f64 / gate_ramp) as f32)
            } else if frame + gate_ramp as usize >= to {
                half_cosine((1.0 - ((to - frame) as f64 / gate_ramp)) as f32)
            } else {
                0.0
            };
            out[frame * 2] *= level;
            out[frame * 2 + 1] *= level;
        }
    }
    let mut peak = 0.0_f32;
    if fx.master {
        // A 10 Hz high-pass removes DC without a step where the mix falls silent.
        let pole = (-std::f64::consts::TAU * 10.0 / rate).exp() as f32;
        let (mut previous, mut held) = ([0.0_f32; 2], [0.0_f32; 2]);
        for frame in out.chunks_exact_mut(2) {
            for channel in 0..2 {
                let input = frame[channel];
                held[channel] = input - previous[channel] + pole * held[channel];
                previous[channel] = input;
                frame[channel] = held[channel];
            }
        }
    } else {
        let mut means = [0.0_f64; 2];
        for frame in out.chunks_exact(2) {
            for channel in 0..2 {
                means[channel] += f64::from(frame[channel]) / length as f64;
            }
        }
        for (index, value) in out.iter_mut().enumerate() {
            *value -= means[index % 2] as f32;
        }
    }
    for value in &out {
        peak = peak.max(value.abs());
    }
    let gain = if fx.master {
        master(&mut out, rate);
        1.0
    } else if peak > 0.92 {
        0.92 / peak
    } else {
        1.0
    };
    let tail = (rate * 0.08).round().max(1.0) as usize;
    for (index, frame) in out.chunks_exact_mut(2).enumerate() {
        let open = if index < attack_ramp {
            half_cosine(index as f32 / attack_ramp as f32)
        } else {
            1.0
        };
        let rem = length - 1 - index;
        let close = if rem < tail {
            half_cosine(rem as f32 / tail as f32)
        } else {
            1.0
        };
        let fade = gain * open * close;
        for value in frame {
            *value *= fade;
        }
    }
    Ok(out)
}

/// A resonant two-pole low-pass (Cytomic / Zavalishin TPT trapezoidal SVF)
/// swept between the cutoff points on an exponential path. Unconditionally
/// stable up to Nyquist and smoothly crossfaded to dry bypass with zero pop.
fn filter_bus(bus: &mut [f32], rate: f64, points: &[[f64; 2]]) {
    if points.is_empty() {
        return;
    }
    let mut sorted: Vec<[f64; 2]> = points
        .iter()
        .copied()
        .filter(|p| p[0].is_finite() && p[1].is_finite())
        .collect();
    if sorted.is_empty() {
        return;
    }
    sorted.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let frames = bus.len() / 2;
    if frames == 0 {
        return;
    }
    let open_start = (0.36 * rate).min(14_000.0);
    let open_end = (0.46 * rate).min(19_500.0).max(open_start + 100.0);
    let mut cursor = 0usize;
    let target_cutoff = |seconds: f64, cursor: &mut usize| -> f64 {
        while *cursor + 1 < sorted.len() && sorted[*cursor + 1][0] <= seconds {
            *cursor += 1;
        }
        let hz = if seconds <= sorted[0][0] {
            sorted[0][1]
        } else if *cursor + 1 >= sorted.len() {
            sorted.last().unwrap()[1]
        } else {
            let (a, b) = (sorted[*cursor], sorted[*cursor + 1]);
            let t = ((seconds - a[0]) / (b[0] - a[0]).max(1e-6)).clamp(0.0, 1.0);
            (a[1].max(20.0).ln() * (1.0 - t) + b[1].max(20.0).ln() * t).exp()
        };
        hz.clamp(40.0, 20_000.0)
    };
    // Smooth log-cutoff with a 2 ms time constant so even instantaneous point
    // jumps in automation never click.
    let mut log_hz = target_cutoff(0.0, &mut cursor).ln();
    let smooth_alpha = 1.0 - (-16.0 / (rate * 0.002)).exp();
    let mut ic1 = [0.0_f64; 2];
    let mut ic2 = [0.0_f64; 2];
    let (mut a1, mut a2, mut a3, mut wet) = (0.0_f64, 0.0_f64, 0.0_f64, 1.0_f64);
    for frame in 0..frames {
        if frame % 16 == 0 {
            let target = target_cutoff(frame as f64 / rate, &mut cursor).ln();
            if frame == 0 {
                log_hz = target;
            } else {
                log_hz += (target - log_hz) * smooth_alpha;
            }
            let hz = log_hz.exp();
            let fc = hz.min(open_end);
            let open_t = ((hz - open_start) / (open_end - open_start)).clamp(0.0, 1.0);
            wet = 0.5 + 0.5 * (std::f64::consts::PI * open_t).cos();
            // Subtle sweep resonance (Q ≈ 1.11) relaxing gently toward Butterworth
            // near Nyquist so the sweep opens cleanly without harshness.
            let k = 0.9 + (std::f64::consts::SQRT_2 - 0.9) * open_t;
            let g = (std::f64::consts::PI * fc / rate).tan();
            a1 = 1.0 / (1.0 + g * (g + k));
            a2 = g * a1;
            a3 = g * a2;
        }
        // Keep SVF states warm even when wet == 0 so re-closing the filter at a
        // break or release never produces a transient pop.
        for channel in 0..2 {
            let v0 = f64::from(bus[frame * 2 + channel]);
            let v3 = v0 - ic2[channel];
            let v1 = a1 * ic1[channel] + a2 * v3;
            let v2 = ic2[channel] + a2 * ic1[channel] + a3 * v3;
            ic1[channel] = 2.0 * v1 - ic1[channel];
            ic2[channel] = 2.0 * v2 - ic2[channel];
            bus[frame * 2 + channel] = (v0 + wet * (v2 - v0)) as f32;
        }
    }
}

/// Each kick pulls the music bus down by `depth` and lets it back up over a
/// beat's worth of release: the pump that makes the drop breathe. Uses
/// monotonic cursors, a multiplicative decay recurrence, and smoothed span
/// boundaries so there are no clicks or per-sample searches/exponentials.
fn duck_bus(bus: &mut [f32], rate: f64, spans: &[[f64; 3]], kicks: &[f64]) {
    if spans.is_empty() || kicks.is_empty() {
        return;
    }
    let frames = bus.len() / 2;
    let mut sorted_spans: Vec<(usize, usize, f64)> = spans
        .iter()
        .filter(|s| s[0].is_finite() && s[1].is_finite() && s[2].is_finite() && s[1] > s[0])
        .map(|s| {
            (
                (s[0].max(0.0) * rate).round() as usize,
                ((s[1].max(0.0) * rate).round() as usize).min(frames),
                s[2].clamp(0.0, 0.9),
            )
        })
        .filter(|(from, to, _)| to > from)
        .collect();
    if sorted_spans.is_empty() {
        return;
    }
    sorted_spans.sort_by_key(|s| s.0);
    let mut kick_frames: Vec<usize> = kicks
        .iter()
        .copied()
        .filter(|k| k.is_finite() && *k >= 0.0)
        .map(|k| (k * rate).round() as usize)
        .collect();
    if kick_frames.is_empty() {
        return;
    }
    kick_frames.sort_unstable();
    let attack_frames = (rate * 0.006).round().max(1.0) as usize;
    let attack_step = 1.0 / attack_frames as f64;
    let release_decay = (-1.0 / (rate * 0.16)).exp();
    let depth_alpha = 1.0 - (-1.0 / (rate * 0.004)).exp();
    let mut span_idx = 0usize;
    let mut kick_idx = 0usize;
    let mut attack_left = 0usize;
    let mut shape = 0.0_f64;
    let mut active_depth = 0.0_f64;
    for frame in 0..frames {
        while span_idx < sorted_spans.len() && frame >= sorted_spans[span_idx].1 {
            span_idx += 1;
        }
        let target_depth = if span_idx < sorted_spans.len() && frame >= sorted_spans[span_idx].0 {
            sorted_spans[span_idx].2
        } else {
            0.0
        };
        active_depth += (target_depth - active_depth) * depth_alpha;
        while kick_idx < kick_frames.len() && kick_frames[kick_idx] <= frame {
            attack_left = attack_frames;
            kick_idx += 1;
        }
        if attack_left > 0 {
            shape = (shape + attack_step).min(1.0);
            attack_left -= 1;
        } else {
            shape *= release_decay;
        }
        if active_depth > 1e-6 && shape > 1e-6 {
            let level = (1.0 - active_depth * shape) as f32;
            bus[frame * 2] *= level;
            bus[frame * 2 + 1] *= level;
        }
    }
}

/// The vocals pull the music bus down by up to `depth` while they sound, with
/// a fast attack, phrase-length release, and smoothed span boundaries.
fn vocal_duck(bus: &mut [f32], vocals: &[f32], rate: f64, spans: &[[f64; 3]]) {
    if spans.is_empty() || vocals.is_empty() {
        return;
    }
    let reference = active_level(vocals, rate);
    if reference <= 1e-6 {
        return;
    }
    let frames = bus.len() / 2;
    let mut sorted_spans: Vec<(usize, usize, f64)> = spans
        .iter()
        .filter(|s| s[0].is_finite() && s[1].is_finite() && s[2].is_finite() && s[1] > s[0])
        .map(|s| {
            (
                (s[0].max(0.0) * rate).round() as usize,
                ((s[1].max(0.0) * rate).round() as usize).min(frames),
                s[2].clamp(0.0, 0.9),
            )
        })
        .filter(|(from, to, _)| to > from)
        .collect();
    if sorted_spans.is_empty() {
        return;
    }
    sorted_spans.sort_by_key(|s| s.0);
    let attack = 1.0 - (-1.0 / (rate * 0.008)).exp();
    let release = 1.0 - (-1.0 / (rate * 0.22)).exp();
    let depth_alpha = 1.0 - (-1.0 / (rate * 0.004)).exp();
    let inv_ref = 1.0 / (reference * 2.0);
    let mut envelope = 0.0_f64;
    let mut active_depth = 0.0_f64;
    let mut span_idx = 0usize;
    for frame in 0..frames {
        let level =
            f64::from(vocals[frame * 2].abs().max(vocals[frame * 2 + 1].abs())) * inv_ref;
        envelope += (level.min(1.0) - envelope) * if level > envelope { attack } else { release };
        while span_idx < sorted_spans.len() && frame >= sorted_spans[span_idx].1 {
            span_idx += 1;
        }
        let target_depth = if span_idx < sorted_spans.len() && frame >= sorted_spans[span_idx].0 {
            sorted_spans[span_idx].2
        } else {
            0.0
        };
        active_depth += (target_depth - active_depth) * depth_alpha;
        if active_depth > 1e-6 {
            let gain = (1.0 - active_depth * envelope) as f32;
            bus[frame * 2] *= gain;
            bus[frame * 2 + 1] *= gain;
        }
    }
}

/// Where the hand has moved the record, in seconds from the held point,
/// and whether the fader is open, `t` seconds into a scratch.
fn scratch_motion(scratch: &Scratch, t: f64) -> (f64, bool) {
    let period = scratch.period.max(0.02);
    let phase = (t / period).fract();
    let depth = scratch.depth.clamp(0.0, 2.0);
    let stroke = depth * (1.0 - (std::f64::consts::TAU * phase).cos()) / 2.0;
    match scratch.kind {
        ScratchKind::Baby => (stroke, true),
        ScratchKind::Forward => (stroke, phase < 0.5),
        // The fader closes just before the turn, so each stroke chirps.
        ScratchKind::Chirp => (stroke, phase < 0.42),
        ScratchKind::Transformer => {
            let push = depth * t / scratch.duration.max(0.05);
            (push, ((t / (period / 4.0)) as usize).is_multiple_of(2))
        }
        ScratchKind::Backspin => {
            let u = (t / scratch.duration.max(0.05)).clamp(0.0, 1.0);
            (-depth * 6.0 * (1.0 - (1.0 - u).powi(3)), true)
        }
    }
}

fn scratch_into(out: &mut [f32], audio: &Audio, rate: f64, scratch: &Scratch) {
    if !scratch.at.is_finite()
        || !scratch.duration.is_finite()
        || !scratch.source_start.is_finite()
        || scratch.at < 0.0
        || scratch.duration <= 0.0
    {
        return;
    }
    let length = out.len() / 2;
    let first = (scratch.at * rate).round() as usize;
    let count = ((scratch.duration.min(8.0) * rate) as usize).min(length.saturating_sub(first));
    let source = scratch.source.unwrap_or_default();
    let gain = bound(scratch.gain, 0.0, 0.0, 1.5) as f32;
    // The fader moves fast but not instantly: 1.5 ms either way.
    let fader = 1.0 - (-1.0 / (rate * 0.0015)).exp() as f32;
    let mut open = 0.0_f32;
    for frame in 0..count {
        let t = frame as f64 / rate;
        let (moved, gate) = scratch_motion(scratch, t);
        open += ((if gate { 1.0 } else { 0.0 }) - open) * fader;
        let tail = if scratch.kind == ScratchKind::Backspin {
            1.0 - (t / scratch.duration).clamp(0.0, 1.0) as f32
        } else {
            let left = (count - frame) as f32 / (rate as f32 * 0.004);
            left.min(1.0)
        };
        let position = (scratch.source_start + moved) * rate;
        for channel in 0..2 {
            out[(first + frame) * 2 + channel] +=
                read(audio, source, position, channel) * gain * open * tail;
        }
    }
}

/// A lush, sample-rate-invariant plate-like stereo reverb: 160 Hz HPF on the
/// send to keep sub bass tight, eight damped comb filters into two all-passes
/// per side with light L/R diffusion cross-coupling, written in-place.
fn reverb(bus: &mut [f32], rate: f64, decay: f64) {
    const COMBS: [f64; 4] = [0.0297, 0.0371, 0.0411, 0.0437];
    const PASSES: [f64; 2] = [0.005, 0.0017];
    let frames = bus.len() / 2;
    if frames == 0 {
        return;
    }
    // Sample-rate-invariant high-frequency comb damping (~6.5 kHz warm plate).
    let damp_hz = 6500.0_f64.min(rate * 0.42);
    let damping = (-std::f64::consts::TAU * damp_hz / rate).exp() as f32;
    // ~160 Hz 1-pole high-pass on the send so kicks/sub stay clean and punchy.
    let hpf_pole = (-std::f64::consts::TAU * 160.0 / rate).exp() as f32;
    let hpf_gain = 0.5 * (1.0 + hpf_pole);
    let mut hpf_prev = [0.0_f32; 2];
    let mut hpf_held = [0.0_f32; 2];

    let mut lines: [Vec<(Vec<f32>, usize, f32, f32)>; 2] = std::array::from_fn(|channel| {
        let spread = 1.0 + channel as f64 * 0.023;
        COMBS
            .iter()
            .map(|seconds| {
                let delay = ((seconds * spread * rate) as usize).max(1);
                let feedback = 10f64.powf(-3.0 * seconds * spread / decay) as f32;
                (vec![0.0_f32; delay], 0, feedback, 0.0_f32)
            })
            .collect()
    });
    let mut passes: [Vec<(Vec<f32>, usize)>; 2] = std::array::from_fn(|channel| {
        let spread = 1.0 + channel as f64 * 0.023;
        PASSES
            .iter()
            .map(|seconds| (vec![0.0_f32; ((seconds * spread * rate) as usize).max(1)], 0))
            .collect()
    });

    for frame in 0..frames {
        let mut hp = [0.0_f32; 2];
        for channel in 0..2 {
            let x = bus[frame * 2 + channel];
            let y = hpf_gain * (x - hpf_prev[channel]) + hpf_pole * hpf_held[channel];
            hpf_prev[channel] = x;
            hpf_held[channel] = y;
            hp[channel] = y;
        }
        // Light L/R send cross-coupling for natural stereo bloom.
        let comb_in = [
            hp[0] * 0.88 + hp[1] * 0.12,
            hp[1] * 0.88 + hp[0] * 0.12,
        ];
        let mut stage1 = [0.0_f32; 2];
        for channel in 0..2 {
            let input = comb_in[channel];
            let mut sum = 0.0_f32;
            for (line, at, feedback, store) in &mut lines[channel] {
                let output = line[*at];
                *store = output * (1.0 - damping) + *store * damping;
                line[*at] = input + *store * *feedback;
                *at += 1;
                if *at >= line.len() {
                    *at = 0;
                }
                sum += output;
            }
            let value = sum * 0.25;
            let (line, at) = &mut passes[channel][0];
            let delayed = line[*at];
            let output = delayed - value * 0.7;
            line[*at] = value + delayed * 0.7;
            *at += 1;
            if *at >= line.len() {
                *at = 0;
            }
            stage1[channel] = output;
        }
        // Light cross-coupled diffusion into the second all-pass stage.
        let coupled = [
            stage1[0] * 0.86 + stage1[1] * 0.14,
            stage1[1] * 0.86 + stage1[0] * 0.14,
        ];
        for channel in 0..2 {
            let value = coupled[channel];
            let (line, at) = &mut passes[channel][1];
            let delayed = line[*at];
            let output = delayed - value * 0.7;
            line[*at] = value + delayed * 0.7;
            *at += 1;
            if *at >= line.len() {
                *at = 0;
            }
            bus[frame * 2 + channel] = output;
        }
    }
}

/// The mix slows to a halt, as a turntable does when its motor is cut:
/// playback speed falls from one to zero across the span, and the pitch
/// falls with it, using 4-point Hermite cubic interpolation.
fn tape_stop(out: &mut [f32], rate: f64, from: f64, to: f64) {
    if !from.is_finite() || !to.is_finite() || to <= from || from < 0.0 {
        return;
    }
    let frames = out.len() / 2;
    let start = ((from * rate) as usize).min(frames);
    let end = ((to * rate) as usize).min(frames);
    let span_frames = end.saturating_sub(start);
    if span_frames < 2 {
        return;
    }
    let span = span_frames as f64;
    let source: Vec<f32> = out[start * 2..end * 2].to_vec();
    let mut position = 0.0_f64;
    for frame in start..end {
        let progress = (frame - start) as f64 / span;
        let speed = (1.0 - progress).powf(1.6);
        let at = position.floor() as usize;
        let fraction = (position - at as f64) as f32;
        let fade = (1.0 - progress.powi(3)) as f32;
        for channel in 0..2 {
            let sample = if at + 1 >= span_frames {
                0.0
            } else {
                let y0 = source[at.saturating_sub(1) * 2 + channel];
                let y1 = source[at * 2 + channel];
                let y2 = source[(at + 1) * 2 + channel];
                let y3 = source[(at + 2).min(span_frames - 1) * 2 + channel];
                hermite4(y0, y1, y2, y3, fraction)
            };
            out[frame * 2 + channel] = sample * fade;
        }
        position += speed;
    }
}

#[derive(Clone, Copy)]
struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1: [f64; 2],
    z2: [f64; 2],
}

impl Biquad {
    fn new(b0: f64, b1: f64, b2: f64, a1: f64, a2: f64) -> Self {
        Self {
            b0,
            b1,
            b2,
            a1,
            a2,
            z1: [0.0; 2],
            z2: [0.0; 2],
        }
    }

    #[inline]
    fn process(&mut self, channel: usize, x: f64) -> f64 {
        let y = self.b0 * x + self.z1[channel];
        self.z1[channel] = self.b1 * x - self.a1 * y + self.z2[channel];
        self.z2[channel] = self.b2 * x - self.a2 * y;
        y
    }
}

/// ITU-R BS.1770 2-stage K-weighted loudness energy (70th percentile of
/// active 400 ms blocks), so sub-heavy tracks level naturally by perceived
/// loudness rather than unweighted sub energy.
fn k_weighted_loud_energy(out: &[f32], rate: f64) -> Option<f64> {
    let frames = out.len() / 2;
    if frames == 0 {
        return None;
    }
    // Stage 1: Acoustic head model high-shelf (+4 dB @ 1681.97 Hz)
    let f_shelf = 1681.974450955533_f64.min(rate * 0.45);
    let q_shelf = 0.7071752369554196_f64;
    let vh = 10f64.powf(3.999843853973347 / 20.0);
    let vb = vh.powf(0.4996667741545416);
    let ks = (std::f64::consts::PI * f_shelf / rate).tan();
    let a0s = 1.0 + ks / q_shelf + ks * ks;
    let mut shelf = Biquad::new(
        (vh + vb * ks / q_shelf + ks * ks) / a0s,
        2.0 * (ks * ks - vh) / a0s,
        (vh - vb * ks / q_shelf + ks * ks) / a0s,
        2.0 * (ks * ks - 1.0) / a0s,
        (1.0 - ks / q_shelf + ks * ks) / a0s,
    );
    // Stage 2: RLB high-pass filter (38.14 Hz)
    let f_hp = 38.13547087602444_f64.min(rate * 0.45);
    let q_hp = 0.5003270373238773_f64;
    let kh = (std::f64::consts::PI * f_hp / rate).tan();
    let a0h = 1.0 + kh / q_hp + kh * kh;
    let mut hpf = Biquad::new(
        1.0 / a0h,
        -2.0 / a0h,
        1.0 / a0h,
        2.0 * (kh * kh - 1.0) / a0h,
        (1.0 - kh / q_hp + kh * kh) / a0h,
    );
    let block = ((rate * 0.4) as usize).max(1);
    let mut levels = Vec::with_capacity(frames.div_ceil(block));
    let mut block_sum = 0.0_f64;
    let mut block_count = 0usize;
    for frame in 0..frames {
        let l = hpf.process(0, shelf.process(0, f64::from(out[frame * 2])));
        let r = hpf.process(1, shelf.process(1, f64::from(out[frame * 2 + 1])));
        block_sum += l * l + r * r;
        block_count += 1;
        if block_count == block || frame + 1 == frames {
            let energy = block_sum / block_count as f64;
            if energy > 1e-7 {
                levels.push(energy);
            }
            block_sum = 0.0;
            block_count = 0;
        }
    }
    if levels.is_empty() {
        return None;
    }
    levels.sort_by(f64::total_cmp);
    Some(levels[levels.len() * 7 / 10])
}

/// 15-tap Blackman-windowed symmetric half-band FIR odd taps (indices ±1, ±3, ±5, ±7),
/// normalised so `2 * sum(taps) == 0.5` for exact unity DC gain with centre tap 0.5.
fn halfband_taps() -> [f32; 4] {
    let mut raw = [0.0_f64; 4];
    let mut sum = 0.0_f64;
    for (i, &n) in [1_i32, 3, 5, 7].iter().enumerate() {
        let nf = f64::from(n);
        let sinc = if i % 2 == 0 { 1.0 } else { -1.0 } / (std::f64::consts::PI * nf);
        let w = 0.42
            + 0.5 * (std::f64::consts::PI * nf / 8.0).cos()
            + 0.08 * (2.0 * std::f64::consts::PI * nf / 8.0).cos();
        raw[i] = sinc * w;
        sum += raw[i];
    }
    let scale = 0.25 / sum;
    [
        (raw[0] * scale) as f32,
        (raw[1] * scale) as f32,
        (raw[2] * scale) as f32,
        (raw[3] * scale) as f32,
    ]
}

/// Apply `soft_clip` at 2× oversampling with a zero-phase half-band FIR filter
/// so nonlinear saturation harmonics do not alias back into the audio band.
fn soft_clip_oversampled_2x(out: &mut [f32]) {
    let frames = out.len() / 2;
    if frames == 0 {
        return;
    }
    const BLOCK: usize = 4096;
    const HALO: usize = 8;
    let c = halfband_taps();
    let mut src = vec![0.0_f32; BLOCK + HALO * 2];
    let mut even = vec![0.0_f32; BLOCK + HALO * 2];
    let mut odd = vec![0.0_f32; BLOCK + HALO * 2];
    for channel in 0..2 {
        let mut prev_halo = [0.0_f32; HALO];
        let mut start = 0usize;
        while start < frames {
            let count = (frames - start).min(BLOCK);
            let total = count + HALO * 2;
            src[..HALO].copy_from_slice(&prev_halo);
            for i in 0..count {
                src[HALO + i] = out[(start + i) * 2 + channel];
            }
            for i in 0..HALO {
                let idx = start + count + i;
                src[HALO + count + i] = if idx < frames {
                    out[idx * 2 + channel]
                } else {
                    0.0
                };
            }
            // Save pre-clip trailing halo for the next block before writing back.
            for i in 0..HALO {
                prev_halo[i] = src[count + i];
            }
            // Fast path: if every sample in the block + halo is well below the
            // 0.7 soft-clip knee (accounting for ~1.28x half-band overshoot),
            // `soft_clip` is the exact identity function on all 2x samples.
            let block_peak = src[..total]
                .iter()
                .fold(0.0_f32, |peak, &v| peak.max(v.abs()));
            if block_peak <= 0.54 {
                start += count;
                continue;
            }
            // Upsample 2× and apply soft_clip at even (n) and odd (n + 0.5) sites.
            // Downsampling only reads even[HALO..HALO+count] and
            // odd[HALO-4..HALO+count+3], where n - 3 >= 1 and n + 4 < total.
            for n in HALO..(HALO + count) {
                even[n] = soft_clip(src[n]);
            }
            for n in (HALO - 4)..(HALO + count + 3) {
                let interp = 2.0
                    * (c[0] * (src[n] + src[n + 1])
                        + c[1] * (src[n - 1] + src[n + 2])
                        + c[2] * (src[n - 2] + src[n + 3])
                        + c[3] * (src[n - 3] + src[n + 4]));
                odd[n] = soft_clip(interp);
            }
            // Downsample 2× back to base rate with exact zero-phase alignment.
            for i in 0..count {
                let n = HALO + i;
                let y = 0.5 * even[n]
                    + c[0] * (odd[n - 1] + odd[n])
                    + c[1] * (odd[n - 2] + odd[n + 1])
                    + c[2] * (odd[n - 3] + odd[n + 2])
                    + c[3] * (odd[n - 4] + odd[n + 3]);
                out[(start + i) * 2 + channel] = y;
            }
            start += count;
        }
    }
}

/// Loudness, glue and a true-peak ceiling for a clip heard next to other clips.
/// K-weighted LUFS (ITU-R BS.1770) sets the level, a soft-knee RMS bus
/// compressor glues the mix while preserving drum punch, 2× oversampled soft
/// saturation rounds peaks without aliasing, and a 4-tap true-peak lookahead
/// limiter holds every sample and inter-sample peak under -1 dBTP.
fn master(out: &mut [f32], rate: f64) {
    let frames = out.len() / 2;
    if frames == 0 {
        return;
    }
    let Some(loud_energy) = k_weighted_loud_energy(out, rate) else {
        return;
    };
    // Target -9.5 LUFS (BS.1770 energy before glue compression & makeup).
    let target_energy = 10f64.powf((-9.5 + 0.691) / 10.0);
    let pre = (target_energy / loud_energy.max(1e-12))
        .sqrt()
        .clamp(0.25, 16.0) as f32;
    // Soft-knee RMS bus compressor: slower attack preserves kick/snare snap.
    let threshold_db = -12.0_f64;
    let knee_db = 6.0_f64;
    let half_knee = knee_db * 0.5;
    let ratio = 2.5_f64;
    let slope = 1.0 - 1.0 / ratio;
    let attack = (-1.0 / (rate * 0.012)).exp();
    let release = (-1.0 / (rate * 0.16)).exp();
    let makeup = 1.22_f32;
    let mut power_env = 0.0_f64;
    for frame in 0..frames {
        let (l, r) = (out[frame * 2] * pre, out[frame * 2 + 1] * pre);
        let power = 0.5 * (f64::from(l) * f64::from(l) + f64::from(r) * f64::from(r));
        let coeff = if power > power_env { attack } else { release };
        power_env = power + coeff * (power_env - power);
        let rms = power_env.sqrt();
        let gain = if rms > 1e-6 {
            let db = 20.0 * rms.log10();
            let over = db - threshold_db;
            let gr_db = if over <= -half_knee {
                0.0
            } else if over < half_knee {
                let x = over + half_knee;
                slope * (x * x) / (2.0 * knee_db)
            } else {
                slope * over
            };
            10f64.powf(-gr_db / 20.0) as f32
        } else {
            1.0
        };
        let scale = gain * makeup;
        out[frame * 2] = l * scale;
        out[frame * 2 + 1] = r * scale;
    }
    soft_clip_oversampled_2x(out);
    // 4-tap true-peak lookahead limiter (-1 dBTP ceiling).
    let ceiling = 0.891_f32;
    // Maximum Lebesgue constant of 4-point Hermite cubic on [0, 1] is 1.25,
    // so if all 4 surrounding taps are <= ceiling / 1.25, no inter-sample peak
    // can exceed `ceiling`.
    let isp_guard = ceiling * 0.79;
    let lookahead = ((rate * 0.004) as usize).max(1);
    let mut needed = vec![1.0_f32; frames];
    for frame in 0..frames {
        let mut tp = out[frame * 2].abs().max(out[frame * 2 + 1].abs());
        if frame + 1 < frames {
            let i0 = frame.saturating_sub(1) * 2;
            let i1 = frame * 2;
            let i2 = (frame + 1) * 2;
            let i3 = (frame + 2).min(frames - 1) * 2;
            for ch in 0..2 {
                let (y0, y1, y2, y3) = (out[i0 + ch], out[i1 + ch], out[i2 + ch], out[i3 + ch]);
                if y0.abs().max(y1.abs()).max(y2.abs()).max(y3.abs()) > isp_guard {
                    tp = tp
                        .max(hermite4(y0, y1, y2, y3, 0.25).abs())
                        .max(hermite4(y0, y1, y2, y3, 0.5).abs())
                        .max(hermite4(y0, y1, y2, y3, 0.75).abs());
                }
            }
        }
        if tp > ceiling {
            let req = ceiling / tp;
            needed[frame] = needed[frame].min(req);
            if frame + 1 < frames {
                needed[frame + 1] = needed[frame + 1].min(req);
            }
            if frame + 2 < frames {
                needed[frame + 2] = needed[frame + 2].min(req);
            }
        }
    }
    // Hold the lowest gain over the lookahead, then approach it linearly
    // from ahead of the peak, then recover over the release.
    let mut window = std::collections::VecDeque::<usize>::new();
    let mut held = vec![1.0_f32; frames];
    for frame in (0..frames).rev() {
        while window
            .back()
            .is_some_and(|&last| needed[last] >= needed[frame])
        {
            window.pop_back();
        }
        window.push_back(frame);
        while window
            .front()
            .is_some_and(|&first| first > frame + lookahead)
        {
            window.pop_front();
        }
        held[frame] = needed[*window.front().unwrap()];
    }
    let step = 1.0 / lookahead as f32;
    for frame in (0..frames.saturating_sub(1)).rev() {
        held[frame] = held[frame].min(held[frame + 1] + step);
    }
    let recover = (1.0 - (-1.0 / (rate * 0.06)).exp()) as f32;
    let mut gain = 1.0_f32;
    for frame in 0..frames {
        gain = if held[frame] < gain {
            held[frame]
        } else {
            gain + (held[frame] - gain) * recover
        };
        out[frame * 2] *= gain;
        out[frame * 2 + 1] *= gain;
    }
}

fn soft_clip(value: f32) -> f32 {
    let knee = 0.7;
    let magnitude = value.abs();
    if magnitude <= knee {
        value
    } else {
        let over = (magnitude - knee) / (1.0 - knee);
        value.signum() * (knee + (1.0 - knee) * over.tanh())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn analysis_with(energy: Vec<f64>) -> Analysis {
        Analysis {
            duration: energy.len() as f64 / 20.0,
            bpm: 120.0,
            beat_offset: 0.0,
            energy_fps: 20.0,
            energy,
            profile: SourceProfile::default(),
            vocal_energy: Vec::new(),
            stems: false,
        }
    }

    #[test]
    fn tune_phrases_are_substantial_and_bar_aligned() {
        // Two loud six-second statements with a quiet five-second gap.
        let mut energy = vec![0.05; 20 * 24];
        for frame in (40..=160).chain(280..=400) {
            energy[frame] = 0.6;
        }
        let analysis = analysis_with(energy);
        let phrases = tune_phrases(&analysis, 2.0, 0.0);
        assert_eq!(phrases.len(), 2, "the two loud passages are two phrases");
        for (at, length) in &phrases {
            assert!(*length >= 4.0 - 1e-9, "a phrase is at least two bars");
            assert!(
                (*at - at.round()).abs() < 1e-9,
                "phrases sit on the bar grid"
            );
        }
    }

    #[test]
    fn tune_windows_open_on_the_hook_and_alternate_phrases() {
        let mut energy = vec![0.05; 20 * 24];
        for frame in (40..=160).chain(280..=400) {
            energy[frame] = 0.6;
        }
        let analysis = analysis_with(energy);
        let windows = tune_windows(&analysis, 15.0, 0.5, 2.0, 0.0, 0);
        assert!(windows.len() >= 2, "the tune is stated and answered");
        // Every window is a whole phrase, never a fragment.
        assert!(windows.iter().all(|w| w.duration >= 4.0 - 1e-9));
        assert!(windows
            .iter()
            .all(|w| w.at >= 0.0 && w.at + w.duration <= 15.0 + 1e-9));
        // It opens on a detected phrase, not the top of the source.
        assert!(windows[0].source_start > 0.5);
        // Call and response: the two phrases alternate rather than run on.
        assert_ne!(
            windows[0].source_start.round() as i64,
            windows[1].source_start.round() as i64
        );
    }

    #[test]
    fn a_placed_window_replaces_the_linear_source_pass() {
        let sample_rate = 8000u32;
        let frames = sample_rate as usize * 4;
        let mut samples = vec![0i16; frames * 2];
        for frame in 0..frames {
            let value = ((frame as f64 * 0.25).sin() * 12000.0) as i16;
            samples[frame * 2] = value;
            samples[frame * 2 + 1] = value;
        }
        let input = RenderInput {
            pads: Vec::new(),
            programme: Soundtrack {
                duration: 2.0,
                source_start: 0.0,
                chop_mix: 1.0,
                mix_cues: Vec::new(),
                source_windows: vec![SourceWindow::new(1.0, 1.0, 0.5)],
                hits: Vec::new(),
                fx: Fx::default(),
            },
        };
        let out = render(&samples, sample_rate, 2, &input).unwrap();
        let energy_at = |seconds: f64| {
            let from = (seconds * sample_rate as f64) as usize;
            (0..sample_rate as usize / 20)
                .map(|i| out[(from + i) * 2].abs())
                .fold(0.0_f32, f32::max)
        };
        assert!(energy_at(1.1) > 0.05, "the quote is heard");
        assert!(
            energy_at(0.4) < energy_at(1.1) * 0.05,
            "the tune does not play before its window"
        );
        assert!(
            energy_at(1.9) < energy_at(1.1) * 0.05,
            "the tune does not run on after its window"
        );
    }
}
