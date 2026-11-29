//! Turn-independent instrument voices. Ring scans locate music; they do not
//! set the duration, playback speed or clock of a composed sample instrument.
use super::{composer, pattern, source::SamplePad, stems::Source};

#[derive(Clone)]
struct Candidate {
    from: usize,
    end: usize,
    role: usize,
    profile: pattern::SourceProfile,
    level: f64,
    /// How cleanly the hit stands alone: quiet before its attack, decaying after.
    clean: f64,
    /// Cut from the drums stem rather than the mix.
    stem: bool,
}

fn level(signal: &[f32]) -> f64 {
    (signal.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / signal.len().max(1) as f64).sqrt()
}

fn colour(p: &pattern::SourceProfile, role: usize) -> f64 {
    match role {
        0 => p.low * 0.8 + p.transient * 0.2,
        1 => p.mid * 0.55 + p.transient * 0.45,
        2 => p.high * 0.8 + p.transient * 0.2,
        _ => p.mid * 0.65 + (1.0 - p.transient) * 0.35,
    }
}

fn distance(a: &pattern::SourceProfile, b: &pattern::SourceProfile) -> f64 {
    ((a.low - b.low).abs()
        + (a.mid - b.mid).abs()
        + (a.high - b.high).abs()
        + (a.transient - b.transient).abs())
        / 4.0
}

fn noise(seed: u32, frame: usize, seat: usize) -> f64 {
    let mut x =
        seed.wrapping_mul(0x9e3779b9) ^ frame as u32 ^ (seat as u32).wrapping_mul(0x85ebca6b);
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb352d);
    x ^= x >> 15;
    f64::from(x) / f64::from(u32::MAX)
}

/// The source's musical clock: its tempo octave and the first beat's phase.
#[derive(Clone, Copy, Debug)]
pub(super) struct Clock {
    pub bpm: f64,
    pub beat_offset: f64,
}

/// A two-bar phrase on the source's own beat grid, and where each beat
/// really lands in the signal.
pub(super) struct Hook {
    /// Nine grid points in signal frames: the two bars' beats and the end.
    pub beats: Vec<usize>,
    /// Beat length in signal frames on the locally refitted grid.
    pub beat: f64,
    pub score: f64,
    /// Each slice's vocal level against the mix's, 0 to 1. Empty without stems.
    pub vocals: Vec<f64>,
    /// Where the voice starts in each slice, as a fraction of the slice.
    /// Empty without stems.
    pub voice_onsets: Vec<f64>,
    /// Where each slice's voice lets go, as a fraction of the slice: 1 when
    /// it is quiet at the beat, past 1 when its last word runs over the beat.
    /// Empty in hooks from older hosts.
    pub voice_releases: Vec<f64>,
}

/// Where a vocal first rises past a third of its loudest 5 ms in a span, as
/// a fraction of the span.
fn voice_onset(vocals: &[f32], rate: f64) -> f64 {
    let hop = ((rate * 0.005) as usize).max(1);
    let levels: Vec<f64> = vocals.chunks(hop).map(level).collect();
    let loudest = levels.iter().copied().fold(0.0_f64, f64::max);
    if loudest <= 1e-6 {
        return 0.0;
    }
    let first = levels
        .iter()
        .position(|value| *value >= loudest / 3.0)
        .unwrap_or(0);
    (first * hop) as f64 / vocals.len().max(1) as f64
}

/// Where the voice of a slice lets go, as a fraction of the slice: 1 when it
/// is quiet at the beat, past 1 when its last word runs over the beat into
/// the next slice. A third of a beat bounds it, and so does the next
/// slice's own first word.
fn voice_release(
    voice: &[f32],
    from: usize,
    end: usize,
    next_end: usize,
    next_onset: f64,
    rate: f64,
) -> f64 {
    let hop = ((rate * 0.005) as usize).max(1);
    let len = end.saturating_sub(from);
    if len < hop * 8 || end > voice.len() {
        return 1.0;
    }
    let levels = |from: usize, end: usize| voice[from..end].chunks(hop).map(level).collect::<Vec<f64>>();
    let inside = levels(from, end);
    let loudest = inside.iter().copied().fold(0.0_f64, f64::max);
    if loudest <= 1e-6 {
        return 1.0;
    }
    let floor = loudest / 4.0;
    // Still singing at the beat: most of the last 40 ms stands above the floor.
    if inside.iter().rev().take(8).filter(|value| **value >= floor).count() < 5 {
        return 1.0;
    }
    let mut limit = next_end.min(voice.len()).min(end + len / 3);
    // The next word is the next slice's: stop short of where it rises.
    if next_onset > 0.08 {
        let rises = end + (next_onset * next_end.saturating_sub(end) as f64) as usize;
        limit = limit.min(rises.saturating_sub(hop * 2));
    }
    if limit <= end + hop {
        return 1.0;
    }
    let after = levels(end, limit);
    let (mut quiet, mut last) = (0, 0);
    for (index, value) in after.iter().enumerate() {
        if *value >= floor {
            quiet = 0;
            last = index + 1;
        } else {
            quiet += 1;
            // 30 ms of quiet: the word has ended.
            if quiet >= 6 {
                break;
            }
        }
    }
    if last == 0 {
        return 1.0;
    }
    // A short decay after the last voiced hop.
    let frames = (last * hop + hop * 3).min(limit - end);
    1.0 + frames as f64 / len as f64
}

/// Without stems, whatever still rings at the beat runs on to the next
/// attack, unless an attack lands on the beat itself: then the slice ends
/// there, as it did, rather than carrying the next hit.
fn ring_release(signal: &[f32], onsets: &[usize], from: usize, end: usize, next_end: usize, rate: f64) -> f64 {
    let hop = ((rate * 0.005) as usize).max(1);
    let len = end.saturating_sub(from);
    if len < hop * 8 || end > signal.len() {
        return 1.0;
    }
    let mut hops: Vec<f64> = signal[from..end].chunks(hop).map(level).collect();
    hops.sort_by(|a, b| a.total_cmp(b));
    let median = hops[hops.len() / 2];
    if median <= 1e-6 || level(&signal[end - hop * 8..end]) < median * 0.6 {
        return 1.0;
    }
    let limit = next_end.min(signal.len()).min(end + len / 4);
    let next = onsets
        .iter()
        .copied()
        .filter(|&at| at + hop * 2 >= end && at < limit)
        .min();
    match next {
        Some(at) if at <= end + hop * 6 => 1.0,
        Some(at) => 1.0 + (at - end - hop) as f64 / len as f64,
        None => 1.0 + (limit - end) as f64 / len as f64,
    }
}

/// The analysis signals of a record, reduced to one rate: the mix, and the
/// drums and vocals stems when the host has them.
#[derive(Clone, Copy)]
pub(super) struct Signals<'a> {
    pub mix: &'a [f32],
    pub drums: Option<&'a [f32]>,
    pub vocals: Option<&'a [f32]>,
}

impl<'a> Signals<'a> {
    pub fn mix(mix: &'a [f32]) -> Self {
        Self {
            mix,
            drums: None,
            vocals: None,
        }
    }

    /// The signal that carries the beat: the drums stem when it is audible.
    fn grid(&self) -> &'a [f32] {
        self.drums
            .filter(|drums| drums.len() == self.mix.len() && level(drums) > level(self.mix) * 0.12)
            .unwrap_or(self.mix)
    }

    fn vocals(&self) -> Option<&'a [f32]> {
        self.vocals.filter(|vocals| {
            vocals.len() == self.mix.len() && level(vocals) > level(self.mix) * 0.05
        })
    }
}

/// Hooks found, at most.
pub(super) const MAXIMUM_HOOKS: usize = 6;

/// Number of beat slices in the hook: two bars of four.
pub(super) const HOOK_SLICES: usize = 8;

fn onset_frames(signal: &[f32], rate: f64) -> Vec<usize> {
    crate::tempo_detect::detect_onsets(signal, rate, 4096)
        .iter()
        .map(|ratio| (ratio * signal.len() as f64) as usize)
        .collect()
}

/// The hook is the passage the record comes back to: loud, busy, and
/// matched by another passage of the same shape elsewhere in the track.
/// Its downbeat is the beat phase that carries the most low-band attack.
/// Up to three distinct hooks, strongest first. Each sits on its own
/// locally refitted grid, starting on a downbeat.
pub(super) fn find_hooks(signals: Signals, rate: f64, clock: Clock) -> Vec<Hook> {
    find_hooks_inner(signals, rate, clock).unwrap_or_default()
}

fn find_hooks_inner(signals: Signals, rate: f64, clock: Clock) -> Option<Vec<Hook>> {
    let signal = signals.mix;
    // The beat and its attacks come from the drums when the host has them;
    // a sung phrase is what makes a passage the record's hook.
    let grid = signals.grid();
    let voice_stem = signals.vocals();
    let bpm = clock.bpm;
    if !bpm.is_finite() || !(60.0..=200.0).contains(&bpm) {
        return None;
    }
    let beat = rate * 60.0 / bpm;
    let first = (clock.beat_offset.max(0.0) * rate).rem_euclid(beat);
    let count = ((signal.len() as f64 - first) / beat).floor() as usize;
    if count < HOOK_SLICES + 4 {
        return None;
    }
    // One band profile per beat: level, low, mid, high, and its attack.
    let mut features = Vec::with_capacity(count);
    let mut kick = Vec::with_capacity(count);
    let mut attack = Vec::with_capacity(count);
    let mut sung = Vec::with_capacity(count);
    for index in 0..count {
        let from = (first + index as f64 * beat) as usize;
        let end = ((from as f64 + beat) as usize).min(signal.len());
        let chunk = &signal[from..end];
        let profile = pattern::source_profile(chunk, rate);
        let rms = level(chunk);
        let voice = voice_stem.map_or(0.0, |vocals| level(&vocals[from..end]));
        features.push([
            rms,
            profile.low * rms,
            profile.mid * rms,
            profile.high * rms,
            voice * 1.5,
        ]);
        sung.push((voice / rms.max(1e-9)).min(1.0));
        let head = (rate * 0.05) as usize;
        let before = level(&grid[from.saturating_sub(head)..from]);
        let after = level(&grid[from..(from + head).min(grid.len())]);
        let low = if std::ptr::eq(grid, signal) {
            profile.low
        } else {
            pattern::source_profile(&grid[from..end], rate).low
        };
        attack.push((after - before).max(0.0));
        kick.push((after - before).max(0.0) * low.max(0.05));
    }
    let phase = (0..4)
        .max_by(|a, b| {
            let sum = |p: usize| kick.iter().skip(p).step_by(4).sum::<f64>();
            sum(*a).total_cmp(&sum(*b))
        })
        .unwrap_or(0);
    let window = |start: usize| -> Vec<f64> {
        features[start..start + HOOK_SLICES]
            .iter()
            .flatten()
            .copied()
            .collect()
    };
    let correlation = |a: &[f64], b: &[f64]| {
        let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
        let (ma, mb) = (mean(a), mean(b));
        let (mut cross, mut left, mut right) = (0.0, 0.0, 0.0);
        for (x, y) in a.iter().zip(b) {
            cross += (x - ma) * (y - mb);
            left += (x - ma).powi(2);
            right += (y - mb).powi(2);
        }
        cross / (left * right).sqrt().max(1e-12)
    };
    let starts: Vec<usize> = (phase..=count - HOOK_SLICES).step_by(4).collect();
    let energies: Vec<f64> = starts
        .iter()
        .map(|&start| {
            features[start..start + HOOK_SLICES]
                .iter()
                .map(|f| f[0])
                .sum::<f64>()
        })
        .collect();
    let loudest = energies.iter().copied().fold(1e-12, f64::max);
    let busiest = attack.iter().copied().fold(1e-12, f64::max);
    let windows: Vec<Vec<f64>> = starts.iter().map(|&start| window(start)).collect();
    let mut ranked: Vec<(f64, usize)> = starts
        .iter()
        .enumerate()
        .map(|(seat, &start)| {
            let repetition = windows
                .iter()
                .zip(&starts)
                .filter(|(_, &other)| other.abs_diff(start) >= HOOK_SLICES)
                .map(|(other, _)| correlation(&windows[seat], other))
                .fold(0.0_f64, f64::max);
            let density = attack[start..start + HOOK_SLICES].iter().sum::<f64>()
                / (busiest * HOOK_SLICES as f64);
            let edge = start as f64 / count as f64;
            let position = if (0.06..0.94).contains(&edge) {
                1.0
            } else {
                0.6
            };
            let score = if voice_stem.is_some() {
                // A hook is sung: a passage with the voice in it, repeated.
                let voice =
                    sung[start..start + HOOK_SLICES].iter().sum::<f64>() / HOOK_SLICES as f64;
                energies[seat] / loudest * 0.3
                    + repetition.max(0.0) * 0.35
                    + density.min(1.0) * 0.1
                    + voice.min(1.0) * 0.25
            } else {
                energies[seat] / loudest * 0.45
                    + repetition.max(0.0) * 0.4
                    + density.min(1.0) * 0.15
            } * position;
            (score, start)
        })
        .collect();
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    // NEW BEAT moves among the strongest distinct hooks, never overlapping ones.
    let mut distinct: Vec<usize> = Vec::new();
    for (score, start) in &ranked {
        if *score < ranked[0].0 * 0.6 || distinct.len() == MAXIMUM_HOOKS {
            break;
        }
        if distinct
            .iter()
            .all(|old| old.abs_diff(*start) >= HOOK_SLICES)
        {
            distinct.push(*start);
        }
    }
    let onsets = onset_frames(grid, rate);
    let snap = (rate * 0.025) as usize;
    let top = ranked[0].0.max(1e-9);
    let score_of = |start: usize| {
        ranked
            .iter()
            .find(|r| r.1 == start)
            .map_or(0.0, |r| r.0 / top)
    };
    let hooks = distinct
        .iter()
        .map(|&start| {
            let chosen = (first + start as f64 * beat) as usize;
            // The global clock comes from one window of the track; a small
            // error in it drifts by the time a late chorus arrives.
            let (beat, downbeat) = local_grid(grid, rate, chosen, beat);
            // Each slice starts on its own grid beat, drawn to a real attack
            // within 25 ms and refined toward the pre-transient zero crossing.
            let beats = (0..=HOOK_SLICES)
                .map(|index| {
                    let grid_at = (downbeat + index as f64 * beat).round() as usize;
                    let snapped = onsets
                        .iter()
                        .copied()
                        .filter(|onset| onset.abs_diff(grid_at) <= snap)
                        .min_by_key(|onset| onset.abs_diff(grid_at))
                        .unwrap_or(grid_at)
                        .min(signal.len());
                    if snapped < signal.len() {
                        let lo = grid_at.saturating_sub(snap);
                        let hi = (grid_at + snap).min(signal.len());
                        refine_chop_start(grid, snapped, rate, lo, hi)
                    } else {
                        snapped
                    }
                })
                .collect::<Vec<usize>>();
            let vocals = voice_stem.map_or_else(Vec::new, |vocals| {
                beats
                    .windows(2)
                    .map(|pair| {
                        let (from, end) = (pair[0].min(signal.len()), pair[1].min(signal.len()));
                        (level(&vocals[from..end]) / level(&signal[from..end]).max(1e-9)).min(1.0)
                    })
                    .collect()
            });
            let voice_onsets = voice_stem.map_or_else(Vec::new, |voice| {
                beats
                    .windows(2)
                    .map(|pair| {
                        let (from, end) = (pair[0].min(voice.len()), pair[1].min(voice.len()));
                        voice_onset(&voice[from..end], rate)
                    })
                    .collect()
            });
            // A word that runs over the beat keeps its last syllable: each
            // slice knows where its voice lets go.
            let voice_releases = (0..HOOK_SLICES)
                .map(|slice| {
                    let (from, end) = (beats[slice], beats[slice + 1]);
                    let next_end = beats
                        .get(slice + 2)
                        .copied()
                        .unwrap_or(end + end.saturating_sub(from));
                    match voice_stem {
                        Some(voice) => voice_release(
                            voice,
                            from,
                            end,
                            next_end,
                            voice_onsets.get(slice + 1).copied().unwrap_or(0.0),
                            rate,
                        ),
                        None => ring_release(signal, &onsets, from, end, next_end, rate),
                    }
                })
                .collect();
            Hook {
                beats,
                beat,
                score: score_of(start),
                vocals,
                voice_onsets,
                voice_releases,
            }
        })
        .filter(|hook: &Hook| hook.beats[HOOK_SLICES] < signal.len())
        .collect();
    Some(hooks)
}

/// Positive level change per 5 ms hop, optionally from the low band only.
fn attack_envelope(signal: &[f32], rate: f64, low_band: bool) -> (Vec<f64>, usize) {
    let hop = (rate * 0.005).round().max(1.0) as usize;
    let alpha = if low_band {
        1.0 - (-std::f64::consts::TAU * 150.0 / rate).exp()
    } else {
        1.0
    };
    let mut state = 0.0_f64;
    let mut previous = 0.0_f64;
    let envelope = signal
        .chunks(hop)
        .map(|block| {
            let energy = block
                .iter()
                .map(|value| {
                    state += alpha * (f64::from(*value) - state);
                    state * state
                })
                .sum::<f64>()
                / block.len() as f64;
            let level = energy.sqrt();
            let rise = (level - previous).max(0.0);
            previous = level;
            rise
        })
        .collect();
    (envelope, hop)
}

/// Refine an onset chop start at ~1 ms resolution toward the pre-transient
/// rise and nearest zero crossing so drum hits snap tightly without clicks or
/// 5–10 ms of sloppy pre-delay. Always stays inside `[min_bound, max_bound)`.
fn refine_chop_start(
    signal: &[f32],
    around: usize,
    rate: f64,
    min_bound: usize,
    max_bound: usize,
) -> usize {
    let limit = max_bound.min(signal.len());
    if limit <= min_bound + 2 || around >= limit {
        return around.clamp(min_bound, limit.saturating_sub(1));
    }
    let ms = (rate * 0.001).round().max(1.0) as usize;
    let lo = around.saturating_sub(ms * 10).max(min_bound);
    let hi = (around + ms * 14).min(limit);
    let hops = hi.saturating_sub(lo) / ms;
    if hops < 2 {
        return around.clamp(min_bound, limit.saturating_sub(1));
    }
    let mut energies = Vec::with_capacity(hops);
    let mut peak_idx = 0usize;
    let mut peak_rms = 0.0_f64;
    for h in 0..hops {
        let s = lo + h * ms;
        let e = (s + ms).min(hi);
        let rms = level(&signal[s..e]);
        energies.push(rms);
        if rms > peak_rms {
            peak_rms = rms;
            peak_idx = h;
        }
    }
    if peak_rms <= 1e-6 {
        return around.clamp(min_bound, limit.saturating_sub(1));
    }
    // Walk backward from the 1 ms transient peak to the pre-transient foot.
    let threshold = peak_rms * 0.18;
    let earliest = peak_idx.saturating_sub(8);
    let mut rise_idx = peak_idx;
    while rise_idx > earliest && energies[rise_idx - 1] >= threshold {
        rise_idx -= 1;
    }
    let foot = lo + rise_idx * ms;
    // Snap within ±1 ms of the transient foot to the nearest zero crossing.
    let zc_lo = foot.saturating_sub(ms).max(min_bound);
    let zc_hi = (foot + ms).min(limit.saturating_sub(1));
    let mut best_zc: Option<(usize, usize)> = None;
    for i in (zc_lo + 1)..=zc_hi {
        let prev = signal[i - 1];
        let curr = signal[i];
        if (prev <= 0.0 && curr >= 0.0) || (prev >= 0.0 && curr <= 0.0) {
            let pick = if prev.abs() < curr.abs() { i - 1 } else { i };
            let dist = pick.abs_diff(foot);
            if best_zc.is_none_or(|(_, d)| dist < d) {
                best_zc = Some((pick, dist));
            }
        }
    }
    if let Some((pick, _)) = best_zc {
        return pick;
    }
    (zc_lo..=zc_hi)
        .min_by(|&a, &b| signal[a].abs().total_cmp(&signal[b].abs()))
        .unwrap_or(foot)
}

/// Refit tempo (within 2 %) and beat phase over sixteen beats around a
/// passage, then take the downbeat from the phase with the most low-band
/// attack. Returns the beat length and the downbeat at or after `around`
/// minus half a beat, in samples.
fn local_grid(signal: &[f32], rate: f64, around: usize, beat: f64) -> (f64, f64) {
    let hop = (rate * 0.005).round().max(1.0) as usize;
    let target_from = around.saturating_sub((beat * 4.0) as usize);
    let target_to = ((around as f64 + beat * 12.0) as usize).min(signal.len());
    let from_hop = target_from / hop;
    let to_hop = target_to / hop;
    if to_hop <= from_hop + 16 {
        return (beat, around as f64);
    }
    // Slice to the ~20-beat window (with 100 ms pre-roll so the 150 Hz low-band
    // filter settles) instead of scanning the entire track per hook candidate.
    let preroll_hops = ((rate * 0.1) as usize / hop).max(2);
    let slice_start_hop = from_hop.saturating_sub(preroll_hops);
    let slice_start = slice_start_hop * hop;
    let slice_end = ((to_hop + 2) * hop).min(signal.len());
    let window = &signal[slice_start..slice_end];
    let (all, _) = attack_envelope(window, rate, false);
    let (low, _) = attack_envelope(window, rate, true);
    let from = from_hop - slice_start_hop;
    let to = (to_hop - slice_start_hop).min(all.len());
    if to <= from + 16 {
        return (beat, around as f64);
    }
    let sample = |envelope: &[f64], position: f64| -> f64 {
        let index = position / hop as f64;
        let at = index.floor() as usize;
        if at + 1 >= envelope.len() {
            return 0.0;
        }
        // A beat's attack can land a hop either side of the grid.
        envelope[at]
            .max(envelope[at + 1])
            .max(envelope[at.saturating_sub(1)])
    };
    let origin = (from * hop) as f64;
    let mut best = (f64::NEG_INFINITY, beat, origin);
    for scale in -40..=40 {
        let length = beat * (1.0 + f64::from(scale) * 0.0005);
        let beats = ((to - from) as f64 * hop as f64 / length).floor() as usize;
        let phases = (length / hop as f64).ceil() as usize;
        for phase in 0..phases {
            let start = origin + (phase * hop) as f64;
            let score: f64 = (0..beats)
                .map(|index| sample(&all, start + index as f64 * length))
                .sum::<f64>()
                / beats.max(1) as f64;
            if score > best.0 {
                best = (score, length, start);
            }
        }
    }
    let (_, length, start) = best;
    let beats = ((to - from) as f64 * hop as f64 / length).floor() as usize;
    let phase = (0..4)
        .max_by(|a, b| {
            let sum = |p: usize| {
                (p..beats)
                    .step_by(4)
                    .map(|index| sample(&low, start + index as f64 * length))
                    .sum::<f64>()
            };
            sum(*a).total_cmp(&sum(*b))
        })
        .unwrap_or(0);
    let mut downbeat = slice_start as f64 + start + phase as f64 * length;
    while downbeat + length * 2.0 < around as f64 {
        downbeat += length * 4.0;
    }
    (length, downbeat)
}

/// Slices hold one beat each and a short tail past it, so consecutive
/// slices crossfade in the renderer instead of dipping at the seam.
fn hook_pads(
    signal: &[f32],
    rate: f64,
    frame_scale: f64,
    source_frames: usize,
    hook: &Hook,
) -> Result<Vec<SamplePad>, String> {
    let tail = (rate * 0.012) as usize;
    let mut pads = Vec::new();
    for slice in 0..HOOK_SLICES {
        let from = hook.beats[slice];
        let beat_end = hook.beats[slice + 1].max(from + (hook.beat * 0.5) as usize);
        // The slice runs on to its voice's release, so a word that runs over
        // the beat keeps its last syllable.
        let release = hook.voice_releases.get(slice).copied().unwrap_or(1.0);
        let release = if release.is_finite() { release.clamp(1.0, 1.5) } else { 1.0 };
        let end = (from + ((beat_end - from) as f64 * release).round() as usize + tail).min(signal.len());
        if end <= from + (rate * 0.05) as usize {
            return Err("The hook runs past the end of the source.".into());
        }
        let mut signature =
            composer::signature(&signal[from..end.min(from + (rate * 10.0) as usize)], rate)?;
        let profile = signature.profile.clone();
        for voice in &mut signature.voices {
            voice.offset = 0.0;
            voice.body_seconds = signature.seconds;
            voice.profile = profile.clone();
        }
        let start_frame = (from as f64 * frame_scale).round() as usize;
        let frame_count = (((end - from) as f64 * frame_scale).round() as usize)
            .min(source_frames.saturating_sub(start_frame));
        pads.push(SamplePad {
            index: 0,
            start_frame,
            frame_count,
            rate: 1.0,
            profile,
            signature,
            waveform: crate::waveform_envelope(&signal[from..end], 40),
            role: "SLICE".into(),
            ring: 0.0,
            score: 1.0,
            rung: 0.0,
            slice: Some(slice),
            release,
            source: Source::Mix,
        });
    }
    Ok(pads)
}

pub(super) fn build(
    signals: Signals,
    rate: f64,
    sample_rate: u32,
    source_frames: usize,
    variation: u32,
    hook: Option<Hook>,
    regions: &[(usize, usize)],
) -> Result<Vec<SamplePad>, String> {
    let frame_scale = f64::from(sample_rate) / rate;
    let signal = signals.mix;
    let hook = hook
        .map(|hook| hook_pads(signal, rate, frame_scale, source_frames, &hook))
        .transpose()?
        .unwrap_or_default();
    // With stems, the drum hits come from the drums alone: a kick without the
    // bass under it, a snare without the vocal over it.
    let drums = signals
        .drums
        .filter(|drums| drums.len() == signal.len() && level(drums) > level(signal) * 0.12);
    let hits = drums.unwrap_or(signal);
    // With a hook, eight drum seats remain: a main kit plus fill voices.
    let seats: Vec<usize> = if hook.is_empty() {
        (0..16)
            .map(|seat| if seat < 12 { seat % 3 } else { 3 })
            .collect()
    } else {
        vec![0, 1, 2, 0, 1, 2, 0, 1]
    };
    // Reuse the sampler's attack detector across the source, not the selected
    // groove windows. Bound expensive signature analysis to 96 source sites.
    let attacks = crate::tempo_detect::detect_onsets(hits, rate, 2048);
    // Given the deck's dealt rings, the drum hits come from inside them: the
    // promo plays the pads the deck chose, not a second search.
    let inside =
        |at: usize| regions.is_empty() || regions.iter().any(|&(from, end)| at >= from && at < end);
    let mut anchors: Vec<usize> = attacks
        .iter()
        .map(|ratio| (ratio * signal.len() as f64) as usize)
        .filter(|&at| inside(at))
        .collect();
    if anchors.len() < 8 {
        // Sustained/quiet material can have few discrete attacks. Inspect a
        // bounded spread of real regions as well; silence is rejected below.
        anchors.extend(
            (0..32)
                .map(|i| i * signal.len() / 32)
                .filter(|&at| inside(at)),
        );
        if regions.len() > 0 {
            for &(from, end) in regions {
                anchors.extend((0..4).map(|i| from + i * (end - from) / 4));
            }
        }
        anchors.sort_unstable();
        anchors.dedup();
    }
    let stride = anchors.len().div_ceil(96).max(1);
    let mut candidates = Vec::new();
    for position in (variation as usize % stride..anchors.len()).step_by(stride) {
        let from = anchors[position].saturating_sub((rate * 0.004) as usize);
        let end = (from + (rate * 0.5) as usize).min(signal.len());
        if end - from < (rate * 0.025) as usize {
            continue;
        }
        let signature = composer::signature(&hits[from..end], rate)?;
        for role in (0..3).filter(|_| signature.peak >= 0.008 && signature.rms >= 0.001) {
            let signal = hits;
            let voice = &signature.voices[role];
            let raw_start = from + (voice.offset * (end - from) as f64).round() as usize;
            if !inside(raw_start) {
                continue;
            }
            let (reg_lo, reg_hi) = regions
                .iter()
                .copied()
                .find(|&(r_from, r_end)| raw_start >= r_from && raw_start < r_end)
                .unwrap_or((0, signal.len()));
            let start = refine_chop_start(signal, raw_start, rate, reg_lo, reg_hi);
            // A hook kit keeps more drum body; the fill voices carry the detail.
            let lengths = if hook.is_empty() {
                [0.11_f64, 0.085, 0.05]
            } else {
                [0.15, 0.13, 0.06]
            };
            let maximum = lengths[role].min(voice.body_seconds);
            let mut stop = (start + (maximum * rate) as usize).min(signal.len());
            if stop <= start + (rate * 0.015) as usize {
                continue;
            }
            // Keep the attack and trim its decay when it falls below a useful
            // body level. Continuous material simply uses the short maximum.
            let hop = (rate * 0.005).round() as usize;
            let peak = signal[start..stop]
                .chunks(hop)
                .map(level)
                .fold(0.0_f64, f64::max);
            for at in ((start + (rate * 0.025) as usize)..stop).step_by(hop) {
                if level(&signal[at..(at + hop).min(stop)]) < peak * 0.16 {
                    stop = (at + hop).min(stop);
                    break;
                }
            }
            let body = level(&signal[start..stop]);
            let lead = (rate * 0.03) as usize;
            let before = level(&signal[start.saturating_sub(lead)..start]);
            let third = ((stop - start) / 3).max(1);
            let head = level(&signal[start..(start + third).min(stop)]);
            let tail = level(&signal[stop.saturating_sub(third)..stop]);
            let clean = (1.0 - before / body.max(1e-9)).clamp(0.0, 1.0) * 0.6
                + (1.0 - tail / head.max(1e-9)).clamp(0.0, 1.0) * 0.4;
            candidates.push(Candidate {
                from: start,
                end: stop,
                role,
                profile: voice.profile.clone(),
                level: body,
                clean,
                stem: drums.is_some(),
            });
        }
        // Separate sample fragments have their own attack-to-attack bounds.
        // They can cross any number of record revolutions. Different spans
        // retain syllables, answers and longer musical statements.
        let (chop_lo, chop_hi) = regions
            .iter()
            .copied()
            .find(|&(r_from, r_end)| from >= r_from && from < r_end)
            .unwrap_or((0, signal.len()));
        let chop_from = refine_chop_start(signal, anchors[position], rate, chop_lo, chop_hi);
        let skip = [1, 2, 4, 8][position % 4];
        let stop = anchors.get(position + skip).copied().unwrap_or_else(|| {
            (chop_from + (rate * [0.35, 0.65, 1.1, 2.4][position % 4]) as usize).min(signal.len())
        });
        let stop = stop
            .max(chop_from + (rate * 0.18) as usize)
            .min(chop_from + (rate * 3.2) as usize)
            .min(signal.len());
        if stop > chop_from + (rate * 0.15) as usize {
            let profile = pattern::source_profile(&signal[chop_from..stop], rate);
            candidates.push(Candidate {
                from: chop_from,
                end: stop,
                role: 3,
                profile,
                level: level(&signal[chop_from..stop]),
                clean: 0.0,
                stem: false,
            });
        }
    }
    let maximum = candidates.iter().map(|c| c.level).fold(0.0_f64, f64::max);
    let mut chosen: Vec<&Candidate> = Vec::new();
    let mut pads = hook;
    let slices = pads.len();
    for (seat, &role) in seats.iter().enumerate() {
        let rank = |c: &Candidate| {
            let same_role: Vec<_> = chosen.iter().filter(|old| old.role == role).collect();
            let novelty = same_role
                .iter()
                .map(|old| {
                    let timbre = distance(&old.profile, &c.profile);
                    let length = ((old.end - old.from) as f64 / (c.end - c.from).max(1) as f64)
                        .ln()
                        .abs()
                        .min(1.0);
                    if role == 3 {
                        timbre * 0.5 + length * 0.5
                    } else {
                        timbre
                    }
                })
                .fold(1.0_f64, f64::min);
            let spread = chosen
                .iter()
                .map(|old| old.from.abs_diff(c.from) as f64 / (rate * 2.0))
                .fold(1.0_f64, f64::min)
                .min(1.0);
            colour(&c.profile, role) * 0.5
                + (c.level / maximum.max(1e-9)).sqrt() * 0.1
                + novelty * 0.18
                + spread * 0.1
                + noise(variation, c.from, seat) * 0.12
                + if slices > 0 { c.clean * 0.16 } else { 0.0 }
        };
        let mut options: Vec<_> = candidates
            .iter()
            .filter(|c| {
                c.role == role
                    && c.level >= maximum * 0.04
                    && chosen
                        .iter()
                        .all(|old| old.from.abs_diff(c.from) as f64 > rate * 0.035)
            })
            .collect();
        options.sort_by(|a, b| rank(b).total_cmp(&rank(a)).then(a.from.cmp(&b.from)));
        // Rotate among several good candidates, not just tiny changes in
        // their ranking. Repeated NEW BEAT genuinely changes source material.
        let top = options.len().min(4);
        if top == 0 {
            continue;
        }
        options[..top].rotate_left(variation as usize % top);
        for candidate in options {
            let audio = if candidate.stem { hits } else { signal };
            let mut signature = composer::signature(&audio[candidate.from..candidate.end], rate)?;
            if pads
                .iter()
                .any(|p: &SamplePad| p.signature.fingerprint == signature.fingerprint)
            {
                continue;
            }
            // This is the instrument's actual sound. Audition, composition,
            // model descriptors and export all reference this exact crop.
            let profile = signature.profile.clone();
            for voice in &mut signature.voices {
                voice.offset = 0.0;
                voice.body_seconds = signature.seconds;
                voice.profile = profile.clone();
            }
            signature.profile.onset_ratio = 0.0;
            let start_frame = (candidate.from as f64 * frame_scale).round() as usize;
            let frame_count =
                ((candidate.end - candidate.from) as f64 * frame_scale).round() as usize;
            let frame_count = frame_count.min(source_frames.saturating_sub(start_frame));
            if frame_count == 0 {
                continue;
            }
            pads.push(SamplePad {
                index: pads.len(),
                start_frame,
                frame_count,
                rate: 1.0,
                profile,
                signature,
                waveform: crate::waveform_envelope(&audio[candidate.from..candidate.end], 40),
                role: ["LOW", "SNAP", "TOP", "CHOP"][role].into(),
                // Geometry is supplied later solely for the source display.
                ring: 0.0,
                score: rank(candidate),
                rung: 0.0,
                slice: None,
                release: 1.0,
                source: if candidate.stem {
                    Source::Drums
                } else {
                    Source::Mix
                },
            });
            chosen.push(candidate);
            break;
        }
    }
    if pads.len() == slices {
        return Err("No audible sample material was found.".into());
    }
    for (index, pad) in pads.iter_mut().enumerate() {
        pad.index = index;
    }
    Ok(pads)
}

#[cfg(test)]
mod release_tests {
    use super::*;

    /// A tone at half level from `from` to `until` in a quiet signal.
    fn sung(len: usize, from: usize, until: usize) -> Vec<f32> {
        (0..len)
            .map(|at| if (from..until).contains(&at) { ((at as f32) * 0.3).sin() * 0.5 } else { 0.0 })
            .collect()
    }

    #[test]
    fn a_word_that_runs_over_the_beat_releases_past_it() {
        let rate = 12000.0;
        // Sung from 1000 to 7200: 1200 frames past the beat at 6000.
        let voice = sung(12000, 1000, 7200);
        let release = voice_release(&voice, 0, 6000, 12000, 0.0, rate);
        let past = (release - 1.0) * 6000.0;
        assert!((1150.0..=1450.0).contains(&past), "release ran {past} frames past the beat");
    }

    #[test]
    fn a_word_that_ends_before_the_beat_does_not_release() {
        let rate = 12000.0;
        let voice = sung(12000, 1000, 5000);
        assert_eq!(voice_release(&voice, 0, 6000, 12000, 0.0, rate), 1.0);
    }

    #[test]
    fn the_next_slices_word_bounds_the_release() {
        let rate = 12000.0;
        // Sung right through; the next slice's word rises a quarter in.
        let voice = sung(12000, 1000, 12000);
        let release = voice_release(&voice, 0, 6000, 12000, 0.25, rate);
        let past = (release - 1.0) * 6000.0;
        assert!(past > 0.0 && past <= 1500.0, "release ran {past} frames past the beat");
    }

    #[test]
    fn a_ring_stops_at_an_attack_on_the_beat() {
        let rate = 12000.0;
        let signal = sung(12000, 0, 12000);
        // An attack lands 10 frames after the beat: the slice ends there.
        assert_eq!(ring_release(&signal, &[6010], 0, 6000, 12000, rate), 1.0);
        // No attack until 900 frames in: the ring runs to it.
        let release = ring_release(&signal, &[6900], 0, 6000, 12000, rate);
        let past = (release - 1.0) * 6000.0;
        assert!((800.0..=900.0).contains(&past), "ring ran {past} frames past the beat");
    }
}
