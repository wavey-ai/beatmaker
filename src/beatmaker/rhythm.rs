//! Record relationships shape MPC hats and chops on the shared musical clock.
use crate::beat_pattern::Note;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordPad {
    pub index: usize,
    pub start_turn: f64,
    pub rpm: f64,
    pub rung: f64,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordContext {
    pub source_bpm: f64,
    pub cut_rpm: f64,
    pub pads: Vec<RecordPad>,
}
impl RecordContext {
    pub fn valid(&self) -> bool {
        self.source_bpm.is_finite()
            && (40.0..=220.0).contains(&self.source_bpm)
            && self.cut_rpm.is_finite()
            && (16.0..=90.0).contains(&self.cut_rpm)
            && self.pads.len() <= 16
            && self.pads.iter().enumerate().all(|(index, pad)| {
                pad.index < 16
                    && !self.pads[..index]
                        .iter()
                        .any(|other| other.index == pad.index)
                    && pad.start_turn.is_finite()
                    && (0.0..=10000.0).contains(&pad.start_turn)
                    && pad.rpm.is_finite()
                    && (16.0..=90.0).contains(&pad.rpm)
                    && pad.rung.is_finite()
                    && (1.0 / 16.0..=0.5).contains(&pad.rung)
            })
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Closure {
    pub beats: u32,
    pub turns: u32,
    pub bars: u32,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnCycle {
    pub pad: usize,
    pub seconds_per_turn: f64,
    pub beats_per_turn: f64,
    pub source_beats_per_turn: f64,
    pub phase_turns: f64,
    pub rung: f64,
    pub closure: Option<Closure>,
}

pub fn cycle(record: &RecordContext, pad: usize, bpm: f64) -> Option<TurnCycle> {
    if !record.valid() || !bpm.is_finite() || !(40.0..=220.0).contains(&bpm) {
        return None;
    }
    let pad = record.pads.iter().find(|entry| entry.index == pad)?;
    let beats_per_turn = bpm / pad.rpm;
    let closure = crate::needle_fit::seam(beats_per_turn, 16).map(|(beats, turns)| {
        let multiplier = (1..=4).find(|n| beats * n % 4 == 0).unwrap_or(4);
        Closure {
            beats: beats * multiplier,
            turns: turns * multiplier,
            bars: beats * multiplier / 4,
        }
    });
    Some(TurnCycle {
        pad: pad.index,
        seconds_per_turn: 60.0 / pad.rpm,
        beats_per_turn,
        source_beats_per_turn: record.source_bpm / record.cut_rpm,
        phase_turns: pad.start_turn.fract(),
        rung: pad.rung,
        closure,
    })
}

/// Drums retain their anchors. Record heads control upper-layer accents and nearby pickups.
pub fn shape(notes: &mut Vec<Note>, role: usize, bars: usize, cycle: &TurnCycle, offset: f64) {
    if role < 2 {
        return;
    }
    let steps_per_turn = cycle.beats_per_turn * 4.0;
    let phase = (cycle.phase_turns + offset.clamp(0.0, 1.0)).rem_euclid(1.0);
    let mut candidates = Vec::new();
    for turn in -1..=(bars as f64 * 16.0 / steps_per_turn).ceil() as i32 + 1 {
        for head in [0.0, cycle.rung, cycle.rung * 2.0] {
            let at = (f64::from(turn) + head - phase) * steps_per_turn;
            if at >= 0.0 && at < bars as f64 * 16.0 {
                candidates.push(at);
            }
        }
    }
    candidates.sort_by(f64::total_cmp);
    if role == 2 {
        for note in notes.iter_mut() {
            let distance = candidates
                .iter()
                .map(|at| (at - note.step as f64).abs())
                .fold(f64::INFINITY, f64::min);
            note.velocity = (note.velocity + 0.12 * (1.0 - distance.min(1.0))).min(0.9);
        }
        for bar in 0..bars {
            let mut added = 0;
            for &at in &candidates {
                let step = at.round() as usize;
                if added >= 2
                    || step / 16 != bar
                    || step % 2 == 0
                    || step % 16 >= 14
                    || (at - step as f64).abs() > 0.38
                    || notes.iter().any(|note| note.step == step)
                {
                    continue;
                }
                notes.push(Note {
                    step,
                    velocity: 0.3,
                    length: 0.48,
                    nudge: ((at - step as f64) * 0.4).clamp(-0.15, 0.15),
                    repeats: 1,
                    pitch: 0.0,
                });
                added += 1;
            }
        }
    } else {
        let original: Vec<_> = notes.iter().map(|note| note.step).collect();
        for (index, note) in notes.iter_mut().enumerate() {
            // The first strike of each bar preserves the call-and-response hook.
            if index == 0 || original[index - 1] / 16 != original[index] / 16 {
                continue;
            }
            let bar = note.step / 16;
            let nearby = candidates
                .iter()
                .filter(|at| {
                    let step = at.round() as usize;
                    step / 16 == bar
                        && step < bars * 16
                        && (step as f64 - original[index] as f64).abs() <= 2.0
                        && !(bar % 4 == 3 && step % 16 >= 12)
                        && !original
                            .iter()
                            .enumerate()
                            .any(|(other, position)| other != index && *position == step)
                })
                .min_by(|a, b| {
                    (**a - original[index] as f64)
                        .abs()
                        .total_cmp(&(**b - original[index] as f64).abs())
                });
            if let Some(&at) = nearby {
                note.step = at.round() as usize;
                note.nudge = ((at - note.step as f64) * 0.4).clamp(-0.15, 0.15);
                note.velocity = (note.velocity * 1.06).min(0.9);
            }
        }
    }
    notes.sort_by_key(|note| note.step);
    notes.dedup_by_key(|note| note.step);
}
