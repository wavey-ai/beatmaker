//! Shared Beatmaker record sampling and MPC composition.
//!
//! The reducer owns record steps, targets, and proposals. The source API
//! uses that reducer for both interactive and automated pad deals.
//! The pattern composer and finite arranger share pad signatures and one
//! musical clock. Platform clients supply controls, storage, and playback.

use serde::{Deserialize, Serialize};

use crate::needle_fit::{
    self, ProposalContext, Reach, RingScore, Step, StepKind, StepProposal, StepsPerformance, RUNGS,
};
use crate::scratch_performance_schema::ScratchPerformanceWorld;

mod instrument;
pub mod programme;
pub mod rhythm;
pub mod source;
pub mod stems;
pub mod styles;
pub use crate::beat_composer as composer;
pub use crate::beat_pattern as pattern;

pub const BEATMAKER_SCHEMA_VERSION: u32 = 1;
/// A bar's worth of platter steps, as the lane shows them.
pub const STEP_COUNT: u32 = 8;
pub const MAXIMUM_STEPS: usize = 64;
pub const MAXIMUM_TURNS: u32 = 16;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BeatmakerStep {
    pub id: String,
    pub kind: StepKind,
    pub ring_start_frame: u64,
    pub rung: f64,
    pub rpm: f64,
    pub turns: u32,
    /// The ring shifted off the seam, in turns, within `SWING_TURNS`.
    #[serde(default)]
    pub swing: f64,
    /// Whether the heads stand behind the needle for this step: the room's
    /// THREE NEEDLES as it stood when the ring was laid.
    #[serde(default = "needles_out")]
    pub needles: bool,
    /// How many of this step's turns the motor is given to reach its RPM.
    /// Zero is a cut on the seam; above zero the compile writes the glide
    /// out as a ramp of `pitch` events and the tear is in the log.
    #[serde(default)]
    pub glide: u32,
    /// WOBBLE: an LFO on the step's RPM — depth as a fraction, rate in
    /// hertz. Zero either way is no wobble.
    #[serde(default)]
    pub wobble_depth: f64,
    #[serde(default)]
    pub wobble_hz: f64,
    pub score: RingScore,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BeatmakerDocument {
    pub schema_version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<Reach>,
    #[serde(default)]
    pub steps: Vec<BeatmakerStep>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal: Option<StepProposal>,
    /// The tune's tempo and the speed it was cut at: what every score is
    /// measured against.
    pub bpm: f64,
    pub cut_rpm: f64,
    /// The side, scored per ring, as the last `propose` left it. Kept so a
    /// proposal can be recomputed after a step without re-sending it — and
    /// dropped by `kept()` before the document goes into a take's note,
    /// where a thousand ring scores are a thousand rows nobody reads.
    #[serde(default)]
    pub side: Vec<RingScore>,
}

impl BeatmakerDocument {
    pub fn new(bpm: f64, cut_rpm: f64) -> Self {
        Self {
            schema_version: BEATMAKER_SCHEMA_VERSION,
            target: None,
            steps: Vec::new(),
            proposal: None,
            bpm,
            cut_rpm,
            side: Vec::new(),
        }
    }

    /// The document as it is kept beside a take: the bar and what it was
    /// aimed at, without the scored side or the proposal standing when DUB
    /// was pressed. Both are working state — the side is around a thousand
    /// rows — and neither reopens the beat for editing.
    pub fn kept(&self) -> Self {
        Self {
            side: Vec::new(),
            proposal: None,
            ..self.clone()
        }
    }

    fn platter_proposals(&self) -> Vec<StepProposal> {
        self.steps
            .iter()
            .filter(|step| step.kind == StepKind::Platter)
            .map(|step| StepProposal {
                start_frame: step.ring_start_frame,
                rung: step.rung,
                rpm: step.rpm,
                reason: String::new(),
                score: step.score.three_step,
            })
            .collect()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum BeatmakerAction {
    /// A genre chip: the reach that names the RPM and the rung.
    SetTarget {
        genre: String,
        fader_min_rpm: f64,
        fader_max_rpm: f64,
        /// The tune's own rungs, measured off its envelope, so the chip
        /// weighs the feel by what this record actually does. Absent
        /// before the record has been sensed; then the arithmetic decides
        /// alone.
        #[serde(default)]
        rung_fits: Vec<needle_fit::RungFit>,
    },
    /// The hand locked a ring: it becomes a step, scored.
    LockRing {
        id: String,
        score: RingScore,
        #[serde(default)]
        rung: Option<f64>,
        #[serde(default)]
        rpm: Option<f64>,
        #[serde(default)]
        step_kind: Option<StepKind>,
        #[serde(default)]
        turns: Option<u32>,
        #[serde(default)]
        needles: Option<bool>,
    },
    /// The proposal on the lane, taken as the next step.
    TakeProposal {
        id: String,
        score: RingScore,
        #[serde(default)]
        needles: Option<bool>,
    },
    SetStepKind {
        id: String,
        step_kind: StepKind,
    },
    SetStepRung {
        id: String,
        rung: f64,
    },
    SetStepRpm {
        id: String,
        rpm: f64,
    },
    SetStepTurns {
        id: String,
        turns: u32,
    },
    SetStepGlide {
        id: String,
        glide: u32,
    },
    SetStepSwing {
        id: String,
        swing: f64,
    },
    SetStepNeedles {
        id: String,
        needles: bool,
    },
    SetStepWobble {
        id: String,
        depth: f64,
        hz: f64,
    },
    RemoveStep {
        id: String,
    },
    Clear,
    /// The side's rings, scored, and where the needle is: the autopilot
    /// says what it would take next.
    Propose {
        side: Vec<RingScore>,
        needle_frame: u64,
        context: ProposalContext,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BeatmakerTransitionInput {
    pub document: BeatmakerDocument,
    pub action: BeatmakerAction,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BeatmakerTransition {
    pub document: BeatmakerDocument,
    pub changed: bool,
}

/// A step's rung is any spacing the heads can stand at, between the first
/// rung and the last: a record's own division of a turn is on no fixed
/// rung, and snapping it to one put the heads back off the beat.
fn clamp_rung(rung: f64) -> f64 {
    if rung.is_finite() {
        rung.clamp(needle_fit::RUNG_MINIMUM, needle_fit::RUNG_MAXIMUM)
    } else {
        RUNGS[4]
    }
}

fn clamp_rpm(rpm: f64) -> f64 {
    if rpm.is_finite() {
        rpm.clamp(16.0, 90.0)
    } else {
        45.0
    }
}

fn clamp_turns(turns: u32) -> u32 {
    turns.clamp(1, MAXIMUM_TURNS)
}

fn needles_out() -> bool {
    true
}

fn clamp_swing(swing: f64) -> f64 {
    if swing.is_finite() {
        swing.clamp(-needle_fit::SWING_TURNS, needle_fit::SWING_TURNS)
    } else {
        0.0
    }
}

/// WOBBLE's two, held to the ceilings the compile holds them to.
///
/// The same clamp `needle_fit::wobble_rpm` applies when it writes the ramp
/// out, done here as well so the document says what will be played rather
/// than what was asked for: a depth the compile is going to cut to 0.12 is
/// not the step's depth, and a step that reads back differently from how it
/// sounds is the bug this room is easiest to write.
fn clamp_wobble(depth: f64, hz: f64) -> (f64, f64) {
    (
        if depth.is_finite() {
            depth.clamp(0.0, needle_fit::WOBBLE_DEPTH_MAXIMUM)
        } else {
            0.0
        },
        if hz.is_finite() {
            hz.clamp(0.0, needle_fit::WOBBLE_HZ_MAXIMUM)
        } else {
            0.0
        },
    )
}

/// A glide cannot outrun the step it belongs to: the motor has the step's
/// turns to reach the speed and no more.
fn clamp_glide(glide: u32, turns: u32) -> u32 {
    glide.min(turns)
}

/// One edit to the room's document.
pub fn transition_beatmaker(input: BeatmakerTransitionInput) -> BeatmakerTransition {
    let mut document = input.document;
    if document.schema_version != BEATMAKER_SCHEMA_VERSION {
        document = BeatmakerDocument::new(document.bpm, document.cut_rpm);
    }
    let before = document.clone();
    match input.action {
        BeatmakerAction::SetTarget {
            genre,
            fader_min_rpm,
            fader_max_rpm,
            rung_fits,
        } => {
            let reaches = needle_fit::reach(
                document.bpm,
                document.cut_rpm,
                fader_min_rpm,
                fader_max_rpm,
                &rung_fits,
            );
            document.target = reaches.into_iter().find(|reach| reach.genre == genre);
        }
        BeatmakerAction::LockRing {
            id,
            score,
            rung,
            rpm,
            step_kind,
            turns,
            needles,
        } => {
            if document.steps.len() < MAXIMUM_STEPS && !id.is_empty() {
                let target = document.target.as_ref();
                document.steps.push(BeatmakerStep {
                    id,
                    kind: step_kind.unwrap_or(StepKind::Platter),
                    ring_start_frame: score.start_frame,
                    rung: clamp_rung(
                        rung.or_else(|| target.map(|reach| reach.rung))
                            .unwrap_or(RUNGS[4]),
                    ),
                    rpm: clamp_rpm(
                        rpm.or_else(|| target.map(|reach| reach.rpm))
                            .unwrap_or(document.cut_rpm),
                    ),
                    turns: clamp_turns(turns.unwrap_or(1)),
                    swing: 0.0,
                    needles: needles.unwrap_or(true),
                    glide: 0,
                    wobble_depth: 0.0,
                    wobble_hz: 0.0,
                    score,
                });
                document.proposal = None;
            }
        }
        BeatmakerAction::TakeProposal { id, score, needles } => {
            if let Some(proposal) = document.proposal.take() {
                if document.steps.len() < MAXIMUM_STEPS && !id.is_empty() {
                    let score = if score.start_frame == proposal.start_frame {
                        score
                    } else {
                        RingScore {
                            start_frame: proposal.start_frame,
                            three_step: proposal.score,
                            lock: 0.0,
                            flip: 0.0,
                            smear: 0.0,
                            onset_density: 0.0,
                        }
                    };
                    document.steps.push(BeatmakerStep {
                        id,
                        kind: StepKind::Platter,
                        ring_start_frame: proposal.start_frame,
                        rung: clamp_rung(proposal.rung),
                        rpm: clamp_rpm(proposal.rpm),
                        turns: 1,
                        swing: 0.0,
                        needles: needles.unwrap_or(true),
                        glide: 0,
                        wobble_depth: 0.0,
                        wobble_hz: 0.0,
                        score,
                    });
                }
            }
        }
        BeatmakerAction::SetStepKind { id, step_kind } => {
            if let Some(step) = document.steps.iter_mut().find(|step| step.id == id) {
                step.kind = step_kind;
            }
        }
        BeatmakerAction::SetStepRung { id, rung } => {
            if let Some(step) = document.steps.iter_mut().find(|step| step.id == id) {
                step.rung = clamp_rung(rung);
            }
        }
        BeatmakerAction::SetStepRpm { id, rpm } => {
            if let Some(step) = document.steps.iter_mut().find(|step| step.id == id) {
                step.rpm = clamp_rpm(rpm);
            }
        }
        BeatmakerAction::SetStepTurns { id, turns } => {
            if let Some(step) = document.steps.iter_mut().find(|step| step.id == id) {
                step.turns = clamp_turns(turns);
                step.glide = clamp_glide(step.glide, step.turns);
            }
        }
        BeatmakerAction::SetStepGlide { id, glide } => {
            if let Some(step) = document.steps.iter_mut().find(|step| step.id == id) {
                step.glide = clamp_glide(glide, step.turns);
            }
        }
        BeatmakerAction::SetStepSwing { id, swing } => {
            if let Some(step) = document.steps.iter_mut().find(|step| step.id == id) {
                step.swing = clamp_swing(swing);
            }
        }
        BeatmakerAction::SetStepNeedles { id, needles } => {
            if let Some(step) = document.steps.iter_mut().find(|step| step.id == id) {
                step.needles = needles;
            }
        }
        BeatmakerAction::SetStepWobble { id, depth, hz } => {
            if let Some(step) = document.steps.iter_mut().find(|step| step.id == id) {
                let (depth, hz) = clamp_wobble(depth, hz);
                step.wobble_depth = depth;
                step.wobble_hz = hz;
            }
        }
        BeatmakerAction::RemoveStep { id } => {
            document.steps.retain(|step| step.id != id);
        }
        BeatmakerAction::Clear => {
            document.steps.clear();
            document.proposal = None;
        }
        BeatmakerAction::Propose {
            side,
            needle_frame,
            context,
        } => {
            document.side = side;
            document.proposal = document.target.as_ref().and_then(|target| {
                needle_fit::propose_next_step(
                    &document.side,
                    &document.platter_proposals(),
                    target,
                    needle_frame,
                    context,
                )
            });
        }
    }
    let changed = document != before;
    BeatmakerTransition { document, changed }
}

/// `Propose`, as it crosses a boundary: the document, the side scored,
/// where the needle is, and the side's geometry.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BeatmakerProposeInput {
    pub document: BeatmakerDocument,
    pub side: Vec<RingScore>,
    pub needle_frame: u64,
    pub context: ProposalContext,
}

/// The autopilot's next step, as a transition: the document with its
/// `proposal` set (or cleared, with no target or no ring found).
pub fn propose_beatmaker(input: BeatmakerProposeInput) -> BeatmakerTransition {
    transition_beatmaker(BeatmakerTransitionInput {
        document: input.document,
        action: BeatmakerAction::Propose {
            side: input.side,
            needle_frame: input.needle_frame,
            context: input.context,
        },
    })
}

/// The bar as a log, as it crosses a boundary.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BeatmakerPerformanceInput {
    pub document: BeatmakerDocument,
    #[serde(default)]
    pub world: ScratchPerformanceWorld,
    pub sample_rate: f64,
    /// The record's own rate, when it is not the output's (a 44.1 kHz
    /// pressing on a 48 kHz deck). Ring starts and the swing are in it.
    #[serde(default)]
    pub source_sample_rate: Option<f64>,
    pub native_rpm: f64,
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
}

pub fn beatmaker_performance(input: BeatmakerPerformanceInput) -> StepsPerformance {
    let id = input
        .id
        .filter(|id| !id.is_empty())
        .unwrap_or_else(|| "beatmaker".to_owned());
    let name = input
        .name
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "BEATMAKER".to_owned());
    document_to_performance_rated(
        &input.document,
        input.world,
        input.sample_rate,
        input.source_sample_rate.unwrap_or(input.sample_rate),
        input.native_rpm,
        &id,
        &name,
    )
}

/// The bar as a log: the document's steps through `steps_to_performance`.
pub fn document_to_performance(
    document: &BeatmakerDocument,
    world: ScratchPerformanceWorld,
    sample_rate: f64,
    native_rpm: f64,
    id: &str,
    name: &str,
) -> StepsPerformance {
    document_to_performance_rated(
        document,
        world,
        sample_rate,
        sample_rate,
        native_rpm,
        id,
        name,
    )
}

pub fn document_to_performance_rated(
    document: &BeatmakerDocument,
    world: ScratchPerformanceWorld,
    sample_rate: f64,
    source_sample_rate: f64,
    native_rpm: f64,
    id: &str,
    name: &str,
) -> StepsPerformance {
    let steps: Vec<Step> = document
        .steps
        .iter()
        .map(|step| Step {
            kind: step.kind,
            ring_start_frame: step.ring_start_frame,
            rung: step.rung,
            rpm: step.rpm,
            turns: step.turns,
            swing: step.swing,
            needles: step.needles,
            glide: step.glide,
            wobble_depth: step.wobble_depth,
            wobble_hz: step.wobble_hz,
        })
        .collect();
    needle_fit::steps_to_performance_rated(
        &steps,
        world,
        sample_rate,
        source_sample_rate,
        native_rpm,
        id,
        name,
    )
}

// MARK: The contract document

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BeatmakerGenre {
    pub id: &'static str,
    pub title: &'static str,
    /// The two zones a genre may be landed in, low and high. A genre is
    /// never one number: dubstep is counted at 140 and felt at 70, and a
    /// record can be put in either by the same fader.
    pub counted_bpm: [f64; 2],
    pub felt_bpm: [f64; 2],
    pub feel: &'static str,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BeatmakerCopy {
    pub title: &'static str,
    pub autopilot: &'static str,
    pub reach: &'static str,
    pub steps: &'static str,
    pub lock: &'static str,
    pub take_proposal: &'static str,
    pub dub_it: &'static str,
    pub bed: &'static str,
    pub platter: &'static str,
    pub found: &'static str,
    pub empty: &'static str,
    pub phase: &'static str,
    pub seam: &'static str,
    pub swing: &'static str,
    pub glide: &'static str,
    pub diff: &'static str,
    pub feel: &'static str,
    pub wobble: &'static str,
    /// The card's honesty: a grid the record's own beat already carries,
    /// and one the heads cannot stand far enough back to make.
    pub grid_in_record: &'static str,
    pub grid_needs: &'static str,
    pub off_ladder: &'static str,
}

/// The room's numbers, once, for both platforms: the ladder, the genres,
/// the thresholds, the words. Layout is each platform's own.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BeatmakerContract {
    pub schema_version: u32,
    pub document_schema_version: u32,
    pub rungs: [f64; 6],
    pub rung_titles: [&'static str; 6],
    /// The SPREAD amount that lands each rung, from the engine's ladder.
    pub rung_amounts: [f64; 6],
    pub genres: Vec<BeatmakerGenre>,
    pub step_count: u32,
    pub maximum_steps: usize,
    pub maximum_turns: u32,
    pub fader_min_rpm: f64,
    pub fader_max_rpm: f64,
    /// How far above its cut speed the reach may take a record, as a
    /// fraction; never below. The genre's feel comes from the heads, not
    /// from slowing the record.
    pub reach_up_limit: f64,
    /// A ring reads as found at and above this three-step fit.
    pub found_threshold: f64,
    /// A rung's flip reads as a pulse at and above this.
    pub flip_threshold: f64,
    /// The find-the-beat lamp's curve: fit → brightness, as `pow`.
    pub lamp_gamma: f64,
    pub phase_scan_step_turns: f64,
    /// Two ring starts closer than this fraction of a turn are one ring.
    pub ring_identity_turns: f64,
    /// How far a step may be swung off its seam, either way, in turns.
    pub swing_turns: f64,
    /// WOBBLE: the depths and rates the editor cycles, and the ceilings the
    /// compile holds a step's own to.
    pub wobble_depths: [f64; 4],
    pub wobble_rates: [f64; 4],
    pub wobble_depth_maximum: f64,
    pub wobble_hz_maximum: f64,
    /// The travel of the PHASE lane, in turns: the lane is the deck's own
    /// nudge over one revolution, not a scrubber of its own.
    pub phase_travel_turns: f64,
    /// A live replay and its offline render are the same take at and below
    /// this many decibels of difference.
    pub parity_decibels: f64,
    pub copy: BeatmakerCopy,
}

pub fn beatmaker_document() -> BeatmakerContract {
    let mut rung_amounts = [0.0; 6];
    for (index, rung) in RUNGS.iter().enumerate() {
        rung_amounts[index] = needle_fit::rung_amount(*rung);
    }
    BeatmakerContract {
        schema_version: 1,
        document_schema_version: BEATMAKER_SCHEMA_VERSION,
        rungs: RUNGS,
        rung_titles: ["1/16", "1/8", "3/16", "1/4", "1/3", "3/8"],
        rung_amounts,
        genres: vec![
            BeatmakerGenre {
                id: "hiphop",
                title: "MPC",
                counted_bpm: [86.0, 96.0],
                felt_bpm: [86.0, 96.0],
                feel: "lock",
            },
            BeatmakerGenre {
                id: "house",
                title: "HOUSE",
                counted_bpm: [120.0, 128.0],
                felt_bpm: [120.0, 128.0],
                feel: "lock",
            },
            BeatmakerGenre {
                id: "garage",
                title: "UKG",
                counted_bpm: [130.0, 136.0],
                felt_bpm: [130.0, 136.0],
                feel: "flip",
            },
            BeatmakerGenre {
                id: "dubstep",
                title: "DUBSTEP",
                counted_bpm: [138.0, 142.0],
                felt_bpm: [69.0, 71.0],
                feel: "flip",
            },
            BeatmakerGenre {
                id: "dub",
                title: "DUB",
                counted_bpm: [70.0, 80.0],
                felt_bpm: [70.0, 80.0],
                feel: "lock",
            },
            BeatmakerGenre {
                id: "footwork",
                title: "FOOTWORK",
                counted_bpm: [158.0, 162.0],
                felt_bpm: [79.0, 81.0],
                feel: "flip",
            },
            BeatmakerGenre {
                id: "jungle",
                title: "JUNGLE",
                counted_bpm: [165.0, 175.0],
                felt_bpm: [82.5, 87.5],
                feel: "lock",
            },
        ],
        step_count: STEP_COUNT,
        maximum_steps: MAXIMUM_STEPS,
        maximum_turns: MAXIMUM_TURNS,
        fader_min_rpm: 16.0,
        fader_max_rpm: 90.0,
        reach_up_limit: needle_fit::REACH_UP_LIMIT,
        found_threshold: needle_fit::FOUND_THRESHOLD,
        flip_threshold: needle_fit::FLIP_THRESHOLD,
        lamp_gamma: 0.6,
        phase_scan_step_turns: 1.0 / 32.0,
        ring_identity_turns: needle_fit::RING_IDENTITY_TURNS,
        swing_turns: needle_fit::SWING_TURNS,
        wobble_depths: [0.0, 0.03, 0.06, 0.10],
        wobble_rates: [0.5, 1.0, 2.0, 4.0],
        wobble_depth_maximum: needle_fit::WOBBLE_DEPTH_MAXIMUM,
        wobble_hz_maximum: needle_fit::WOBBLE_HZ_MAXIMUM,
        phase_travel_turns: 1.0,
        parity_decibels: -60.0,
        copy: BeatmakerCopy {
            title: "BEATMAKER",
            autopilot: "AUTOPILOT",
            reach: "REACH",
            steps: "STEPS · ONE TURN EACH",
            lock: "LOCK ON",
            take_proposal: "TAKE IT",
            dub_it: "DUB IT",
            bed: "BED",
            platter: "PLATTER",
            found: "FOUND",
            empty: "Lock a groove to lay the first step.",
            phase: "NUDGE TOWARD THE LAMP · HOLD TO JUMP",
            seam: "SEAM CLOSES IN",
            swing: "SWING",
            glide: "GLIDE",
            diff: "DIFF",
            feel: "FEEL",
            wobble: "WOBBLE",
            grid_in_record: "IN THE RECORD",
            grid_needs: "NEEDS",
            off_ladder: "OFF THE LADDER",
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ring(start_frame: u64, three_step: f64, onset_density: f64) -> RingScore {
        RingScore {
            start_frame,
            three_step,
            lock: 0.0,
            flip: 0.0,
            smear: 0.0,
            onset_density,
        }
    }

    fn run(document: BeatmakerDocument, action: BeatmakerAction) -> BeatmakerTransition {
        // Every action through JSON both ways, as it crosses the boundary,
        // and camelCase on the way — the variants' fields as well as the
        // documents'.
        let json = serde_json::to_string(&BeatmakerTransitionInput { document, action }).unwrap();
        assert!(
            !json.contains('_'),
            "snake_case crossed the boundary: {json}"
        );
        let input: BeatmakerTransitionInput = serde_json::from_str(&json).unwrap();
        let out = transition_beatmaker(input);
        let round: BeatmakerTransition =
            serde_json::from_str(&serde_json::to_string(&out).unwrap()).unwrap();
        assert_eq!(round, out);
        out
    }

    #[test]
    fn a_bar_is_made_by_locking_taking_and_editing() {
        let document = BeatmakerDocument::new(108.0, 45.0);
        let out = run(
            document,
            BeatmakerAction::SetTarget {
                genre: "dubstep".into(),
                fader_min_rpm: 16.0,
                fader_max_rpm: 90.0,
                rung_fits: Vec::new(),
            },
        );
        assert!(out.changed);
        let target = out.document.target.clone().expect("a target");
        // Dubstep on a 108 is counted at 116.6, up 8 % and no more: the grid
        // is the record's own beat and the rung is the feel's fixed one.
        assert!(target.grid_reachable && !target.grid_from_heads);
        assert!(
            target.rpm >= 45.0 && target.rpm <= 45.0 * 1.08 + 1e-9,
            "the target's speed {}",
            target.rpm
        );
        assert!(
            (target.rung - 1.0 / 3.0).abs() < 1e-9,
            "the target's rung {}",
            target.rung
        );
        // House on the same record needs the heads for its eighths, at the
        // record's own rung 45/(2 × 108), on no fixed rung — and a step laid
        // under that aim carries it exactly.
        let house = run(
            out.document.clone(),
            BeatmakerAction::SetTarget {
                genre: "house".into(),
                fader_min_rpm: 16.0,
                fader_max_rpm: 90.0,
                rung_fits: Vec::new(),
            },
        );
        let aim = house.document.target.clone().expect("a target");
        assert!(aim.grid_from_heads && aim.grid_reachable);
        assert!(
            (aim.rung - 45.0 / 216.0).abs() < 1e-6,
            "house's rung {}",
            aim.rung
        );
        let laid = run(
            house.document,
            BeatmakerAction::LockRing {
                id: "h".into(),
                score: ring(64_000, 0.9, 0.4),
                rung: None,
                rpm: None,
                step_kind: None,
                turns: None,
                needles: None,
            },
        );
        assert!(
            (laid.document.steps[0].rung - aim.rung).abs() < 1e-9,
            "the step's rung {} is not the aim's",
            laid.document.steps[0].rung
        );

        let out = run(
            out.document,
            BeatmakerAction::LockRing {
                id: "s1".into(),
                score: ring(64_000, 0.9, 0.4),
                rung: None,
                rpm: None,
                step_kind: None,
                turns: None,
                needles: None,
            },
        );
        assert!(out.changed);
        assert_eq!(out.document.steps.len(), 1);
        assert_eq!(out.document.steps[0].rung, target.rung);
        assert_eq!(out.document.steps[0].rpm, target.rpm);
        assert_eq!(out.document.steps[0].turns, 1);

        let side: Vec<RingScore> = (0..8)
            .map(|i| {
                ring(
                    i * 64_000,
                    if i % 2 == 0 { 0.8 } else { 0.4 },
                    if i % 2 == 0 { 0.3 } else { 0.05 },
                )
            })
            .collect();
        let context = ProposalContext {
            frames_per_turn: 64_000.0,
            frames_per_beat: 26_666.0,
            beat_phase_frames: None,
        };
        let out = run(
            out.document,
            BeatmakerAction::Propose {
                side,
                needle_frame: 64_000,
                context,
            },
        );
        assert!(out.changed);
        let proposal = out.document.proposal.clone().expect("a proposal");
        assert_ne!(proposal.start_frame, 64_000, "never the ring just taken");
        assert!(proposal.reason.contains("fit"));

        let out = run(
            out.document,
            BeatmakerAction::TakeProposal {
                id: "s2".into(),
                score: ring(proposal.start_frame, 0.8, 0.3),
                needles: None,
            },
        );
        assert!(out.changed);
        assert_eq!(out.document.steps.len(), 2);
        assert!(out.document.proposal.is_none(), "a taken proposal is spent");

        let out = run(
            out.document,
            BeatmakerAction::SetStepKind {
                id: "s2".into(),
                step_kind: StepKind::Bed,
            },
        );
        assert!(out.changed);
        let out = run(
            out.document,
            BeatmakerAction::SetStepTurns {
                id: "s2".into(),
                turns: 99,
            },
        );
        assert_eq!(out.document.steps[1].turns, MAXIMUM_TURNS);
        let out = run(
            out.document,
            BeatmakerAction::SetStepRung {
                id: "s1".into(),
                rung: 0.19,
            },
        );
        assert!(
            (out.document.steps[0].rung - 0.19).abs() < 1e-9,
            "a rung is any spacing the heads can stand at"
        );
        let out = run(
            out.document,
            BeatmakerAction::SetStepRung {
                id: "s1".into(),
                rung: 0.9,
            },
        );
        assert!(
            (out.document.steps[0].rung - 3.0 / 8.0).abs() < 1e-9,
            "and no further than the last rung"
        );
        let out = run(
            out.document,
            BeatmakerAction::SetStepRpm {
                id: "s1".into(),
                rpm: 200.0,
            },
        );
        assert_eq!(out.document.steps[0].rpm, 90.0);
        let unchanged = run(
            out.document.clone(),
            BeatmakerAction::SetStepRpm {
                id: "nope".into(),
                rpm: 40.0,
            },
        );
        assert!(!unchanged.changed);

        let bar = document_to_performance(
            &out.document,
            ScratchPerformanceWorld::default(),
            48_000.0,
            45.0,
            "bar",
            "BAR",
        );
        assert_eq!(bar.beds.len(), 1);
        assert_eq!(
            bar.performance
                .events
                .iter()
                .filter(|e| e.event_type.name() == "locked-groove")
                .count(),
            1
        );
        assert!(
            crate::scratch_performance_schema::normalize_scratch_performance(
                bar.performance,
                48_000.0,
                48_000.0
            )
            .is_ok()
        );

        // GLIDE, SWING and THREE NEEDLES are the step's own, and each is
        // held inside what a step can carry.
        let out = run(
            out.document,
            BeatmakerAction::SetStepTurns {
                id: "s1".into(),
                turns: 4,
            },
        );
        let out = run(
            out.document,
            BeatmakerAction::SetStepGlide {
                id: "s1".into(),
                glide: 99,
            },
        );
        assert_eq!(
            out.document.steps[0].glide, 4,
            "a glide cannot outrun its step"
        );
        let out = run(
            out.document,
            BeatmakerAction::SetStepTurns {
                id: "s1".into(),
                turns: 2,
            },
        );
        assert_eq!(
            out.document.steps[0].glide, 2,
            "shortening the step shortens the glide"
        );
        let out = run(
            out.document,
            BeatmakerAction::SetStepSwing {
                id: "s1".into(),
                swing: 9.0,
            },
        );
        assert!((out.document.steps[0].swing - needle_fit::SWING_TURNS).abs() < 1e-9);
        assert!(
            out.document.steps[0].needles,
            "a step is laid with the heads out"
        );
        let out = run(
            out.document,
            BeatmakerAction::SetStepNeedles {
                id: "s1".into(),
                needles: false,
            },
        );
        assert!(!out.document.steps[0].needles);
        // WOBBLE is the step's own too, held to the compile's ceilings, and
        // the document says what will be played.
        let out = run(
            out.document,
            BeatmakerAction::SetStepWobble {
                id: "s1".into(),
                depth: 0.5,
                hz: 20.0,
            },
        );
        assert!(out.changed);
        assert!(
            (out.document.steps[0].wobble_depth - needle_fit::WOBBLE_DEPTH_MAXIMUM).abs() < 1e-9
        );
        assert!((out.document.steps[0].wobble_hz - needle_fit::WOBBLE_HZ_MAXIMUM).abs() < 1e-9);
        let out = run(
            out.document,
            BeatmakerAction::SetStepWobble {
                id: "s1".into(),
                depth: 0.06,
                hz: 1.0,
            },
        );
        assert!((out.document.steps[0].wobble_depth - 0.06).abs() < 1e-9);
        let out = run(
            out.document,
            BeatmakerAction::SetStepGlide {
                id: "s1".into(),
                glide: 0,
            },
        );
        let wobbling = document_to_performance(
            &out.document,
            ScratchPerformanceWorld::default(),
            48_000.0,
            45.0,
            "wob",
            "WOB",
        );
        assert!(
            wobbling
                .performance
                .events
                .iter()
                .filter(|e| e.event_type.name() == "pitch")
                .count()
                >= 48,
            "the wobble reached the take"
        );
        let bare = document_to_performance(
            &out.document,
            ScratchPerformanceWorld::default(),
            48_000.0,
            45.0,
            "bare",
            "BARE",
        );
        let vfx = bare
            .performance
            .events
            .iter()
            .find(|e| e.event_type.name() == "vinyl-vfx")
            .unwrap();
        assert_eq!(
            vfx.scene,
            Some(0),
            "the heads stay in when the room had them in"
        );

        // What is kept beside a take is the bar, not the working state.
        let mut working = out.document.clone();
        working.side = vec![ring(1, 0.5, 0.5); 3];
        let kept = working.kept();
        assert!(kept.side.is_empty() && kept.proposal.is_none());
        assert_eq!(kept.steps, working.steps);

        let out = run(
            out.document,
            BeatmakerAction::RemoveStep { id: "s1".into() },
        );
        assert_eq!(out.document.steps.len(), 1);
        let out = run(out.document, BeatmakerAction::Clear);
        assert!(out.document.steps.is_empty() && out.changed);
    }

    #[test]
    fn the_contract_carries_the_ladder_and_its_amounts() {
        let contract = beatmaker_document();
        assert_eq!(contract.rungs, RUNGS);
        assert!((contract.rung_amounts[4] - 0.75).abs() < 1e-9);
        assert_eq!(contract.wobble_depths[0], 0.0);
        assert!(contract
            .wobble_rates
            .iter()
            .all(|hz| *hz <= contract.wobble_hz_maximum));
        assert_eq!(contract.genres.len(), 7);
        let json = serde_json::to_string(&contract).unwrap();
        assert!(json.contains("\"rungTitles\""));
    }
}
