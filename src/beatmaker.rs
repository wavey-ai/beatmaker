//! The BEATMAKER's document and its reducer.
//!
//! A room where the person spins a record, locks grooves and plays with
//! the RPM, and an autopilot scores the ring, finds its beat, names the
//! rung and proposes the next step. The room's state — the steps, the
//! target, the proposal — lives here and moves only through
//! `transition_beatmaker`, as the REMIX arrangement and the kit do; the
//! web and the phone hold a document and ask for the next one, and decide
//! nothing musical. Three rules the reducer keeps: a step is only ever a
//! ring the hand locked; the autopilot only proposes; a bar is a take.

use serde::{Deserialize, Serialize};

use crate::needle_fit::{
    self, ProposalContext, Reach, RingScore, Step, StepKind, StepProposal, StepsPerformance, RUNGS,
};
use crate::scratch_performance_schema::ScratchPerformanceWorld;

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
    /// proposal can be recomputed after a step without re-sending it.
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
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum BeatmakerAction {
    /// A genre chip: the reach that names the RPM and the rung.
    SetTarget { genre: String, fader_min_rpm: f64, fader_max_rpm: f64 },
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
    },
    /// The proposal on the lane, taken as the next step.
    TakeProposal { id: String, score: RingScore },
    SetStepKind { id: String, step_kind: StepKind },
    SetStepRung { id: String, rung: f64 },
    SetStepRpm { id: String, rpm: f64 },
    SetStepTurns { id: String, turns: u32 },
    RemoveStep { id: String },
    Clear,
    /// The side's rings, scored, and where the needle is: the autopilot
    /// says what it would take next.
    Propose { side: Vec<RingScore>, needle_frame: u64, context: ProposalContext },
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

fn clamp_rung(rung: f64) -> f64 {
    RUNGS[needle_fit::rung_index(rung)]
}

fn clamp_rpm(rpm: f64) -> f64 {
    if rpm.is_finite() { rpm.clamp(16.0, 90.0) } else { 45.0 }
}

fn clamp_turns(turns: u32) -> u32 {
    turns.clamp(1, MAXIMUM_TURNS)
}

/// One edit to the room's document.
pub fn transition_beatmaker(input: BeatmakerTransitionInput) -> BeatmakerTransition {
    let mut document = input.document;
    if document.schema_version != BEATMAKER_SCHEMA_VERSION {
        document = BeatmakerDocument::new(document.bpm, document.cut_rpm);
    }
    let before = document.clone();
    match input.action {
        BeatmakerAction::SetTarget { genre, fader_min_rpm, fader_max_rpm } => {
            let reaches = needle_fit::reach(document.bpm, document.cut_rpm, fader_min_rpm, fader_max_rpm);
            document.target = reaches.into_iter().find(|reach| reach.genre == genre);
        }
        BeatmakerAction::LockRing { id, score, rung, rpm, step_kind, turns } => {
            if document.steps.len() < MAXIMUM_STEPS && !id.is_empty() {
                let target = document.target.as_ref();
                document.steps.push(BeatmakerStep {
                    id,
                    kind: step_kind.unwrap_or(StepKind::Platter),
                    ring_start_frame: score.start_frame,
                    rung: clamp_rung(rung.or_else(|| target.map(|reach| reach.rung)).unwrap_or(RUNGS[4])),
                    rpm: clamp_rpm(rpm.or_else(|| target.map(|reach| reach.rpm)).unwrap_or(document.cut_rpm)),
                    turns: clamp_turns(turns.unwrap_or(1)),
                    score,
                });
                document.proposal = None;
            }
        }
        BeatmakerAction::TakeProposal { id, score } => {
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
            }
        }
        BeatmakerAction::RemoveStep { id } => {
            document.steps.retain(|step| step.id != id);
        }
        BeatmakerAction::Clear => {
            document.steps.clear();
            document.proposal = None;
        }
        BeatmakerAction::Propose { side, needle_frame, context } => {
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
    pub native_rpm: f64,
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
}

pub fn beatmaker_performance(input: BeatmakerPerformanceInput) -> StepsPerformance {
    let id = input.id.filter(|id| !id.is_empty()).unwrap_or_else(|| "beatmaker".to_owned());
    let name = input.name.filter(|name| !name.is_empty()).unwrap_or_else(|| "BEATMAKER".to_owned());
    document_to_performance(&input.document, input.world, input.sample_rate, input.native_rpm, &id, &name)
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
    let steps: Vec<Step> = document
        .steps
        .iter()
        .map(|step| Step {
            kind: step.kind,
            ring_start_frame: step.ring_start_frame,
            rung: step.rung,
            rpm: step.rpm,
            turns: step.turns,
        })
        .collect();
    needle_fit::steps_to_performance(&steps, world, sample_rate, native_rpm, id, name)
}

// MARK: The contract document

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BeatmakerGenre {
    pub id: &'static str,
    pub title: &'static str,
    pub felt_bpm: f64,
    pub counted_bpm: f64,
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
    /// A ring reads as found at and above this three-step fit.
    pub found_threshold: f64,
    /// A rung's flip reads as a pulse at and above this.
    pub flip_threshold: f64,
    /// The find-the-beat lamp's curve: fit → brightness, as `pow`.
    pub lamp_gamma: f64,
    pub phase_scan_step_turns: f64,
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
            BeatmakerGenre { id: "dubstep", title: "DUBSTEP", felt_bpm: 70.0, counted_bpm: 140.0, feel: "flip" },
            BeatmakerGenre { id: "dub", title: "DUB", felt_bpm: 75.0, counted_bpm: 75.0, feel: "lock" },
            BeatmakerGenre { id: "house", title: "HOUSE", felt_bpm: 124.0, counted_bpm: 124.0, feel: "lock" },
            BeatmakerGenre { id: "footwork", title: "FOOTWORK", felt_bpm: 160.0, counted_bpm: 160.0, feel: "flip" },
            BeatmakerGenre { id: "jungle", title: "JUNGLE", felt_bpm: 170.0, counted_bpm: 170.0, feel: "lock" },
        ],
        step_count: STEP_COUNT,
        maximum_steps: MAXIMUM_STEPS,
        maximum_turns: MAXIMUM_TURNS,
        fader_min_rpm: 16.0,
        fader_max_rpm: 90.0,
        found_threshold: needle_fit::FOUND_THRESHOLD,
        flip_threshold: needle_fit::FLIP_THRESHOLD,
        lamp_gamma: 0.6,
        phase_scan_step_turns: 1.0 / 32.0,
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
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ring(start_frame: u64, three_step: f64, onset_density: f64) -> RingScore {
        RingScore { start_frame, three_step, lock: 0.0, flip: 0.0, smear: 0.0, onset_density }
    }

    fn run(document: BeatmakerDocument, action: BeatmakerAction) -> BeatmakerTransition {
        // Every action through JSON both ways, as it crosses the boundary,
        // and camelCase on the way — the variants' fields as well as the
        // documents'.
        let json = serde_json::to_string(&BeatmakerTransitionInput { document, action }).unwrap();
        assert!(!json.contains('_'), "snake_case crossed the boundary: {json}");
        let input: BeatmakerTransitionInput = serde_json::from_str(&json).unwrap();
        let out = transition_beatmaker(input);
        let round: BeatmakerTransition = serde_json::from_str(&serde_json::to_string(&out).unwrap()).unwrap();
        assert_eq!(round, out);
        out
    }

    #[test]
    fn a_bar_is_made_by_locking_taking_and_editing() {
        let document = BeatmakerDocument::new(108.0, 45.0);
        let out = run(document, BeatmakerAction::SetTarget { genre: "dubstep".into(), fader_min_rpm: 16.0, fader_max_rpm: 90.0 });
        assert!(out.changed);
        let target = out.document.target.clone().expect("a target");
        assert!((target.rung - 1.0 / 3.0).abs() < 1e-9);

        let out = run(out.document, BeatmakerAction::LockRing { id: "s1".into(), score: ring(64_000, 0.9, 0.4), rung: None, rpm: None, step_kind: None, turns: None });
        assert!(out.changed);
        assert_eq!(out.document.steps.len(), 1);
        assert_eq!(out.document.steps[0].rung, target.rung);
        assert_eq!(out.document.steps[0].rpm, target.rpm);
        assert_eq!(out.document.steps[0].turns, 1);

        let side: Vec<RingScore> = (0..8).map(|i| ring(i * 64_000, if i % 2 == 0 { 0.8 } else { 0.4 }, if i % 2 == 0 { 0.3 } else { 0.05 })).collect();
        let context = ProposalContext { frames_per_turn: 64_000.0, frames_per_beat: 26_666.0 };
        let out = run(out.document, BeatmakerAction::Propose { side, needle_frame: 64_000, context });
        assert!(out.changed);
        let proposal = out.document.proposal.clone().expect("a proposal");
        assert_ne!(proposal.start_frame, 64_000, "never the ring just taken");
        assert!(proposal.reason.contains("fit"));

        let out = run(out.document, BeatmakerAction::TakeProposal { id: "s2".into(), score: ring(proposal.start_frame, 0.8, 0.3) });
        assert!(out.changed);
        assert_eq!(out.document.steps.len(), 2);
        assert!(out.document.proposal.is_none(), "a taken proposal is spent");

        let out = run(out.document, BeatmakerAction::SetStepKind { id: "s2".into(), step_kind: StepKind::Bed });
        assert!(out.changed);
        let out = run(out.document, BeatmakerAction::SetStepTurns { id: "s2".into(), turns: 99 });
        assert_eq!(out.document.steps[1].turns, MAXIMUM_TURNS);
        let out = run(out.document, BeatmakerAction::SetStepRung { id: "s1".into(), rung: 0.19 });
        assert!((out.document.steps[0].rung - 3.0 / 16.0).abs() < 1e-9, "a rung snaps to the ladder");
        let out = run(out.document, BeatmakerAction::SetStepRpm { id: "s1".into(), rpm: 200.0 });
        assert_eq!(out.document.steps[0].rpm, 90.0);
        let unchanged = run(out.document.clone(), BeatmakerAction::SetStepRpm { id: "nope".into(), rpm: 40.0 });
        assert!(!unchanged.changed);

        let bar = document_to_performance(&out.document, ScratchPerformanceWorld::default(), 48_000.0, 45.0, "bar", "BAR");
        assert_eq!(bar.beds.len(), 1);
        assert_eq!(bar.performance.events.iter().filter(|e| e.event_type.name() == "locked-groove").count(), 1);
        assert!(crate::scratch_performance_schema::normalize_scratch_performance(bar.performance, 48_000.0, 48_000.0).is_ok());

        let out = run(out.document, BeatmakerAction::RemoveStep { id: "s1".into() });
        assert_eq!(out.document.steps.len(), 1);
        let out = run(out.document, BeatmakerAction::Clear);
        assert!(out.document.steps.is_empty() && out.changed);
    }

    #[test]
    fn the_contract_carries_the_ladder_and_its_amounts() {
        let contract = beatmaker_document();
        assert_eq!(contract.rungs, RUNGS);
        assert!((contract.rung_amounts[4] - 0.75).abs() < 1e-9);
        assert_eq!(contract.genres.len(), 5);
        let json = serde_json::to_string(&contract).unwrap();
        assert!(json.contains("\"rungTitles\""));
    }
}
