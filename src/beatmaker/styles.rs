//! Promo styles: recipes that arrange a hook kit, and the record itself,
//! into a finished soundtrack.
//!
//! Every style uses one section plan: HOOK, BUILD, DROP, an optional BREAK
//! and second BUILD and DROP in long clips, then RELEASE and a final hit.
//! The styles differ in what each section plays.
//!
//! - CHOP flips the hook's beat slices over the kit.
//! - MASHUP plays the record from its hook under the kit's drums, with the
//!   vocals on top and stuttered at the ends of phrases.
//! - SCRATCH cuts the hook's vocal with turntable moves over the kit.
//! - CINEMATIC plays the record as it is, opened by a filter swell, with
//!   impacts and a long reverb.
//!
//! With stems, the kit's drums replace the record's drums, and the vocals
//! have their own bus. Without stems, every source is the mix.
use super::programme::{Fx, ProgrammeHit, ReverseHit, Scratch, ScratchKind, Section, SourceWindow};
use super::source::SourceHook;
use super::stems::Source;
use crate::beat_pattern::{self, Hit, Pattern, Timeline};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Style {
    #[default]
    Chop,
    Mashup,
    Scratch,
    Cinematic,
}

impl Style {
    /// The style plays the record itself, so the beat follows the record's
    /// own tempo.
    pub fn plays_record(self) -> bool {
        matches!(self, Style::Mashup | Style::Cinematic)
    }
}

/// What a style needs to know about the record.
pub struct Record<'a> {
    pub hook: Option<&'a SourceHook>,
    pub stems: bool,
    /// The record's length, in seconds.
    pub duration: f64,
}

impl Record<'_> {
    /// The hook's downbeat and bar, in seconds of the record.
    fn hook_time(&self) -> Option<(f64, f64)> {
        let hook = self.hook?;
        if hook.rate <= 0.0 || hook.beats.is_empty() || hook.beat_frames <= 0.0 {
            return None;
        }
        Some((
            hook.beats[0] as f64 / hook.rate,
            hook.beat_frames * 4.0 / hook.rate,
        ))
    }

    /// The hook slice with the most voice in it, if the stems say so.
    fn sung_slice(&self) -> Option<usize> {
        let vocals = &self.hook?.vocals;
        let (slice, share) = vocals
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))?;
        (*share > 0.25).then_some(slice)
    }

    /// Where the voice starts in a slice, as a fraction of it.
    fn voice_onset(&self, slice: usize) -> f64 {
        self.hook
            .and_then(|hook| hook.voice_onsets.get(slice).copied())
            .unwrap_or(0.0)
            .clamp(0.0, 0.9)
    }

    /// The source of the hook's words: the vocals stem when there is one.
    fn voice(&self) -> Source {
        if self.stems && self.sung_slice().is_some() {
            Source::Vocals
        } else {
            Source::Mix
        }
    }
}

pub struct Arranged {
    pub sections: Vec<Section>,
    pub hits: Vec<ProgrammeHit>,
    pub windows: Vec<SourceWindow>,
    pub fx: Fx,
}

/// The section plan in bars.
struct Plan {
    intro: usize,
    drop: usize,
    drop_bars: usize,
    button: usize,
    /// A long drop breaks and builds again: (break, build, drop) bars.
    rebuild: Option<(usize, usize, usize)>,
}

fn plan(duration: f64, bar: f64, beat: f64, long_intro: bool) -> Plan {
    let total = duration / bar;
    // The last whole bar line that leaves a beat and a half to ring out.
    let button = ((duration - beat * 1.5) / bar).floor().max(2.0) as usize;
    let release = ((total * 0.12).round() as usize)
        .clamp(1, 2)
        .min(button - 1);
    let body = button - release;
    let mut build = ((total * 0.12).round() as usize).clamp(1, 2);
    let mut intro = ((total * if long_intro { 0.32 } else { 0.25 }).round() as usize).clamp(1, 4);
    while intro + build + 1 > body && intro > 1 {
        intro -= 1;
    }
    while intro + build + 1 > body && build > 1 {
        build -= 1;
    }
    let drop = (intro + build).min(body.saturating_sub(1)).max(1);
    let drop_bars = body.saturating_sub(drop).max(1);
    let build = build.min(drop);
    let rebuild = (drop_bars >= 12).then(|| {
        let at = drop + (drop_bars / 2 / 4) * 4;
        (at, at + 2, at + 3)
    });
    Plan {
        intro: drop - build,
        drop,
        drop_bars,
        button,
        rebuild,
    }
}

/// The hits of an arrangement and the clock they sit on.
struct Score<'a> {
    pattern: &'a Pattern,
    timeline: &'a Timeline,
    duration: f64,
    beat: f64,
    bar: f64,
    step: f64,
    loop_bars: usize,
    /// The timeline's shared headroom, so placed and struck hits balance.
    headroom: f64,
    hits: Vec<ProgrammeHit>,
}

impl<'a> Score<'a> {
    fn new(pattern: &'a Pattern, timeline: &'a Timeline, duration: f64) -> Self {
        let beat = 60.0 / pattern.bpm;
        let headroom = timeline
            .hits
            .iter()
            .find(|hit| pattern.layers[hit.layer].gain > 0.0)
            .map_or(0.85, |hit| {
                (hit.gain / pattern.layers[hit.layer].gain).clamp(0.05, 1.0)
            });
        Self {
            pattern,
            timeline,
            duration,
            beat,
            bar: beat * 4.0,
            step: beat / 4.0,
            loop_bars: pattern.bars.clamp(1, 4),
            headroom,
            hits: Vec::new(),
        }
    }

    fn role(&self, layer: usize) -> usize {
        beat_pattern::role_index(&self.pattern.layers[layer].name)
    }

    fn is_slice(&self, layer: usize) -> bool {
        self.pattern.layers[layer].hook.is_some()
    }

    /// The main voice of each role is the one with the most strikes.
    fn main(&self, role: usize) -> Option<usize> {
        (0..self.pattern.layers.len())
            .filter(|&layer| self.role(layer) == role && !self.is_slice(layer))
            .max_by_key(|&layer| self.pattern.layers[layer].notes.len())
    }

    fn slice(&self, slice: usize) -> Option<usize> {
        (0..self.pattern.layers.len()).find(|&layer| self.pattern.layers[layer].hook == Some(slice))
    }

    /// Strike a layer `repeats` times across `steps` sixteenths.
    #[allow(clippy::too_many_arguments)]
    fn strike(
        &mut self,
        layer: usize,
        at: f64,
        steps: f64,
        velocity: f64,
        repeats: usize,
        source: Option<Source>,
        send: f64,
    ) {
        let layer_data = &self.pattern.layers[layer];
        let length = (steps * self.step).min(self.duration - at).max(0.005);
        let repeats = repeats.clamp(1, 8);
        let interval = length / repeats as f64;
        for index in 0..repeats {
            let start = at + index as f64 * interval;
            if start >= self.duration || start < 0.0 {
                break;
            }
            self.hits.push(ProgrammeHit {
                note: Hit {
                    layer,
                    pad: layer_data.pad,
                    step: ((start / self.step).round() as usize) % (self.loop_bars * 16),
                    at: start,
                    duration: if repeats > 1 { interval * 0.92 } else { length },
                    velocity: velocity.clamp(0.01, 1.0)
                        * if repeats > 1 {
                            0.8 + 0.2 * index as f64 / (repeats - 1) as f64
                        } else {
                            1.0
                        },
                    gain: layer_data.gain.clamp(0.0, 1.0) * self.headroom,
                    offset: layer_data.offset.clamp(0.0, 0.99),
                    rate: 1.0,
                    source,
                    send,
                },
                section: 0,
            });
        }
    }

    /// Ensure `layer` hits at `at` without double-triggering an existing hit on
    /// the same pad (which would stack a +6 dB spike on drop downbeats).
    fn accent_or_strike(
        &mut self,
        layer: usize,
        at: f64,
        steps: f64,
        velocity: f64,
        source: Option<Source>,
        send: f64,
    ) {
        let pad = self.pattern.layers[layer].pad;
        if let Some(existing) = self
            .hits
            .iter_mut()
            .find(|hit| hit.note.pad == pad && (hit.note.at - at).abs() < 1e-6)
        {
            existing.note.velocity = existing.note.velocity.max(velocity.clamp(0.01, 1.0));
            existing.note.send = existing.note.send.max(send);
            return;
        }
        self.strike(layer, at, steps, velocity, 1, source, send);
    }

    /// Place one bar of the loop at `at`. `keep` scales a strike or drops it,
    /// and may give it a source.
    fn place(
        &mut self,
        loop_bar: usize,
        at: f64,
        keep: &dyn Fn(usize, &Hit) -> Option<(f64, Option<Source>)>,
    ) {
        let from = (loop_bar % self.loop_bars) as f64 * self.bar;
        for original in &self.timeline.hits {
            if original.at < from - 1e-9 || original.at >= from + self.bar - 1e-9 {
                continue;
            }
            let Some((scale, source)) = keep(original.layer, original) else {
                continue;
            };
            let start = at + original.at - from;
            if start >= self.duration || start < 0.0 {
                continue;
            }
            let mut note = original.clone();
            note.at = start;
            note.duration = note.duration.min(self.duration - start);
            note.velocity = (note.velocity * scale).clamp(0.01, 1.0);
            note.source = source.or(note.source);
            self.hits.push(ProgrammeHit { note, section: 0 });
        }
    }
}

fn sections(plan: &Plan, bar: f64, beat: f64, duration: f64) -> Vec<Section> {
    let mut names: Vec<(f64, &str)> = vec![
        (0.0, "HOOK"),
        (plan.intro as f64 * bar, "BUILD"),
        (plan.drop as f64 * bar, "DROP"),
    ];
    if plan.intro == plan.drop {
        names.remove(1);
    }
    if let Some((breaks, builds, drops)) = plan.rebuild {
        names.push((breaks as f64 * bar, "BREAK"));
        names.push((builds as f64 * bar, "BUILD"));
        names.push((drops as f64 * bar, "DROP"));
    }
    names.push((
        ((plan.drop + plan.drop_bars) as f64 * bar).min(duration - beat),
        "RELEASE",
    ));
    names
        .iter()
        .enumerate()
        .map(|(index, (at, name))| Section {
            at: *at,
            end: names.get(index + 1).map_or(duration, |next| next.0),
            name: (*name).into(),
        })
        .collect()
}

/// The spans of the plan, in seconds: builds as (from, to), drops as
/// (from, to), and the release.
struct Spans {
    builds: Vec<(f64, f64)>,
    drops: Vec<(f64, f64)>,
    breaks: Option<(f64, f64)>,
    release: f64,
    button: f64,
}

fn spans(plan: &Plan, bar: f64) -> Spans {
    let at = |bars: usize| bars as f64 * bar;
    let end = plan.drop + plan.drop_bars;
    let mut builds = vec![(at(plan.intro), at(plan.drop))];
    let mut drops = vec![(at(plan.drop), at(plan.rebuild.map_or(end, |r| r.0)))];
    let mut breaks = None;
    if let Some((b, r, d)) = plan.rebuild {
        breaks = Some((at(b), at(r)));
        builds.push((at(r), at(d)));
        drops.push((at(d), at(end)));
    }
    Spans {
        builds,
        drops,
        breaks,
        release: at(end),
        button: at(plan.button),
    }
}

/// The roll into a drop: a four-to-the-floor kick, a snare that doubles each
/// half bar, and a slice stuttering.
fn build_roll(
    score: &mut Score,
    from: f64,
    to: f64,
    stutter: Option<(usize, Option<Source>)>,
    kick_too: bool,
) {
    let (kick, snare) = (score.main(0), score.main(1));
    let (beat, bar, step) = (score.beat, score.bar, score.step);
    let length = to - from;
    let mut at = from;
    while at < to - 1e-9 {
        let progress = (at - from) / length;
        let remaining = to - at;
        let on_beat = (((at - from) / beat).round() * beat - (at - from)).abs() < 1e-6;
        if let Some(kick) = kick.filter(|_| kick_too && on_beat && remaining > beat * 0.99) {
            score.strike(kick, at, 2.0, 0.78 + 0.18 * progress, 1, None, 0.0);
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
            score.strike(
                snare,
                at,
                division.min(2.0),
                0.34 + 0.62 * progress,
                repeats,
                None,
                0.0,
            );
        }
        if let Some((layer, source)) = stutter {
            score.strike(
                layer,
                at,
                (division * 0.9).min(3.6),
                0.62 + 0.3 * progress,
                1,
                source,
                0.0,
            );
        }
        at += division * step;
    }
}

/// The end of a build: a reverse riser, a gap or a tape stop, by variation.
fn build_ending(score: &Score, fx: &mut Fx, to: f64, choice: usize, riser: Option<usize>) {
    let beat = score.beat;
    match choice % 3 {
        0 => {
            if let Some(layer) = riser {
                fx.reverse.push(ReverseHit {
                    at: to - beat,
                    pad: score.pattern.layers[layer].pad,
                    duration: beat,
                    gain: 0.8,
                });
            }
        }
        1 => fx.gaps.push([to - beat * 0.5, to]),
        _ if fx.stop.is_none() => fx.stop = Some([to - beat, to]),
        _ => fx.gaps.push([to - beat * 0.5, to]),
    }
}

/// The record from its hook, as windows on the clip's clock: `drop` lands on
/// the hook's downbeat, and what comes before plays the bars that lead to it
/// in the record. A hook too near the start plays from its own downbeat.
fn record_windows(
    record: &Record,
    drop: f64,
    spans: &[(f64, f64, Source, f64)],
) -> Vec<SourceWindow> {
    let Some((hook_at, _)) = record.hook_time() else {
        return Vec::new();
    };
    let lead = hook_at - drop;
    spans
        .iter()
        .filter(|(from, to, _, _)| to > from)
        .map(|&(from, to, source, gain)| {
            let start = if lead >= 0.0 || from >= drop {
                hook_at + (from - drop)
            } else {
                hook_at + from
            };
            let mut window = SourceWindow::new(
                from,
                start.clamp(0.0, (record.duration - 0.05).max(0.0)),
                to - from,
            );
            window.source = (source != Source::Mix).then_some(source);
            window.gain = gain;
            window.fade = 0.006;
            window
        })
        .collect()
}

fn finish(mut hits: Vec<ProgrammeHit>, sections: &[Section], fx: &mut Fx) -> Vec<ProgrammeHit> {
    fx.kicks.sort_by(f64::total_cmp);
    fx.kicks.dedup_by(|a, b| (*a - *b).abs() < 0.03);
    fx.filter.sort_by(|a, b| a[0].total_cmp(&b[0]));
    fx.vocal_filter.sort_by(|a, b| a[0].total_cmp(&b[0]));
    // A gap is silent in the picture's edit too.
    hits.retain(|hit| {
        !fx.gaps
            .iter()
            .any(|gap| hit.note.at >= gap[0] - 1e-9 && hit.note.at < gap[1] - 1e-9)
    });
    for hit in &mut hits {
        hit.section = sections
            .iter()
            .rposition(|s| s.at <= hit.note.at + 1e-9)
            .unwrap_or(0);
    }
    hits.sort_by(|a, b| {
        a.note
            .at
            .total_cmp(&b.note.at)
            .then(a.note.layer.cmp(&b.note.layer))
    });
    hits
}

fn kicks(hits: &[ProgrammeHit], kick: Option<usize>) -> Vec<f64> {
    hits.iter()
        .filter(|hit| Some(hit.note.layer) == kick)
        .map(|hit| hit.note.at)
        .collect()
}

pub fn arrange(
    style: Style,
    pattern: &Pattern,
    timeline: &Timeline,
    duration: f64,
    record: &Record,
) -> Arranged {
    match style {
        Style::Chop => chop(pattern, timeline, duration, record),
        Style::Mashup => mashup(pattern, timeline, duration, record),
        Style::Scratch => scratch(pattern, timeline, duration, record),
        Style::Cinematic => cinematic(pattern, timeline, duration, record),
    }
}

/// CHOP: the hook heard filtered first, a roll and an opening filter into
/// the drop, the drop with the whole kit and the flip, and one clean hit.
/// With stems the slices drop their own drums under the kit's, and the
/// stutters are the vocal alone.
fn chop(pattern: &Pattern, timeline: &Timeline, duration: f64, record: &Record) -> Arranged {
    let mut score = Score::new(pattern, timeline, duration);
    let (beat, bar) = (score.beat, score.bar);
    let plan = plan(duration, bar, beat, false);
    let sections = sections(&plan, bar, beat, duration);
    let spans = spans(&plan, bar);
    let variation = pattern.variation as usize;
    let (kick, snare, hat) = (score.main(0), score.main(1), score.main(2));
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
    let backing = record.stems.then_some(Source::Backing);
    let voice = record.voice();
    let vocal_slice = record.sung_slice().unwrap_or(0);
    let stutter = score
        .slice(vocal_slice)
        .or_else(|| score.slice(0))
        .map(|layer| (layer, Some(voice).filter(|v| *v != Source::Mix)));
    let hats_from = plan.intro / 2;
    for index in 0..plan.intro {
        let hats = index >= hats_from;
        let slice_layers: Vec<bool> = (0..pattern.layers.len())
            .map(|layer| score.is_slice(layer))
            .collect();
        score.place(index % 2, index as f64 * bar, &|layer, _| {
            if slice_layers[layer] {
                Some((0.92, None))
            } else if hats && Some(layer) == hat {
                Some((0.55, None))
            } else {
                None
            }
        });
    }
    fx.filter.push([0.0, 420.0]);
    fx.filter.push([spans.builds[0].0, 1400.0]);
    for (index, &(from, to)) in spans.builds.iter().enumerate() {
        build_roll(&mut score, from, to, stutter, true);
        let riser = score.slice(7).or_else(|| score.slice(0));
        build_ending(&score, &mut fx, to, variation + index, riser);
        fx.filter.push([to - beat * 0.5, 14000.0]);
        fx.filter.push([to, 20000.0]);
    }
    let slice_layers: Vec<bool> = (0..pattern.layers.len())
        .map(|layer| score.is_slice(layer))
        .collect();
    for &(from, to) in &spans.drops {
        let bars = ((to - from) / bar).round() as usize;
        for index in 0..bars {
            score.place(index, from + index as f64 * bar, &|layer, _| {
                Some((1.0, if slice_layers[layer] { backing } else { None }))
            });
        }
        for layer in [kick, snare].into_iter().flatten() {
            score.accent_or_strike(layer, from, 4.0, 1.0, None, 0.0);
        }
        fx.duck.push([from, to, 0.42]);
    }
    if let Some((from, to)) = spans.breaks {
        let bars = ((to - from) / bar).round() as usize;
        for index in 0..bars {
            score.place(index, from + index as f64 * bar, &|layer, _| {
                if slice_layers[layer] {
                    Some((0.9, None))
                } else if Some(layer) == hat {
                    Some((0.6, None))
                } else {
                    None
                }
            });
        }
        fx.filter.push([from, 20000.0]);
        fx.filter.push([from + beat, 900.0]);
        fx.filter.push([to, 1400.0]);
    }
    release(
        &mut score,
        &mut fx,
        &spans,
        kick,
        hat,
        stutter,
        &slice_layers,
        backing,
    );
    let hits = std::mem::take(&mut score.hits);
    fx.kicks = kicks(&hits, kick);
    let hits = finish(hits, &sections, &mut fx);
    Arranged {
        sections,
        hits,
        windows: Vec::new(),
        fx,
    }
}

/// The release: kick, snare and hook; a stutter tag; the button; then the
/// hook carrying on alone, each beat quieter, under a closing filter.
#[allow(clippy::too_many_arguments)]
fn release(
    score: &mut Score,
    fx: &mut Fx,
    spans: &Spans,
    kick: Option<usize>,
    hat: Option<usize>,
    stutter: Option<(usize, Option<Source>)>,
    slice_layers: &[bool],
    backing: Option<Source>,
) {
    let (beat, bar, step) = (score.beat, score.bar, score.step);
    let first = (spans.release / bar).round() as usize;
    let button_bar = (spans.button / bar).round() as usize;
    let drop_bar = (spans.drops[0].0 / bar).round() as usize;
    for index in first..button_bar {
        let at = index as f64 * bar;
        let last = index + 1 == button_bar;
        score.place(index - drop_bar, at, &|layer, hit| {
            let tag = last && hit.at % bar >= beat * 3.0 - 1e-9;
            if (tag && slice_layers[layer])
                || Some(layer) == hat
                || (tag && !slice_layers[layer] && Some(layer) != kick)
            {
                None
            } else {
                Some((1.0, if slice_layers[layer] { backing } else { None }))
            }
        });
        if last {
            if let Some((layer, source)) = stutter {
                for sixteenth in 0..4 {
                    score.strike(
                        layer,
                        at + beat * 3.0 + sixteenth as f64 * step,
                        0.95,
                        0.7 + 0.08 * sixteenth as f64,
                        1,
                        source,
                        0.0,
                    );
                }
            }
        }
    }
    for layer in [kick, score.main(1)].into_iter().flatten() {
        score.strike(layer, spans.button, 4.0, 1.0, 1, None, 0.0);
    }
    let mut at = spans.button;
    let mut index = 0;
    while at < score.duration - step {
        if let Some(layer) = score.slice(index % 8) {
            score.strike(
                layer,
                at,
                4.0,
                0.95 * 0.78_f64.powi(index as i32),
                1,
                None,
                0.0,
            );
        }
        at += beat;
        index += 1;
    }
    fx.filter.push([spans.button, 20000.0]);
    fx.filter.push([spans.button + beat * 0.5, 9000.0]);
    fx.filter.push([score.duration, 500.0]);
}

/// MASHUP: the record from its hook, under the kit's drums. The bars before
/// the drop play the bars that lead to the hook in the record, filtered,
/// with the bass taken out for the build; the drop lands on the hook. With
/// stems, the record's drums give way to the kit's, the vocals ride on top
/// and duck the music, and each phrase ends on a vocal stutter.
fn mashup(pattern: &Pattern, timeline: &Timeline, duration: f64, record: &Record) -> Arranged {
    if record.hook_time().is_none() {
        return chop(pattern, timeline, duration, record);
    }
    let mut score = Score::new(pattern, timeline, duration);
    let (beat, bar) = (score.beat, score.bar);
    let plan = plan(duration, bar, beat, false);
    let sections = sections(&plan, bar, beat, duration);
    let spans = spans(&plan, bar);
    let variation = pattern.variation as usize;
    let (kick, snare, hat) = (score.main(0), score.main(1), score.main(2));
    let stems = record.stems;
    let mut fx = Fx {
        master: true,
        reverb: Some(1.6),
        ..Fx::default()
    };
    let drop = spans.drops[0].0;
    let end = duration;
    // The record: without its drums when the kit's replace them.
    let (bed, thin) = if stems {
        (Source::Music, Source::Other)
    } else {
        (Source::Mix, Source::Mix)
    };
    let mut beds = vec![
        (0.0, spans.builds[0].0, bed, 1.0),
        (spans.builds[0].0, drop, thin, 1.0),
    ];
    let mut cursor = drop;
    for (index, &(from, to)) in spans.drops.iter().enumerate() {
        if index > 0 {
            let (b, r) = spans.breaks.unwrap();
            beds.push((cursor, b, bed, 1.0));
            beds.push((b, r, bed, 1.0));
            beds.push((r, from, thin, 1.0));
        }
        beds.push((from, to, bed, 1.0));
        cursor = to;
    }
    beds.push((cursor, end, bed, 1.0));
    let mut windows = record_windows(record, drop, &beds);
    if stems {
        // The vocals run through the whole clip, on their own bus.
        windows.extend(record_windows(
            record,
            drop,
            &[(0.0, end, Source::Vocals, 1.0)],
        ));
        fx.vocal_balance = Some(1.5);
        fx.vocal_duck.push([0.0, end, 0.3]);
        fx.balance = Some(-1.5);
    } else {
        fx.balance = Some(1.5);
    }
    // HOOK: the record filtered, the kit's hats joining halfway.
    for index in 0..plan.intro {
        let hats = index * 2 >= plan.intro;
        score.place(index, index as f64 * bar, &|layer, _| {
            (hats && Some(layer) == hat).then_some((0.5, None))
        });
    }
    fx.filter.push([0.0, 520.0]);
    fx.filter.push([spans.builds[0].0, 1200.0]);
    let voice = record.voice();
    let sung = record.sung_slice().unwrap_or(0);
    let sung_offset = record.voice_onset(sung);
    let vocal = score.slice(sung).or_else(|| score.slice(0));
    for (index, &(from, to)) in spans.builds.iter().enumerate() {
        build_roll(&mut score, from, to, None, true);
        build_ending(&score, &mut fx, to, variation + index, vocal);
        fx.filter.push([to - beat * 0.5, 9000.0]);
        fx.filter.push([to, 20000.0]);
    }
    // DROP: the kit's drums over the record, and a vocal stutter closing
    // every second bar.
    let drums: Vec<bool> = (0..pattern.layers.len())
        .map(|layer| !score.is_slice(layer) && score.role(layer) <= 2)
        .collect();
    for &(from, to) in &spans.drops {
        let bars = ((to - from) / bar).round() as usize;
        for index in 0..bars {
            let at = from + index as f64 * bar;
            let scale = if stems { 1.0 } else { 0.8 };
            score.place(index, at, &|layer, _| drums[layer].then_some((scale, None)));
            if index % 2 == 1 {
                if let Some(layer) = vocal {
                    let source = Some(voice).filter(|v| *v != Source::Mix);
                    let repeats = if (index / 2 + variation) % 2 == 0 {
                        2
                    } else {
                        4
                    };
                    let first = score.hits.len();
                    score.strike(layer, at + beat * 3.0, 4.0, 0.9, repeats, source, 0.2);
                    for hit in &mut score.hits[first..] {
                        hit.note.offset = sung_offset;
                    }
                }
            }
        }
        for layer in [kick, snare].into_iter().flatten() {
            score.accent_or_strike(layer, from, 4.0, 1.0, None, 0.35);
        }
        fx.duck.push([from, to, if stems { 0.3 } else { 0.42 }]);
    }
    if let Some((from, to)) = spans.breaks {
        fx.filter.push([from, 20000.0]);
        fx.filter.push([from + beat, 900.0]);
        fx.filter.push([to, 1400.0]);
    }
    // RELEASE: half-time drums, the button, then the record under a closing filter.
    let first = (spans.release / bar).round() as usize;
    let button_bar = (spans.button / bar).round() as usize;
    for index in first..button_bar {
        let at = index as f64 * bar;
        for (offset, layer) in [(0.0, kick), (beat * 2.0, snare)] {
            if let Some(layer) = layer {
                score.strike(layer, at + offset, 4.0, 0.85, 1, None, 0.15);
            }
        }
    }
    for layer in [kick, snare].into_iter().flatten() {
        score.strike(layer, spans.button, 4.0, 1.0, 1, None, 0.6);
    }
    fx.filter.push([spans.button, 20000.0]);
    fx.filter.push([spans.button + beat * 0.5, 4000.0]);
    fx.filter.push([duration, 400.0]);
    let hits = std::mem::take(&mut score.hits);
    fx.kicks = kicks(&hits, kick);
    let hits = finish(hits, &sections, &mut fx);
    Arranged {
        sections,
        hits,
        windows,
        fx,
    }
}

/// SCRATCH: the kit's beat with the hook's vocal cut on the turntable. The
/// HOOK is the beat with a scratch closing each bar; the build ends on a
/// backspin into the drop; the drop adds the hook's slices; the release
/// ends on a transformer cut and a tape stop.
fn scratch(pattern: &Pattern, timeline: &Timeline, duration: f64, record: &Record) -> Arranged {
    let mut score = Score::new(pattern, timeline, duration);
    let (beat, bar, step) = (score.beat, score.bar, score.step);
    let plan = plan(duration, bar, beat, false);
    let sections = sections(&plan, bar, beat, duration);
    let spans = spans(&plan, bar);
    let variation = pattern.variation as usize;
    let (kick, snare, hat) = (score.main(0), score.main(1), score.main(2));
    let mut fx = Fx {
        master: true,
        reverb: Some(1.2),
        music: pattern
            .layers
            .iter()
            .filter(|layer| layer.hook.is_some())
            .map(|layer| layer.pad)
            .collect(),
        ..Fx::default()
    };
    let voice = record.voice();
    // The record under the hand: the hook's most sung beat, else its first.
    let material = record.hook_time().map(|(hook_at, hook_bar)| {
        let slice = record.sung_slice().unwrap_or(0);
        // Just before the word, so each stroke starts on its attack.
        (hook_at + hook_bar / 4.0 * (slice as f64 + record.voice_onset(slice)) - 0.015).max(0.0)
    });
    let backing = record.stems.then_some(Source::Backing);
    let slice_layers: Vec<bool> = (0..pattern.layers.len())
        .map(|layer| score.is_slice(layer))
        .collect();
    let drums: Vec<bool> = (0..pattern.layers.len())
        .map(|layer| !slice_layers[layer] && score.role(layer) <= 2)
        .collect();
    // Kind, stroke in beats, depth in beats of record, length in beats. A
    // stroke's peak speed is pi times depth over stroke: two to three times
    // the record's own speed, as a hand moves it.
    const MOVES: [(ScratchKind, f64, f64, f64); 4] = [
        (ScratchKind::Baby, 0.5, 0.4, 2.0),
        (ScratchKind::Chirp, 0.25, 0.2, 1.0),
        (ScratchKind::Forward, 0.5, 0.45, 2.0),
        (ScratchKind::Transformer, 1.0, 0.5, 2.0),
    ];
    let cut = |fx: &mut Fx, at: f64, index: usize| {
        let Some(start) = material else {
            return;
        };
        let (kind, stroke, depth, length) = MOVES[(index + variation) % MOVES.len()];
        fx.scratches.push(Scratch {
            at,
            duration: (length * beat).min(duration - at),
            source_start: start,
            source: Some(voice).filter(|v| *v != Source::Mix),
            kind,
            period: stroke * beat,
            depth: depth * beat,
            gain: 0.9,
        });
    };
    let mut moves = 0;
    // HOOK: the beat alone, the record cut on the last two beats of each bar.
    for index in 0..plan.intro {
        let at = index as f64 * bar;
        score.place(index, at, &|layer, hit| {
            (drums[layer] && !(Some(layer) == snare && hit.at % bar >= beat * 2.0))
                .then_some((0.9, None))
        });
        cut(&mut fx, at + beat * 2.0, moves);
        moves += 1;
    }
    for &(from, to) in &spans.builds {
        build_roll(&mut score, from, to - beat, None, true);
        if let Some(start) = material {
            fx.scratches.push(Scratch {
                at: to - beat,
                duration: beat,
                source_start: start + beat,
                source: None,
                kind: ScratchKind::Backspin,
                period: beat,
                depth: 0.2,
                gain: 0.95,
            });
        }
    }
    // DROP: the whole loop with its slices, a cut every second bar.
    for &(from, to) in &spans.drops {
        let bars = ((to - from) / bar).round() as usize;
        for index in 0..bars {
            let at = from + index as f64 * bar;
            score.place(index, at, &|layer, hit| {
                if index % 2 == 1 && slice_layers[layer] && hit.at % bar >= beat * 2.0 - 1e-9 {
                    None
                } else {
                    Some((1.0, if slice_layers[layer] { backing } else { None }))
                }
            });
            if index % 2 == 1 {
                cut(&mut fx, at + beat * 2.0, moves);
                moves += 1;
            }
        }
        for layer in [kick, snare].into_iter().flatten() {
            score.accent_or_strike(layer, from, 4.0, 1.0, None, 0.3);
        }
        fx.duck.push([from, to, 0.35]);
    }
    if let Some((from, to)) = spans.breaks {
        let bars = ((to - from) / bar).round() as usize;
        for index in 0..bars {
            let at = from + index as f64 * bar;
            score.place(index, at, &|layer, _| {
                (Some(layer) == hat || Some(layer) == kick).then_some((0.8, None))
            });
            cut(&mut fx, at, moves);
            cut(&mut fx, at + beat * 2.0, moves + 1);
            moves += 2;
        }
    }
    // RELEASE: the beat, a transformer on the hook, the button and a tape stop.
    let first = (spans.release / bar).round() as usize;
    let button_bar = (spans.button / bar).round() as usize;
    for index in first..button_bar {
        let at = index as f64 * bar;
        score.place(index, at, &|layer, _| drums[layer].then_some((0.95, None)));
        if index + 1 == button_bar {
            if let Some(start) = material {
                fx.scratches.push(Scratch {
                    at: at + beat * 2.0,
                    duration: beat * 2.0,
                    source_start: start,
                    source: Some(voice).filter(|v| *v != Source::Mix),
                    kind: ScratchKind::Transformer,
                    period: beat,
                    depth: beat * 0.5,
                    gain: 0.9,
                });
            }
        }
    }
    for layer in [kick, snare].into_iter().flatten() {
        score.strike(layer, spans.button, 4.0, 1.0, 1, None, 0.5);
    }
    let tail = (duration - spans.button).max(step);
    if tail > beat {
        fx.stop = Some([
            spans.button + beat * 0.25,
            (spans.button + beat * 1.5).min(duration),
        ]);
    }
    let hits = std::mem::take(&mut score.hits);
    fx.kicks = kicks(&hits, kick);
    let hits = finish(hits, &sections, &mut fx);
    Arranged {
        sections,
        hits,
        windows: Vec::new(),
        fx,
    }
}

/// CINEMATIC: the record as it is. It opens on the bars that lead to the
/// hook under a filter that swells open, a riser carries it into the hook,
/// and impacts with a long reverb mark each section. The kit only adds
/// weight: a low hit on each bar of the hook. Long clips break down to the
/// music and the voice, then return.
fn cinematic(pattern: &Pattern, timeline: &Timeline, duration: f64, record: &Record) -> Arranged {
    if record.hook_time().is_none() {
        return chop(pattern, timeline, duration, record);
    }
    let mut score = Score::new(pattern, timeline, duration);
    let (beat, bar) = (score.beat, score.bar);
    let plan = plan(duration, bar, beat, true);
    let sections = sections(&plan, bar, beat, duration);
    let spans = spans(&plan, bar);
    let (kick, snare) = (score.main(0), score.main(1));
    let stems = record.stems;
    let mut fx = Fx {
        master: true,
        reverb: Some(3.2),
        balance: Some(3.0),
        ..Fx::default()
    };
    let drop = spans.drops[0].0;
    let music = if stems {
        Source::Instrumental
    } else {
        Source::Mix
    };
    let mut windows = Vec::new();
    if stems {
        // The voice is held back until the hook arrives.
        let mut beds = vec![(0.0, drop, music, 1.0), (drop, duration, music, 1.0)];
        if let Some((from, to)) = spans.breaks {
            beds = vec![
                (0.0, drop, music, 1.0),
                (drop, from, music, 1.0),
                (from, to, Source::Music, 1.0),
                (to, duration, music, 1.0),
            ];
        }
        windows.extend(record_windows(record, drop, &beds));
        windows.extend(record_windows(
            record,
            drop,
            &[(spans.builds[0].0, duration, Source::Vocals, 1.0)],
        ));
        fx.vocal_filter.push([spans.builds[0].0, 1800.0]);
        fx.vocal_filter.push([drop - beat * 0.5, 20000.0]);
    } else {
        windows.extend(record_windows(
            record,
            drop,
            &[(0.0, duration, Source::Mix, 1.0)],
        ));
    }
    // The swell: from a closed filter to fully open on the hook.
    fx.filter.push([0.0, 220.0]);
    fx.filter.push([spans.builds[0].0, 1600.0]);
    fx.filter.push([drop - beat * 0.25, 12000.0]);
    fx.filter.push([drop, 20000.0]);
    let impact = |score: &mut Score, at: f64, weight: f64| {
        if let Some(layer) = kick {
            score.strike(layer, at, 8.0, weight, 1, None, 0.75);
        }
        if let Some(layer) = snare.filter(|_| weight > 0.9) {
            score.strike(layer, at, 8.0, weight * 0.8, 1, None, 0.9);
        }
    };
    impact(&mut score, 0.0, 0.8);
    let riser = score
        .slice(record.sung_slice().unwrap_or(7))
        .or_else(|| score.slice(0));
    for &(_, to) in &spans.builds {
        if let Some(layer) = riser {
            fx.reverse.push(ReverseHit {
                at: to - beat * 2.0,
                pad: pattern.layers[layer].pad,
                duration: beat * 2.0,
                gain: 0.7,
            });
        }
    }
    for &(from, to) in &spans.drops {
        impact(&mut score, from, 1.0);
        let bars = ((to - from) / bar).round() as usize;
        for index in 1..bars {
            if let Some(layer) = kick {
                score.strike(layer, from + index as f64 * bar, 4.0, 0.55, 1, None, 0.3);
            }
        }
    }
    if let Some((from, to)) = spans.breaks {
        impact(&mut score, from, 0.85);
        fx.filter.push([from, 20000.0]);
        fx.filter.push([from + bar, 900.0]);
        fx.filter.push([to, 2400.0]);
    }
    impact(&mut score, spans.release, 0.85);
    impact(&mut score, spans.button, 1.0);
    fx.filter.push([spans.release, 20000.0]);
    fx.filter.push([spans.button, 3000.0]);
    fx.filter.push([duration, 300.0]);
    if stems {
        fx.vocal_filter.push([spans.button, 20000.0]);
        fx.vocal_filter.push([duration, 1200.0]);
    }
    let hits = std::mem::take(&mut score.hits);
    let hits = finish(hits, &sections, &mut fx);
    Arranged {
        sections,
        hits,
        windows,
        fx,
    }
}
