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

/// The feels that suit a record, best first. A doubled tempo reads as a
/// half-time feel, because that is how the record's own pulse is heard.
pub fn promo_feels(bpm: f64, detected_bpm: f64, profile: &SourceProfile) -> Vec<&'static str> {
    let doubled = detected_bpm.is_finite() && detected_bpm > 0.0 && bpm > detected_bpm * 1.5;
    let heavy = profile.low > 0.45;
    let busy = profile.transient > 0.35;
    if doubled {
        return if heavy { vec!["dubstep", "dub", "jungle"] } else { vec!["dubstep", "hiphop", "footwork"] };
    }
    match bpm {
        b if b < 100.0 => if heavy { vec!["dub", "hiphop"] } else { vec!["hiphop", "dub"] },
        b if b < 118.0 => vec!["hiphop", "house"],
        b if b < 128.0 => if busy { vec!["house", "garage", "hiphop"] } else { vec!["house", "hiphop"] },
        b if b < 138.0 => vec!["garage", "house"],
        b if b < 152.0 => if heavy { vec!["dubstep", "garage"] } else { vec!["garage", "dubstep", "footwork"] },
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
            windows.push(SourceWindow {
                at,
                source_start: phrase.0,
                duration: length,
            });
        }
        at += length + gap;
        index += 1;
    }
    windows
}

struct Arc {
    sections: Vec<Section>,
    hits: Vec<ProgrammeHit>,
    fx: Fx,
}

/// The promo shape for a hook kit. The hook is heard filtered first, a roll
/// and an opening filter build to the drop, the drop lands with the whole
/// kit and the flip, and the clip ends on one clean hit. Long clips take a
/// break and a second build. Every strike stays on the pattern's clock.
fn promo_arc(pattern: &Pattern, timeline: &beat_pattern::Timeline, duration: f64) -> Arc {
    let beat = 60.0 / pattern.bpm;
    let bar = beat * 4.0;
    let step = beat / 4.0;
    let loop_bars = pattern.bars.clamp(1, 4);
    let variation = pattern.variation as usize;
    let total = duration / bar;
    // The last whole bar line that leaves a beat and a half to ring out.
    let button_bar = ((duration - beat * 1.5) / bar).floor().max(2.0) as usize;
    let release_bars = ((total * 0.12).round() as usize).clamp(1, 2).min(button_bar - 1);
    let body = button_bar - release_bars;
    let mut build_bars = ((total * 0.12).round() as usize).clamp(1, 2);
    let mut intro_bars = ((total * 0.25).round() as usize).clamp(1, 4);
    while intro_bars + build_bars + 1 > body && intro_bars > 1 {
        intro_bars -= 1;
    }
    while intro_bars + build_bars + 1 > body && build_bars > 1 {
        build_bars -= 1;
    }
    let drop_bar = (intro_bars + build_bars).min(body.saturating_sub(1)).max(1);
    let drop_bars = body.saturating_sub(drop_bar).max(1);
    let release_at = (drop_bar + drop_bars) as f64 * bar;
    let button = button_bar as f64 * bar;
    // A long drop breaks in its middle and builds again.
    let rebuild = (drop_bars >= 12).then(|| {
        let at = drop_bar + (drop_bars / 2 / 4) * 4;
        (at, at + 2, at + 3)
    });
    let build_bars = build_bars.min(drop_bar);
    let intro_bars = drop_bar - build_bars;
    let mut names: Vec<(f64, &str)> = vec![
        (0.0, "HOOK"),
        (intro_bars as f64 * bar, "BUILD"),
        (drop_bar as f64 * bar, "DROP"),
    ];
    if let Some((breaks, builds, drops)) = rebuild {
        names.push((breaks as f64 * bar, "BREAK"));
        names.push((builds as f64 * bar, "BUILD"));
        names.push((drops as f64 * bar, "DROP"));
    }
    names.push((release_at.min(duration - beat), "RELEASE"));
    let sections: Vec<Section> = names
        .iter()
        .enumerate()
        .map(|(index, (at, name))| Section {
            at: *at,
            end: names.get(index + 1).map_or(duration, |next| next.0),
            name: (*name).into(),
        })
        .collect();
    let section_at = |at: f64| sections.iter().rposition(|s| s.at <= at + 1e-9).unwrap_or(0);

    let role = |layer: usize| beat_pattern::role_index(&pattern.layers[layer].name);
    let hook = |layer: usize| pattern.layers[layer].hook;
    // The main voice of each role is the one with the most strikes.
    let main = |wanted: usize| {
        (0..pattern.layers.len())
            .filter(|&layer| role(layer) == wanted && hook(layer).is_none())
            .max_by_key(|&layer| pattern.layers[layer].notes.len())
    };
    let slice_layer = |slice: usize| (0..pattern.layers.len()).find(|&l| hook(l) == Some(slice));
    let (kick, snare, hat) = (main(0), main(1), main(2));
    let mut hits: Vec<ProgrammeHit> = Vec::new();
    let mut fx = Fx {
        master: true,
        music: pattern
            .layers
            .iter()
            .filter(|layer| layer.hook.is_some())
            .map(|layer| layer.pad)
            .collect(),
        ..Fx::default()
    };
    let strike = |hits: &mut Vec<ProgrammeHit>, layer: usize, at: f64, steps: f64, velocity: f64, repeats: usize| {
        let source = &pattern.layers[layer];
        let length = (steps * step).min(duration - at).max(0.005);
        let repeats = repeats.clamp(1, 4);
        let interval = length / repeats as f64;
        for index in 0..repeats {
            let start = at + index as f64 * interval;
            if start >= duration {
                break;
            }
            hits.push(ProgrammeHit {
                note: Hit {
                    layer,
                    pad: source.pad,
                    step: ((start / step).round() as usize) % (loop_bars * 16),
                    at: start,
                    duration: if repeats > 1 { interval * 0.92 } else { length },
                    velocity: velocity.clamp(0.01, 1.0) * if repeats > 1 { 0.8 + 0.2 * index as f64 / (repeats - 1) as f64 } else { 1.0 },
                    gain: source.gain.clamp(0.0, 1.0) * 0.85,
                    offset: source.offset.clamp(0.0, 0.99),
                    rate: 1.0,
                },
                section: 0,
            });
        }
    };
    // Place one bar of the loop, keeping the strikes `keep` allows.
    let place = |hits: &mut Vec<ProgrammeHit>, loop_bar: usize, at: f64, keep: &dyn Fn(usize, &Hit) -> Option<f64>| {
        let from = (loop_bar % loop_bars) as f64 * bar;
        for original in &timeline.hits {
            if original.at < from - 1e-9 || original.at >= from + bar - 1e-9 {
                continue;
            }
            let Some(scale) = keep(original.layer, original) else {
                continue;
            };
            let start = at + original.at - from;
            if start >= duration {
                continue;
            }
            let mut note = original.clone();
            note.at = start;
            note.duration = note.duration.min(duration - start);
            note.velocity = (note.velocity * scale).clamp(0.01, 1.0);
            hits.push(ProgrammeHit { note, section: 0 });
        }
    };
    let is_hook = |layer: usize| hook(layer).is_some();

    // HOOK: the record's own phrase, muffled, with hats joining halfway.
    for index in 0..intro_bars {
        let at = index as f64 * bar;
        let hats = index * 2 >= intro_bars;
        place(&mut hits, index % 2, at, &|layer, _| {
            if is_hook(layer) {
                Some(0.92)
            } else if hats && Some(layer) == hat {
                Some(0.55)
            } else {
                None
            }
        });
    }
    let build_at = sections[1].at;
    let drop_at = drop_bar as f64 * bar;
    fx.filter.push([0.0, 420.0]);
    fx.filter.push([build_at, 1400.0]);
    // BUILD (and a second build in long clips): a four-to-the-floor kick,
    // a snare roll that doubles each half bar, and the first slice stuttering.
    let mut builds = vec![(build_at, drop_at)];
    if let Some((_, builds_bar, drops_bar)) = rebuild {
        builds.push((builds_bar as f64 * bar, drops_bar as f64 * bar));
    }
    for (index, &(from, to)) in builds.iter().enumerate() {
        let length = to - from;
        let mut at = from;
        while at < to - 1e-9 {
            let progress = (at - from) / length;
            let remaining = to - at;
            let on_beat = (((at - from) / beat).round() * beat - (at - from)).abs() < 1e-6;
            if let Some(kick) = kick.filter(|_| on_beat && remaining > beat * 0.99) {
                strike(&mut hits, kick, at, 2.0, 0.78 + 0.18 * progress, 1);
            }
            // Quarter notes, then eighths, then sixteenths into the drop.
            let division: f64 = if remaining > bar + 1e-9 {
                4.0
            } else if remaining > bar * 0.5 + 1e-9 {
                2.0
            } else {
                1.0
            };
            if let Some(snare) = snare {
                let repeats = if remaining <= beat + 1e-9 { 2 } else { 1 };
                strike(&mut hits, snare, at, division.min(2.0), 0.34 + 0.62 * progress, repeats);
            }
            if let Some(layer) = slice_layer(0) {
                strike(&mut hits, layer, at, (division * 0.9).min(3.6), 0.62 + 0.3 * progress, 1);
            }
            at += division * step;
        }
        // The end of the build: a reverse riser, a gap or a tape stop.
        let ending = (variation + index) % 3;
        if ending == 0 {
            if let Some(layer) = slice_layer(7).or_else(|| slice_layer(0)) {
                fx.reverse.push(ReverseHit {
                    at: to - beat,
                    pad: pattern.layers[layer].pad,
                    duration: beat,
                    gain: 0.8,
                });
            }
        } else if ending == 1 {
            fx.gaps.push([to - beat * 0.5, to]);
        } else if fx.stop.is_none() {
            fx.stop = Some([to - beat, to]);
        } else {
            fx.gaps.push([to - beat * 0.5, to]);
        }
        fx.filter.push([to - beat * 0.5, 14000.0]);
        fx.filter.push([to, 20000.0]);
    }
    // DROP: the whole loop from its first bar, with an impact on the one.
    let mut drop_starts = vec![(drop_bar, rebuild.map_or(drop_bar + drop_bars, |r| r.0))];
    if let Some((_, _, drops)) = rebuild {
        drop_starts.push((drops, drop_bar + drop_bars));
    }
    for &(first, last) in &drop_starts {
        for index in first..last {
            let at = index as f64 * bar;
            place(&mut hits, index - first, at, &|_, _| Some(1.0));
        }
        let at = first as f64 * bar;
        for layer in [kick, snare].into_iter().flatten() {
            strike(&mut hits, layer, at, 4.0, 1.0, 1);
        }
        fx.duck.push([at, last as f64 * bar, 0.42]);
    }
    if let Some((breaks, builds, _)) = rebuild {
        // BREAK: drums out, the hook under a closing filter.
        for index in breaks..builds {
            let at = index as f64 * bar;
            place(&mut hits, index - breaks, at, &|layer, _| {
                if is_hook(layer) {
                    Some(0.9)
                } else if Some(layer) == hat {
                    Some(0.6)
                } else {
                    None
                }
            });
        }
        fx.filter.push([breaks as f64 * bar, 20000.0]);
        fx.filter.push([breaks as f64 * bar + beat, 900.0]);
        fx.filter.push([builds as f64 * bar, 1400.0]);
    }
    // RELEASE: kick, snare and hook; then a stutter tag and the button.
    for index in (drop_bar + drop_bars)..button_bar {
        let at = index as f64 * bar;
        let last = index + 1 == button_bar;
        place(&mut hits, index - drop_bar, at, &|layer, hit| {
            let tag = last && hit.at % bar >= beat * 3.0 - 1e-9;
            if tag && is_hook(layer) {
                None
            } else if Some(layer) == hat || (tag && !is_hook(layer) && Some(layer) != kick) {
                None
            } else {
                Some(1.0)
            }
        });
        if last {
            if let Some(layer) = slice_layer(7).or_else(|| slice_layer(0)) {
                for sixteenth in 0..4 {
                    strike(&mut hits, layer, at + beat * 3.0 + sixteenth as f64 * step, 0.95, 0.7 + 0.08 * sixteenth as f64, 1);
                }
            }
        }
    }
    for layer in [kick, snare].into_iter().flatten() {
        strike(&mut hits, layer, button, 4.0, 1.0, 1);
    }
    // After the button the hook carries on alone, each beat quieter, under
    // a closing filter: the record fading out rather than stopping dead.
    let mut beat_at = button;
    let mut index = 0;
    while beat_at < duration - step {
        if let Some(layer) = slice_layer(index % 8) {
            strike(&mut hits, layer, beat_at, 4.0, 0.95 * 0.78_f64.powi(index as i32), 1);
        }
        beat_at += beat;
        index += 1;
    }
    fx.filter.push([button, 20000.0]);
    fx.filter.push([button + beat * 0.5, 9000.0]);
    fx.filter.push([duration, 500.0]);
    fx.kicks = hits
        .iter()
        .filter(|hit| Some(hit.note.layer) == kick)
        .map(|hit| hit.note.at)
        .collect();
    fx.kicks.sort_by(f64::total_cmp);
    fx.kicks.dedup_by(|a, b| (*a - *b).abs() < 0.03);
    fx.filter.sort_by(|a, b| a[0].total_cmp(&b[0]));
    // The gap is silent in the picture's edit too.
    hits.retain(|hit| {
        !fx.gaps
            .iter()
            .any(|gap| hit.note.at >= gap[0] - 1e-9 && hit.note.at < gap[1] - 1e-9)
    });
    for hit in &mut hits {
        hit.section = section_at(hit.note.at);
    }
    hits.sort_by(|a, b| a.note.at.total_cmp(&b.note.at).then(a.note.layer.cmp(&b.note.layer)));
    Arc { sections, hits, fx }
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
    let source_windows = match input.soundtrack_preset {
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
    let arc = (input.pattern.origin == beat_pattern::Origin::Autopilot
        && input.pattern.layers.iter().any(|layer| layer.hook.is_some()))
    .then(|| promo_arc(&input.pattern, &timeline, duration));
    // Section boundaries use whole bars where the clip length permits it.
    let mut boundaries = vec![0.0];
    for fraction in [0.2, 0.4, 0.8] {
        let target = (duration * fraction / (beat * 4.0)).round() * beat * 4.0;
        let lower = boundaries.last().unwrap() + duration * 0.1;
        let upper = duration * (fraction + 0.08);
        boundaries.push(target.clamp(lower, upper.max(lower)));
    }
    boundaries.push(duration);
    let sections: Vec<_> = arc.as_ref().map_or_else(
        || {
            ["HOOK", "BUILD", "DROP", "RELEASE"]
                .iter()
                .enumerate()
                .map(|(index, name)| Section {
                    at: boundaries[index],
                    end: boundaries[index + 1],
                    name: (*name).into(),
                })
                .collect()
        },
        |arc| arc.sections.clone(),
    );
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
    let (mut hits, fx) = match arc {
        Some(arc) => (arc.hits, arc.fx),
        None => (Vec::new(), Fx {
            master: true,
            ..Fx::default()
        }),
    };
    let cycles = if hits.is_empty() {
        (duration / timeline.duration_seconds).ceil() as usize
    } else {
        0
    };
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
        pattern: input.pattern,
        step_times: timeline.step_times,
        cycle_duration: timeline.duration_seconds,
        turn_cycles: timeline.turn_cycles,
        fx,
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
    if !(8_000..=192_000).contains(&sample_rate)
        || !(1..=2).contains(&channels)
        || samples.len() < channels * 2
    {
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
        || fx.duck.len() > 64
        || fx.kicks.len() > 4_096
        || fx.reverse.len() > 64
        || fx.gaps.len() > 64
    {
        return Err("Invalid soundtrack bounds.".into());
    }
    let frames = samples.len() / channels;
    let rate = f64::from(sample_rate);
    let length = (programme.duration * rate).ceil() as usize;
    let mut out = vec![0.0_f32; length * 2];
    // The music bus carries the source and the hook slices, so the filter
    // and the kick's duck touch the tune and leave the drums dry.
    let bussed = !fx.filter.is_empty() || !fx.duck.is_empty();
    let mut music = if bussed { vec![0.0_f32; length * 2] } else { Vec::new() };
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
    {
        let target = if bussed { &mut music } else { &mut out };
        // Placed windows replace the continuous pass: when a soundtrack is
        // sampled, the source is only heard in its quoted windows.
        if programme.source_windows.is_empty()
            && (programme.chop_mix < 1.0 || programme.mix_cues.iter().any(|cue| cue.chop_mix < 1.0))
        {
            for frame in 0..length.min(frames.saturating_sub(source_start)) {
                let wet = wet_at(frame as f64 / rate);
                for channel in 0..2 {
                    target[frame * 2 + channel] = f32::from(
                        samples[(source_start + frame) * channels + channel.min(channels - 1)],
                    ) / 32768.0
                        * (1.0 - wet);
                }
            }
        }
        // Each quoted window fades in and out, so one sample gives way to the
        // next instead of clicking straight from one part of the tune to another.
        let window_ramp = (rate * 0.02).round().max(1.0) as usize;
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
            let first = (window.at * rate).round() as usize;
            let from =
                (bound(window.source_start, 0.0, 0.0, frames as f64 / rate) * rate).round() as usize;
            let count = ((window.duration * rate).floor() as usize)
                .min(length.saturating_sub(first))
                .min(frames.saturating_sub(from));
            for frame in 0..count {
                let edge = (frame as f32 / window_ramp as f32)
                    .min((count - 1 - frame) as f32 / window_ramp as f32)
                    .min(1.0);
                for channel in 0..2 {
                    let seat = channel.min(channels - 1);
                    target[(first + frame) * 2 + channel] +=
                        f32::from(samples[(from + frame) * channels + seat]) / 32768.0 * edge;
                }
            }
        }
    }
    let ramp = (rate * 0.004).round().max(1.0) as usize;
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
        let target = if bussed && fx.music.contains(&hit.pad) { &mut music } else { &mut out };
        let speed = bound(pad.rate, 1.0, 0.1, 8.0) * bound(hit.rate, 1.0, 0.5, 2.0);
        let end = pad.start_frame.saturating_add(pad.frame_count).min(frames);
        let from = pad.start_frame.saturating_add(
            (bound(hit.offset, 0.0, 0.0, 0.99) * pad.frame_count as f64).round() as usize,
        );
        let first = (hit.at * rate).round() as usize;
        let available = (end.saturating_sub(from.saturating_add(1)) as f64 / speed).floor() as usize;
        let gated = (bound(hit.duration, 0.0, 0.0, 60.0) * rate).floor() as usize;
        // A gate that ends before its sample does fades over the ramp past
        // the gate, so a slice followed by the next beat of the same audio
        // crossfades into it rather than dipping at the seam.
        let (body, count) = if gated + ramp <= available {
            (gated, gated + ramp)
        } else {
            (available.saturating_sub(ramp), available)
        };
        let count = count.min(length.saturating_sub(first));
        let gain = (bound(hit.gain, 0.0, 0.0, 1.0) * bound(hit.velocity, 0.0, 0.0, 1.0)) as f32;
        for frame in 0..count {
            let position = from as f64 + frame as f64 * speed;
            let at = position.floor() as usize;
            if at + 1 >= frames {
                break;
            }
            let fraction = (position - at as f64) as f32;
            let edge = (frame as f32 / ramp as f32)
                .min(1.0 - (frame as f32 - body as f32).max(0.0) / ramp as f32)
                .clamp(0.0, 1.0);
            for channel in 0..2 {
                let seat = channel.min(channels - 1);
                let a = f32::from(samples[at * channels + seat]);
                let b = f32::from(samples[(at + 1) * channels + seat]);
                target[(first + frame) * 2 + channel] += (a + (b - a) * fraction) / 32768.0
                    * gain
                    * wet_at((first + frame) as f64 / rate)
                    * edge;
            }
        }
    }
    if bussed {
        filter_bus(&mut music, rate, &fx.filter);
        duck_bus(&mut music, rate, &fx.duck, &fx.kicks);
        for (value, tune) in out.iter_mut().zip(&music) {
            *value += tune;
        }
    }
    // A riser swells as it runs backwards into its landing point.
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
            let source = end - 1 - frame;
            for channel in 0..2 {
                let seat = channel.min(channels - 1);
                out[(first + frame) * 2 + channel] +=
                    f32::from(samples[source * channels + seat]) / 32768.0 * gain * swell;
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
        let (from, to) = ((gap[0] * rate) as usize, ((gap[1] * rate) as usize).min(length));
        let lead = from.saturating_sub(gate_ramp as usize);
        for frame in lead..to {
            let level = if frame < from {
                ((from - frame) as f64 / gate_ramp) as f32
            } else if frame + gate_ramp as usize >= to {
                1.0 - ((to - frame) as f64 / gate_ramp) as f32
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

/// A resonant two-pole low-pass (a state-variable filter) swept between
/// the cutoff points on an exponential path. 20 kHz and above is bypass.
fn filter_bus(bus: &mut [f32], rate: f64, points: &[[f64; 2]]) {
    if points.is_empty() {
        return;
    }
    let cutoff = |seconds: f64| -> f64 {
        let next = points.iter().position(|p| p[0] > seconds);
        let hz = match next {
            None => points.last().unwrap()[1],
            Some(0) => points[0][1],
            Some(index) => {
                let (a, b) = (points[index - 1], points[index]);
                let t = ((seconds - a[0]) / (b[0] - a[0]).max(1e-6)).clamp(0.0, 1.0);
                (a[1].max(20.0).ln() * (1.0 - t) + b[1].max(20.0).ln() * t).exp()
            }
        };
        if hz.is_finite() { hz.clamp(40.0, 20_000.0) } else { 20_000.0 }
    };
    let damping = 0.9; // A little resonance at the corner, which a sweep needs.
    let mut state = [[0.0_f64; 2]; 2];
    let frames = bus.len() / 2;
    let mut g = 0.0;
    for frame in 0..frames {
        if frame % 32 == 0 {
            let hz = cutoff(frame as f64 / rate);
            g = if hz >= 19_999.0 { -1.0 } else { 2.0 * (std::f64::consts::PI * hz / rate).sin().min(0.99) };
        }
        for channel in 0..2 {
            let input = f64::from(bus[frame * 2 + channel]);
            let [low, band] = &mut state[channel];
            if g < 0.0 {
                *low = input;
                *band = 0.0;
                continue;
            }
            // Two passes per sample keep the Chamberlin form stable near Nyquist.
            for _ in 0..2 {
                *low += g * 0.5 * *band;
                let high = input - *low - damping * *band;
                *band += g * 0.5 * high;
            }
            bus[frame * 2 + channel] = *low as f32;
        }
    }
}

/// Each kick pulls the music bus down by `depth` and lets it back up over a
/// beat's worth of release: the pump that makes the drop breathe.
fn duck_bus(bus: &mut [f32], rate: f64, spans: &[[f64; 3]], kicks: &[f64]) {
    if spans.is_empty() || kicks.is_empty() {
        return;
    }
    let attack = rate * 0.006;
    let release = rate * 0.16;
    for frame in 0..bus.len() / 2 {
        let seconds = frame as f64 / rate;
        let Some(span) = spans.iter().find(|s| seconds >= s[0] && seconds < s[1]) else {
            continue;
        };
        let last = kicks.partition_point(|&kick| kick <= seconds);
        let mut level = 1.0;
        if last > 0 {
            let since = (seconds - kicks[last - 1]) * rate;
            let shape = if since < attack {
                since / attack
            } else {
                (-(since - attack) / release).exp()
            };
            level -= span[2].clamp(0.0, 0.9) * shape;
        }
        let level = level as f32;
        bus[frame * 2] *= level;
        bus[frame * 2 + 1] *= level;
    }
}

/// The mix slows to a halt, as a turntable does when its motor is cut:
/// playback speed falls from one to zero across the span, and the pitch
/// falls with it.
fn tape_stop(out: &mut [f32], rate: f64, from: f64, to: f64) {
    if !from.is_finite() || !to.is_finite() || to <= from || from < 0.0 {
        return;
    }
    let frames = out.len() / 2;
    let start = ((from * rate) as usize).min(frames);
    let end = ((to * rate) as usize).min(frames);
    let span = (end - start).max(1) as f64;
    let source: Vec<f32> = out[start * 2..end * 2].to_vec();
    let mut position = 0.0_f64;
    for frame in start..end {
        let progress = (frame - start) as f64 / span;
        let speed = (1.0 - progress).powf(1.6);
        let at = position.floor() as usize;
        let fraction = (position - at as f64) as f32;
        let fade = (1.0 - progress.powi(3)) as f32;
        for channel in 0..2 {
            let a = source.get(at * 2 + channel).copied().unwrap_or(0.0);
            let b = source.get((at + 1) * 2 + channel).copied().unwrap_or(0.0);
            out[frame * 2 + channel] = (a + (b - a) * fraction) * fade;
        }
        position += speed;
    }
}

/// Loudness, glue and a ceiling for a clip heard next to other clips.
/// The level is set from the loud passages, a slow bus compressor holds
/// the mix together, a soft knee rounds the peaks, and a lookahead limiter
/// keeps every sample under -1 dBFS without a gain step.
fn master(out: &mut [f32], rate: f64) {
    let frames = out.len() / 2;
    if frames == 0 {
        return;
    }
    let block = ((rate * 0.4) as usize).max(1);
    let mut levels: Vec<f64> = out
        .chunks(block * 2)
        .map(|chunk| chunk.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / chunk.len() as f64)
        .filter(|energy| *energy > 1e-7)
        .collect();
    if levels.is_empty() {
        return;
    }
    levels.sort_by(f64::total_cmp);
    // The upper passages set the level, so a quiet intro cannot drive it up.
    let loud = levels[levels.len() * 7 / 10].sqrt();
    let target = 0.3; // About -10.5 dBFS RMS before the compressor and limiter.
    let pre = (target / loud.max(1e-6)).clamp(0.25, 16.0) as f32;
    let threshold = 0.25_f64;
    let ratio = 2.5;
    let attack = (-1.0 / (rate * 0.008)).exp();
    let release = (-1.0 / (rate * 0.18)).exp();
    let mut detector = 0.0_f64;
    for frame in 0..frames {
        let (l, r) = (out[frame * 2] * pre, out[frame * 2 + 1] * pre);
        let level = f64::from(l.abs().max(r.abs()));
        let coefficient = if level > detector { attack } else { release };
        detector = level + coefficient * (detector - level);
        let gain = if detector > threshold {
            (threshold * (detector / threshold).powf(1.0 / ratio) / detector) as f32
        } else {
            1.0
        };
        // A fixed make-up gain restores the level the compressor takes near the threshold.
        let makeup = 1.18_f32;
        out[frame * 2] = soft_clip(l * gain * makeup);
        out[frame * 2 + 1] = soft_clip(r * gain * makeup);
    }
    let ceiling = 0.891_f32; // -1 dBFS
    let lookahead = ((rate * 0.004) as usize).max(1);
    let mut needed: Vec<f32> = (0..frames)
        .map(|frame| {
            let peak = out[frame * 2].abs().max(out[frame * 2 + 1].abs());
            if peak > ceiling { ceiling / peak } else { 1.0 }
        })
        .collect();
    // Hold the lowest gain over the lookahead, then approach it linearly
    // from ahead of the peak, then recover over the release.
    let mut window = std::collections::VecDeque::<usize>::new();
    let mut held = vec![1.0_f32; frames];
    for frame in (0..frames).rev() {
        while window.back().is_some_and(|&last| needed[last] >= needed[frame]) {
            window.pop_back();
        }
        window.push_back(frame);
        while window.front().is_some_and(|&first| first > frame + lookahead) {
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
        gain = if held[frame] < gain { held[frame] } else { gain + (held[frame] - gain) * recover };
        needed[frame] = gain;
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
                source_windows: vec![SourceWindow {
                    at: 1.0,
                    source_start: 1.0,
                    duration: 0.5,
                }],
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
