//! The serialized shape of a captured scratch performance.
//!
//! A performance is a deterministic replay script: the same events fed to the
//! same engine version through the same gate algorithm have to produce the same
//! audio, on the phone and in the browser. That only holds while both clients
//! agree on the constants, and until now both clients simply declared them —
//! `NativeScratchPerformance.swift` and `scratch-performance-schema.js` each
//! had their own copy, and the two had already fallen out of step on the
//! schema version.
//!
//! This module is the descriptor both clients read instead.

use serde::{Deserialize, Serialize};

/// What this build writes.
pub const SCHEMA_VERSION: u32 = 5;
/// The scratch engine's behavioral revision.
pub const ENGINE_VERSION: u32 = 6;
/// The gate algorithm serialized performances are pinned to.
///
/// The engine crate has moved past this; performances have not. Replaying a
/// take with a different gate is a different take, so this stays put.
pub const GATE_ALGORITHM_VERSION: u32 = 5;
pub const MAXIMUM_EVENTS: u32 = 65_536;
pub const MAXIMUM_EVENTS_PER_RENDER_QUANTUM: u32 = 128;
pub const RENDER_QUANTUM_FRAMES: i64 = 128;
pub const MAXIMUM_RATE: f64 = 16.0;
pub const DEFAULT_REPLAY_SEED: u32 = 0x9e37_79b9;

const FNV_OFFSET_BASIS: u32 = 0x811c_9dc5;
const FNV_PRIME: u32 = 0x0100_0193;

/// Every control that changes what a take sounds like.
///
/// Schema 4 held the first eight — the hand on the record and the fader —
/// and nothing else. Everything the other twenty-six worklet messages did
/// (the pitch, the scenes, the press defects, the wear rate, the loop bus,
/// every layered voice) happened to a take and left no trace in it, which is
/// why a saved performance could not reproduce one.
///
/// The parameter events carry a `field` where one control has several
/// numbers, so this list grows by naming a field rather than by adding a
/// type — and the C ABI's flat event struct does not grow with it.
pub const EVENT_TYPES: [&str; 38] = [
    // The hand, and the fader it plays against.
    "scratch-start",
    "scratch-motion",
    "scratch-end",
    "scratch-preset",
    "scratch-clicks",
    "manual-crossfader",
    "crossfader-touch",
    "slipmat-response",
    // The transport.
    "pitch",
    "volume",
    "transport",
    "playback",
    "needle",
    "seek",
    "nudge",
    "locked-groove",
    // The record's own character.
    "deck-effect",
    "deck-physics",
    "vinyl-vfx",
    "playback-effects",
    "hf-acceleration-limit",
    "stylus-tracing-limit",
    // The crate playing alongside.
    "loop-bus-gain",
    "crate-playback-rate",
    // Clearing an accumulator is an act, not a setting: it is audible, it is
    // not idempotent, and a replay that skipped it would drift.
    "wear-reset",
    // The acoustics rack. Appended so every schema-five ABI code above stays
    // fixed while browser and native can retain the controls the engine grew.
    "surface-gain",
    "texture-scale",
    "riaa-speed-tilt",
    "soft-clip",
    "riaa-voicing",
    "vinyl-voicing",
    "vinyl-voicing-curve",
    "contact-gain",
    "dust-gain",
    "impulse-gain",
    "wear-gain",
    "source-texture-gain",
    // Browser graph state. Native cannot apply this node, but must preserve
    // and validate it so one shared take remains portable.
    "compressor",
];

/// The `field` names `deck-effect` carries.
pub const DECK_EFFECT_FIELDS: [&str; 7] = [
    "eccentricityMm",
    "warpMm",
    "tapDegrees",
    "tapLevel",
    "gateSectors",
    "gateDepth",
    "wearRate",
];

/// The `field` names `deck-physics` carries. Slipmat response has had its
/// own event since schema 4 and keeps it.
pub const DECK_PHYSICS_FIELDS: [&str; 2] = ["bearingFriction", "freeSpinDrive"];

/// The `field` names `playback-effects` carries.
pub const PLAYBACK_EFFECT_FIELDS: [&str; 2] = ["acoustic", "surface"];

/// The `field` names `wear-reset` carries — the accumulators the engine can
/// clear, from `WearScope`.
pub const WEAR_SCOPES: [&str; 4] = ["groove", "halo", "polar", "all"];

/// Every `field` name, in one list, so a field has one code on the C ABI.
///
/// The JSON carries the name. The phone's flat replay event carries a
/// number, and this is the table it is a number into — read from the
/// descriptor by Swift, never declared there, for the same reason the event
/// types are.
pub const FIELD_NAMES: [&str; 15] = [
    "eccentricityMm",
    "warpMm",
    "tapDegrees",
    "tapLevel",
    "gateSectors",
    "gateDepth",
    "wearRate",
    "bearingFriction",
    "freeSpinDrive",
    "acoustic",
    "surface",
    "groove",
    "halo",
    "polar",
    "all",
];

/// A field's code on the C ABI: its index in `FIELD_NAMES`.
pub fn field_code(name: &str) -> Option<u32> {
    FIELD_NAMES
        .iter()
        .position(|candidate| *candidate == name)
        .map(|index| index as u32)
}

pub fn field_name(code: u32) -> Option<&'static str> {
    FIELD_NAMES.get(code as usize).copied()
}

pub const PRESETS: [&str; 8] = [
    "baby",
    "stab",
    "chirp",
    "transform",
    "flare",
    "crab",
    "orbit",
    "drum",
];

/// The replay seed for a take, derived from its identity.
///
/// FNV-1a over UTF-16 code units — the browser hashes `charCodeAt` and Swift
/// hashes `utf16`, so the walk is over code units rather than bytes and the two
/// agree on names outside the BMP as well as inside it.
pub fn replay_seed(identity: &str) -> u32 {
    if identity.is_empty() {
        return DEFAULT_REPLAY_SEED;
    }
    let mut hash = FNV_OFFSET_BASIS;
    for unit in identity.encode_utf16() {
        hash ^= unit as u32;
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    if hash == 0 {
        DEFAULT_REPLAY_SEED
    } else {
        hash
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScratchPerformanceSchema {
    pub schema_version: u32,
    pub engine_version: u32,
    pub gate_algorithm_version: u32,
    pub maximum_events: u32,
    pub maximum_events_per_render_quantum: u32,
    pub render_quantum_frames: i64,
    pub maximum_rate: f64,
    pub default_replay_seed: u32,
    pub replay_seed_offset_basis: u32,
    pub replay_seed_prime: u32,
    pub event_types: &'static [&'static str],
    pub presets: [&'static str; 8],
    pub deck_effect_fields: [&'static str; 7],
    pub deck_physics_fields: [&'static str; 2],
    pub playback_effect_fields: [&'static str; 2],
    pub wear_scopes: [&'static str; 4],
    pub field_names: [&'static str; 15],
}

pub fn scratch_performance_schema() -> ScratchPerformanceSchema {
    ScratchPerformanceSchema {
        schema_version: SCHEMA_VERSION,
        engine_version: ENGINE_VERSION,
        gate_algorithm_version: GATE_ALGORITHM_VERSION,
        maximum_events: MAXIMUM_EVENTS,
        maximum_events_per_render_quantum: MAXIMUM_EVENTS_PER_RENDER_QUANTUM,
        render_quantum_frames: RENDER_QUANTUM_FRAMES,
        maximum_rate: MAXIMUM_RATE,
        default_replay_seed: DEFAULT_REPLAY_SEED,
        replay_seed_offset_basis: FNV_OFFSET_BASIS,
        replay_seed_prime: FNV_PRIME,
        event_types: &EVENT_TYPES,
        presets: PRESETS,
        deck_effect_fields: DECK_EFFECT_FIELDS,
        deck_physics_fields: DECK_PHYSICS_FIELDS,
        playback_effect_fields: PLAYBACK_EFFECT_FIELDS,
        wear_scopes: WEAR_SCOPES,
        field_names: FIELD_NAMES,
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScratchPerformance {
    #[serde(default)]
    pub id: String,
    pub schema_version: u32,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub record_hash: String,
    #[serde(default)]
    pub release_id: String,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub replay_seed: u32,
    pub source_sample_rate: f64,
    pub output_sample_rate: f64,
    #[serde(default)]
    pub duration_frames: i64,
    #[serde(default)]
    pub duration_ms: f64,
    pub engine: ScratchPerformanceEngine,
    pub initial_state: ScratchPerformanceInitialState,
    pub events: Vec<ScratchPerformanceEvent>,
    pub effects: ScratchPerformanceEffects,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScratchPerformanceEngine {
    #[serde(default)]
    pub name: String,
    pub version: u32,
    pub gate_algorithm_version: u32,
    #[serde(default)]
    pub record_profile: String,
    pub native_rpm: f64,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScratchPerformanceInitialState {
    pub position_frames: f64,
    pub rotation_degrees: f64,
    pub rpm: f64,
    pub native_rpm: f64,
    pub playback_rate: f64,
    pub volume: f64,
    pub crossfader: f64,
    pub manual_crossfader: f64,
    pub motor_running: bool,
    pub playing: bool,
    pub needle_lifted: bool,
    pub preset: String,
    pub clicks: i32,
    pub fader_curve: String,
    pub high_frequency_acceleration_limit: f64,
    pub stylus_tracing_limit: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface_gain: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub texture_scale: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub riaa_speed_tilt: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub soft_clip: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub riaa_voicing: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vinyl_voicing: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vinyl_voicing_curve: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contact_gain: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dust_gain: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub impulse_gain: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wear_gain: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_texture_gain: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compressor_enabled: Option<bool>,
    /// The record the take was cut on, as the engine had it at punch-in.
    ///
    /// The events say what the hands did; this says what they did it to.
    /// A take with no world replays on a flat, mint record, which is what
    /// every take cut before the world was kept did anyway — and a replay
    /// that starts from a worn record and a dialled-in press is the only
    /// kind that can match its recording.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub world: Option<ScratchPerformanceWorld>,
}

/// The engine's state that is not an event: the press dials, the physics,
/// the scene, the playback effects, the pressing's seed and the two wear
/// maps. Everything a replay has to set before the first event lands.
///
/// The revolution memory (`polar`) is not here. It is two mebibytes and it
/// is one turn of audio that the scene rewrites every revolution: a replay
/// starts it empty and it is full again within a turn.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ScratchPerformanceWorld {
    pub pressing_seed: u32,
    pub eccentricity_mm: f64,
    pub warp_mm: f64,
    pub tap_degrees: f64,
    pub tap_level: f64,
    pub gate_sectors: i32,
    pub gate_depth: f64,
    pub wear_rate: f64,
    pub bearing_friction: f64,
    pub free_spin_drive: f64,
    pub vfx_scene: u32,
    pub vfx_amount: f64,
    pub acoustic: bool,
    pub surface: bool,
    /// A locked groove's first source frame, or negative for none. A take
    /// cut inside a ring wraps at the ring's end, and a replay that did not
    /// know the ring played on past it.
    pub locked_groove_start: f64,
    /// The WEAR dial's map, one bucket per `WEAR_BUCKET_FRAMES` of source.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub groove_wear: Vec<f32>,
    /// WORN HALO's bins, by phase within one revolution.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub halo_wear: Vec<f32>,
}

impl Default for ScratchPerformanceWorld {
    /// A mint, flat pressing on a stock deck with the effects on: the
    /// record every take was assumed to be cut on before the world was
    /// kept.
    fn default() -> Self {
        Self {
            pressing_seed: 0,
            eccentricity_mm: 0.0,
            warp_mm: 0.0,
            tap_degrees: 0.0,
            tap_level: 0.0,
            gate_sectors: 0,
            gate_depth: 0.0,
            wear_rate: 0.0,
            bearing_friction: 1.0,
            free_spin_drive: 0.0,
            vfx_scene: 0,
            vfx_amount: 1.0,
            acoustic: true,
            surface: true,
            locked_groove_start: -1.0,
            groove_wear: Vec::new(),
            halo_wear: Vec::new(),
        }
    }
}

impl ScratchPerformanceWorld {
    /// Every number brought inside the engine's own range, so the replay
    /// never hands the engine a value it would refuse — and, on the phone,
    /// a refusal is an abort.
    pub fn normalized(mut self) -> Self {
        self.eccentricity_mm = clamp(self.eccentricity_mm, 0.0, 3.0);
        self.warp_mm = clamp(self.warp_mm, 0.0, 4.0);
        self.tap_degrees = clamp(self.tap_degrees, 0.0, 359.0);
        self.tap_level = clamp(self.tap_level, 0.0, 1.0);
        self.gate_sectors = self.gate_sectors.clamp(0, 32);
        self.gate_depth = clamp(self.gate_depth, 0.0, 1.0);
        self.wear_rate = clamp(self.wear_rate, 0.0, 8.0);
        self.bearing_friction = clamp(self.bearing_friction, 0.0, 16.0);
        self.free_spin_drive = clamp(self.free_spin_drive, 0.0, 2.0);
        self.vfx_scene = self.vfx_scene.min(9);
        self.vfx_amount = clamp(self.vfx_amount, 0.0, 1.0);
        self.locked_groove_start =
            if self.locked_groove_start.is_finite() && self.locked_groove_start >= 0.0 {
                self.locked_groove_start
            } else {
                -1.0
            };
        for value in self.groove_wear.iter_mut().chain(self.halo_wear.iter_mut()) {
            *value = if value.is_finite() {
                value.clamp(0.0, 1.0)
            } else {
                0.0
            };
        }
        self
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub enum ScratchPerformanceEventType {
    #[serde(rename = "scratch-start")]
    ScratchStart,
    #[serde(rename = "scratch-motion")]
    ScratchMotion,
    #[serde(rename = "scratch-end")]
    ScratchEnd,
    #[serde(rename = "scratch-preset")]
    ScratchPreset,
    #[serde(rename = "scratch-clicks")]
    ScratchClicks,
    #[serde(rename = "manual-crossfader")]
    ManualCrossfader,
    #[serde(rename = "crossfader-touch")]
    CrossfaderTouch,
    #[serde(rename = "slipmat-response")]
    SlipmatResponse,
    #[serde(rename = "pitch")]
    Pitch,
    #[serde(rename = "volume")]
    Volume,
    #[serde(rename = "transport")]
    Transport,
    #[serde(rename = "playback")]
    Playback,
    #[serde(rename = "needle")]
    Needle,
    #[serde(rename = "seek")]
    Seek,
    #[serde(rename = "nudge")]
    Nudge,
    #[serde(rename = "locked-groove")]
    LockedGroove,
    #[serde(rename = "deck-effect")]
    DeckEffect,
    #[serde(rename = "deck-physics")]
    DeckPhysics,
    #[serde(rename = "vinyl-vfx")]
    VinylVfx,
    #[serde(rename = "playback-effects")]
    PlaybackEffects,
    #[serde(rename = "hf-acceleration-limit")]
    HighFrequencyAccelerationLimit,
    #[serde(rename = "stylus-tracing-limit")]
    StylusTracingLimit,
    #[serde(rename = "loop-bus-gain")]
    LoopBusGain,
    #[serde(rename = "crate-playback-rate")]
    CratePlaybackRate,
    #[serde(rename = "wear-reset")]
    WearReset,
    #[serde(rename = "surface-gain")]
    SurfaceGain,
    #[serde(rename = "texture-scale")]
    TextureScale,
    #[serde(rename = "riaa-speed-tilt")]
    RiaaSpeedTilt,
    #[serde(rename = "soft-clip")]
    SoftClip,
    #[serde(rename = "riaa-voicing")]
    RiaaVoicing,
    #[serde(rename = "vinyl-voicing")]
    VinylVoicing,
    #[serde(rename = "vinyl-voicing-curve")]
    VinylVoicingCurve,
    #[serde(rename = "contact-gain")]
    ContactGain,
    #[serde(rename = "dust-gain")]
    DustGain,
    #[serde(rename = "impulse-gain")]
    ImpulseGain,
    #[serde(rename = "wear-gain")]
    WearGain,
    #[serde(rename = "source-texture-gain")]
    SourceTextureGain,
    #[serde(rename = "compressor")]
    Compressor,
}

impl ScratchPerformanceEventType {
    /// Every type, in `EVENT_TYPES` order — which is the order that gives
    /// each its code on the C ABI.
    pub const ALL: [Self; 38] = [
        Self::ScratchStart,
        Self::ScratchMotion,
        Self::ScratchEnd,
        Self::ScratchPreset,
        Self::ScratchClicks,
        Self::ManualCrossfader,
        Self::CrossfaderTouch,
        Self::SlipmatResponse,
        Self::Pitch,
        Self::Volume,
        Self::Transport,
        Self::Playback,
        Self::Needle,
        Self::Seek,
        Self::Nudge,
        Self::LockedGroove,
        Self::DeckEffect,
        Self::DeckPhysics,
        Self::VinylVfx,
        Self::PlaybackEffects,
        Self::HighFrequencyAccelerationLimit,
        Self::StylusTracingLimit,
        Self::LoopBusGain,
        Self::CratePlaybackRate,
        Self::WearReset,
        Self::SurfaceGain,
        Self::TextureScale,
        Self::RiaaSpeedTilt,
        Self::SoftClip,
        Self::RiaaVoicing,
        Self::VinylVoicing,
        Self::VinylVoicingCurve,
        Self::ContactGain,
        Self::DustGain,
        Self::ImpulseGain,
        Self::WearGain,
        Self::SourceTextureGain,
        Self::Compressor,
    ];

    /// The type's code on the C ABI: its index in `EVENT_TYPES`. The first
    /// eight are the codes the phone's bridge has carried since schema 4.
    pub fn code(self) -> u32 {
        Self::ALL
            .iter()
            .position(|candidate| *candidate == self)
            .map_or(0, |index| index as u32)
    }

    pub fn from_code(code: u32) -> Option<Self> {
        Self::ALL.get(code as usize).copied()
    }

    pub fn name(self) -> &'static str {
        EVENT_TYPES[self.code() as usize]
    }

    /// Whether a later event of this type replaces an earlier one inside the
    /// same render quantum.
    ///
    /// A setting is idempotent: two pitch moves in one quantum are one pitch,
    /// and keeping both only spends the density budget. A gesture is a path
    /// and a seek, a nudge or a wear reset is an act — dropping any of those
    /// changes the take.
    pub const fn coalesces(self) -> bool {
        !matches!(
            self,
            Self::ScratchStart
                | Self::ScratchMotion
                | Self::ScratchEnd
                | Self::Seek
                | Self::Nudge
                | Self::WearReset
        )
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScratchPerformanceEvent {
    #[serde(rename = "type")]
    pub event_type: ScratchPerformanceEventType,
    pub frame_offset: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position_frames: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub impulse: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grip: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_playback: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cancelled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clicks: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active: Option<bool>,
    /// Acoustics switches use `enabled` in the web protocol. Kept separate
    /// from transport `active`; the C replay bridge resolves either to its
    /// one boolean slot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pressure: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contact_count: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pointer_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius: Option<f64>,
    /// Which number a multi-valued control is carrying — a `deck-effect`'s
    /// `warpMm`, a `wear-reset`'s `halo`. Named rather than numbered so the
    /// vocabulary grows without the C ABI's flat event struct growing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    /// The vinyl Vfx scene, where `value` is its amount.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scene: Option<u32>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScratchPerformanceEffects {
    pub acoustic: bool,
    pub surface: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slipmat_response: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub full_scratch_grip_locked: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crossfader_touch_active: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crossfader_touch_gain: Option<f64>,
    pub deck_effect_names: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScratchPerformanceNormalizationError {
    UnsupportedSchema(u32),
    InvalidSampleRate,
    TooManyEvents,
    EventsTooDense,
    UnsupportedEngine(u32),
    UnsupportedGateAlgorithm(u32),
}

impl ScratchPerformanceNormalizationError {
    pub fn code(self) -> &'static str {
        match self {
            Self::UnsupportedSchema(_) => "unsupported-schema",
            Self::InvalidSampleRate => "invalid-sample-rate",
            Self::TooManyEvents => "too-many-events",
            Self::EventsTooDense => "events-too-dense",
            Self::UnsupportedEngine(_) => "unsupported-engine",
            Self::UnsupportedGateAlgorithm(_) => "unsupported-gate-algorithm",
        }
    }

    pub fn version(self) -> Option<u32> {
        match self {
            Self::UnsupportedSchema(version)
            | Self::UnsupportedEngine(version)
            | Self::UnsupportedGateAlgorithm(version) => Some(version),
            _ => None,
        }
    }
}

fn finite(value: f64, fallback: f64) -> f64 {
    if value.is_finite() {
        value
    } else {
        fallback
    }
}

fn clamp(value: f64, minimum: f64, maximum: f64) -> f64 {
    finite(value, minimum).clamp(minimum, maximum)
}

fn normalized_preset(value: &str) -> String {
    let preset = value.trim().to_ascii_lowercase();
    if PRESETS.contains(&preset.as_str()) {
        preset
    } else {
        "baby".to_owned()
    }
}

fn normalize_event(
    event: ScratchPerformanceEvent,
    source_scale: f64,
    output_scale: f64,
) -> ScratchPerformanceEvent {
    let frame_offset = ((event.frame_offset.max(0) as f64) * output_scale).round() as i64;
    let event_type = event.event_type;
    let mut normalized = ScratchPerformanceEvent {
        event_type,
        frame_offset: frame_offset.max(0),
        position_frames: None,
        rate: None,
        impulse: None,
        grip: None,
        resume_playback: None,
        cancelled: None,
        preset: None,
        clicks: None,
        value: None,
        active: None,
        enabled: None,
        pressure: None,
        contact_count: None,
        pointer_kind: None,
        radius: None,
        field: None,
        scene: None,
    };
    match normalized.event_type {
        ScratchPerformanceEventType::ScratchStart
        | ScratchPerformanceEventType::ScratchMotion
        | ScratchPerformanceEventType::ScratchEnd => {
            let is_end = event_type == ScratchPerformanceEventType::ScratchEnd;
            normalized.position_frames = Some(
                finite(event.position_frames.unwrap_or(0.0), 0.0)
                    .mul_add(source_scale, 0.0)
                    .max(0.0),
            );
            normalized.rate = Some(clamp(
                event.rate.unwrap_or(0.0),
                -MAXIMUM_RATE,
                MAXIMUM_RATE,
            ));
            normalized.impulse = Some(clamp(event.impulse.unwrap_or(0.0), 0.0, 1.0));
            normalized.grip = Some(if is_end {
                0.0
            } else {
                clamp(event.grip.unwrap_or(1.0), 0.0, 1.0)
            });
            if is_end {
                normalized.resume_playback = Some(event.resume_playback != Some(false));
                normalized.cancelled = Some(event.cancelled == Some(true));
            }
            normalized.pressure = event.pressure.map(|value| clamp(value, 0.0, 1.0));
            normalized.contact_count = event.contact_count.map(|value| value.clamp(0, 10));
            normalized.pointer_kind = event.pointer_kind;
            normalized.radius = event.radius.map(|value| finite(value, 0.0).max(0.0));
        }
        ScratchPerformanceEventType::ScratchPreset => {
            normalized.preset = Some(normalized_preset(event.preset.as_deref().unwrap_or("")));
        }
        ScratchPerformanceEventType::ScratchClicks => {
            normalized.clicks = Some(event.clicks.unwrap_or(1).clamp(1, 8));
        }
        ScratchPerformanceEventType::ManualCrossfader
        | ScratchPerformanceEventType::SlipmatResponse => {
            normalized.value = Some(clamp(event.value.unwrap_or(0.0), 0.0, 1.0));
        }
        ScratchPerformanceEventType::CrossfaderTouch => {
            normalized.value = Some(clamp(event.value.unwrap_or(0.0), 0.0, 1.0));
            normalized.active = Some(event.active == Some(true));
        }
        // The transport. Pitch is an RPM, not a ratio, so the platter it is
        // replayed on does not have to be the one it was played on.
        ScratchPerformanceEventType::Pitch => {
            normalized.value = Some(clamp(event.value.unwrap_or(45.0), 0.0, 240.0));
        }
        ScratchPerformanceEventType::Volume => {
            normalized.value = Some(clamp(event.value.unwrap_or(1.0), 0.0, 4.0));
        }
        ScratchPerformanceEventType::Transport
        | ScratchPerformanceEventType::Playback
        | ScratchPerformanceEventType::Needle => {
            normalized.active = Some(event.active == Some(true));
        }
        ScratchPerformanceEventType::Seek => {
            normalized.position_frames = Some(
                finite(event.position_frames.unwrap_or(0.0), 0.0)
                    .mul_add(source_scale, 0.0)
                    .max(0.0),
            );
        }
        // A nudge is a delta and it is signed: it is the one transport event
        // that cannot be replaced by a later one, because two nudges are
        // further than one.
        ScratchPerformanceEventType::Nudge => {
            let frames = finite(event.value.unwrap_or(0.0), 0.0) * source_scale;
            normalized.value = Some(frames);
        }
        // Off is `active: false`; the ring's start is a source frame.
        ScratchPerformanceEventType::LockedGroove => {
            normalized.active = Some(event.active == Some(true));
            normalized.position_frames = Some(
                finite(event.position_frames.unwrap_or(0.0), 0.0)
                    .mul_add(source_scale, 0.0)
                    .max(0.0),
            );
        }
        // The named parameters. The engine validates each range on the way
        // in and rejects what it will not take, so normalisation keeps the
        // name and the number finite rather than duplicating that table and
        // letting the two drift.
        ScratchPerformanceEventType::DeckEffect | ScratchPerformanceEventType::DeckPhysics => {
            normalized.field = event.field;
            normalized.value = Some(finite(event.value.unwrap_or(0.0), 0.0));
        }
        ScratchPerformanceEventType::PlaybackEffects => {
            normalized.field = event.field;
            normalized.active = Some(event.active == Some(true));
        }
        ScratchPerformanceEventType::VinylVfx => {
            normalized.scene = Some(event.scene.unwrap_or(0));
            normalized.value = Some(clamp(event.value.unwrap_or(1.0), 0.0, 1.0));
        }
        ScratchPerformanceEventType::HighFrequencyAccelerationLimit
        | ScratchPerformanceEventType::StylusTracingLimit
        | ScratchPerformanceEventType::LoopBusGain => {
            normalized.value = Some(clamp(event.value.unwrap_or(0.0), 0.0, 1.0));
        }
        ScratchPerformanceEventType::CratePlaybackRate => {
            normalized.value = Some(clamp(event.value.unwrap_or(1.0), 0.5, 2.0));
        }
        ScratchPerformanceEventType::WearReset => {
            let scope = event.field.unwrap_or_default();
            normalized.field = Some(if WEAR_SCOPES.contains(&scope.as_str()) {
                scope
            } else {
                "all".to_owned()
            });
        }
        ScratchPerformanceEventType::SurfaceGain
        | ScratchPerformanceEventType::TextureScale
        | ScratchPerformanceEventType::ContactGain
        | ScratchPerformanceEventType::DustGain
        | ScratchPerformanceEventType::ImpulseGain
        | ScratchPerformanceEventType::WearGain
        | ScratchPerformanceEventType::SourceTextureGain => {
            normalized.value = Some(clamp(event.value.unwrap_or(1.0), 0.0, 4.0));
        }
        ScratchPerformanceEventType::RiaaSpeedTilt
        | ScratchPerformanceEventType::SoftClip
        | ScratchPerformanceEventType::Compressor => {
            normalized.enabled = Some(event.enabled.or(event.active).unwrap_or(false));
        }
        ScratchPerformanceEventType::RiaaVoicing => {
            normalized.value = Some(clamp(event.value.unwrap_or(1.0), 0.1, 4.0));
        }
        ScratchPerformanceEventType::VinylVoicing => {
            normalized.value = Some(clamp(event.value.unwrap_or(0.0), 0.0, 1.0));
        }
        ScratchPerformanceEventType::VinylVoicingCurve => {
            normalized.value = Some(clamp(event.value.unwrap_or(0.0).round(), 0.0, 2.0));
        }
    }
    normalized
}

/// The key a coalescing event is replaced on: its type, and the name of the
/// number it carries where it carries several.
fn coalesce_key(event: &ScratchPerformanceEvent) -> (ScratchPerformanceEventType, String) {
    (event.event_type, event.field.clone().unwrap_or_default())
}

/// Canonical replay validation and clock conversion. This is intentionally
/// the Swift behavior that shipped first; both frontends call this function.
pub fn normalize_scratch_performance(
    mut performance: ScratchPerformance,
    target_source_sample_rate: f64,
    target_output_sample_rate: f64,
) -> Result<ScratchPerformance, ScratchPerformanceNormalizationError> {
    if performance.schema_version != SCHEMA_VERSION {
        return Err(ScratchPerformanceNormalizationError::UnsupportedSchema(
            performance.schema_version,
        ));
    }
    if !performance.source_sample_rate.is_finite()
        || performance.source_sample_rate <= 0.0
        || !performance.output_sample_rate.is_finite()
        || performance.output_sample_rate <= 0.0
        || !target_source_sample_rate.is_finite()
        || target_source_sample_rate <= 0.0
        || !target_output_sample_rate.is_finite()
        || target_output_sample_rate <= 0.0
    {
        return Err(ScratchPerformanceNormalizationError::InvalidSampleRate);
    }
    if performance.events.len() > MAXIMUM_EVENTS as usize {
        return Err(ScratchPerformanceNormalizationError::TooManyEvents);
    }
    if performance.engine.version != ENGINE_VERSION {
        return Err(ScratchPerformanceNormalizationError::UnsupportedEngine(
            performance.engine.version,
        ));
    }
    if performance.engine.gate_algorithm_version != GATE_ALGORITHM_VERSION {
        return Err(
            ScratchPerformanceNormalizationError::UnsupportedGateAlgorithm(
                performance.engine.gate_algorithm_version,
            ),
        );
    }

    let source_scale = target_source_sample_rate / performance.source_sample_rate;
    let output_scale = target_output_sample_rate / performance.output_sample_rate;
    let mut events = performance
        .events
        .into_iter()
        .enumerate()
        .map(|(index, event)| (index, normalize_event(event, source_scale, output_scale)))
        .collect::<Vec<_>>();
    events.sort_by(|left, right| {
        left.1
            .frame_offset
            .cmp(&right.1.frame_offset)
            .then(left.0.cmp(&right.0))
    });
    let events = events
        .into_iter()
        .map(|(_, event)| event)
        .collect::<Vec<_>>();

    // Coalesce settings within a render quantum.
    //
    // A pitch fader and a scene macro both move at pointer rate, and a
    // quantum is 128 frames — under three milliseconds. Every move inside one
    // lands on the same frame as far as the engine is concerned, so keeping
    // all of them spends the density budget to no audible end and can trip
    // `EventsTooDense` on a take that was never dense. The last value in a
    // quantum wins, per control.
    //
    // Gestures, seeks, nudges and wear resets are exempt: a scratch is a
    // path, a nudge is cumulative, and a reset is an act.
    let mut keep = vec![true; events.len()];
    let mut seen: Vec<(i64, (ScratchPerformanceEventType, String))> = Vec::new();
    for index in (0..events.len()).rev() {
        let event = &events[index];
        if !event.event_type.coalesces() {
            continue;
        }
        let quantum = event.frame_offset / RENDER_QUANTUM_FRAMES;
        let key = coalesce_key(event);
        if seen
            .iter()
            .any(|(other_quantum, other_key)| *other_quantum == quantum && *other_key == key)
        {
            keep[index] = false;
        } else {
            seen.push((quantum, key));
        }
    }
    let mut kept = keep.iter();
    let events = events
        .into_iter()
        .filter(|_| *kept.next().unwrap_or(&true))
        .collect::<Vec<_>>();

    let mut window_start = 0usize;
    for index in 0..events.len() {
        while window_start < index
            && events[index].frame_offset - events[window_start].frame_offset
                >= RENDER_QUANTUM_FRAMES
        {
            window_start += 1;
        }
        if index - window_start + 1 > MAXIMUM_EVENTS_PER_RENDER_QUANTUM as usize {
            return Err(ScratchPerformanceNormalizationError::EventsTooDense);
        }
    }

    let initial_crossfader = clamp(
        if performance.initial_state.manual_crossfader.is_finite() {
            performance.initial_state.manual_crossfader
        } else {
            performance.initial_state.crossfader
        },
        0.0,
        1.0,
    );
    let initial = &mut performance.initial_state;
    initial.position_frames = (finite(initial.position_frames, 0.0) * source_scale).max(0.0);
    initial.rotation_degrees = finite(initial.rotation_degrees, 0.0);
    initial.rpm = finite(initial.rpm, 0.0).max(0.0);
    initial.native_rpm = finite(initial.native_rpm, 45.0).max(1.0);
    initial.playback_rate = clamp(initial.playback_rate, -MAXIMUM_RATE, MAXIMUM_RATE);
    initial.volume = clamp(initial.volume, 0.0, 1.0);
    initial.crossfader = initial_crossfader;
    initial.manual_crossfader = initial_crossfader;
    initial.preset = normalized_preset(&initial.preset);
    initial.clicks = initial.clicks.clamp(1, 8);
    if initial.fader_curve.is_empty() {
        initial.fader_curve = "sharp-0.08".to_owned();
    }
    initial.high_frequency_acceleration_limit =
        clamp(initial.high_frequency_acceleration_limit, 0.0, 1.0);
    initial.stylus_tracing_limit = clamp(initial.stylus_tracing_limit, 0.0, 1.0);
    initial.surface_gain = initial.surface_gain.map(|value| clamp(value, 0.0, 4.0));
    initial.texture_scale = initial.texture_scale.map(|value| clamp(value, 0.0, 4.0));
    initial.riaa_voicing = initial.riaa_voicing.map(|value| clamp(value, 0.1, 4.0));
    initial.vinyl_voicing = initial.vinyl_voicing.map(|value| clamp(value, 0.0, 1.0));
    initial.vinyl_voicing_curve = initial.vinyl_voicing_curve.map(|value| value.min(2));
    initial.contact_gain = initial.contact_gain.map(|value| clamp(value, 0.0, 4.0));
    initial.dust_gain = initial.dust_gain.map(|value| clamp(value, 0.0, 4.0));
    initial.impulse_gain = initial.impulse_gain.map(|value| clamp(value, 0.0, 4.0));
    initial.wear_gain = initial.wear_gain.map(|value| clamp(value, 0.0, 4.0));
    initial.source_texture_gain = initial
        .source_texture_gain
        .map(|value| clamp(value, 0.0, 4.0));
    initial.world = initial
        .world
        .take()
        .map(ScratchPerformanceWorld::normalized);

    let derived_duration = events.last().map(|event| event.frame_offset).unwrap_or(0);
    let scaled_duration =
        ((performance.duration_frames.max(0) as f64) * output_scale).round() as i64;
    let duration_frames = derived_duration.max(scaled_duration);
    performance.schema_version = SCHEMA_VERSION;
    performance.replay_seed = if performance.replay_seed == 0 {
        DEFAULT_REPLAY_SEED
    } else {
        performance.replay_seed
    };
    performance.source_sample_rate = target_source_sample_rate;
    performance.output_sample_rate = target_output_sample_rate;
    performance.duration_frames = duration_frames;
    performance.duration_ms = duration_frames as f64 / target_output_sample_rate * 1_000.0;
    performance.engine.name = if performance.engine.name.is_empty() {
        "vin.yl.player.acoustic".to_owned()
    } else {
        performance.engine.name
    };
    performance.engine.version = performance.engine.version.max(1);
    performance.engine.gate_algorithm_version = performance.engine.gate_algorithm_version.max(1);
    performance.engine.native_rpm = finite(performance.engine.native_rpm, 45.0).max(1.0);
    performance.events = events;
    Ok(performance)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_identity_falls_back_to_the_golden_ratio_seed() {
        assert_eq!(replay_seed(""), 0x9e37_79b9);
    }

    #[test]
    fn seed_matches_the_javascript_and_swift_walk() {
        // FNV-1a over UTF-16 code units, computed independently.
        let mut expected: u32 = 0x811c_9dc5;
        for unit in "take-1".encode_utf16() {
            expected ^= unit as u32;
            expected = expected.wrapping_mul(0x0100_0193);
        }
        assert_eq!(replay_seed("take-1"), expected);
        assert_ne!(replay_seed("take-1"), replay_seed("take-2"));
    }

    #[test]
    fn descriptor_pins_the_versions_both_clients_serialize() {
        let schema = scratch_performance_schema();
        assert_eq!(schema.schema_version, 5);
        assert_eq!(schema.engine_version, 6);
        assert_eq!(schema.gate_algorithm_version, 5);
        assert_eq!(schema.maximum_events, 65_536);
        assert_eq!(schema.render_quantum_frames, 128);
        assert_eq!(schema.event_types.len(), 38);
        assert_eq!(schema.deck_effect_fields.len(), 7);
        assert_eq!(schema.wear_scopes[3], "all");
        assert_eq!(schema.field_names.len(), 15);
        assert_eq!(schema.presets[0], "baby");
    }

    #[test]
    fn settings_coalesce_inside_a_quantum_and_acts_do_not() {
        // Four pitch moves and three nudges inside one 128-frame quantum,
        // plus one pitch in the next.
        let mut events = Vec::new();
        for (offset, rpm) in [(0_i64, 45.0), (20, 46.0), (60, 47.0), (100, 48.0)] {
            events.push(serde_json::json!({
                "type": "pitch", "frameOffset": offset, "value": rpm
            }));
        }
        for offset in [10_i64, 40, 90] {
            events.push(serde_json::json!({
                "type": "nudge", "frameOffset": offset, "value": 12.0
            }));
        }
        events.push(serde_json::json!({
            "type": "pitch", "frameOffset": 130, "value": 33.0
        }));
        // Two different deck-effect fields in one quantum are two controls.
        events.push(serde_json::json!({
            "type": "deck-effect", "frameOffset": 5, "field": "warpMm", "value": 1.5
        }));
        events.push(serde_json::json!({
            "type": "deck-effect", "frameOffset": 6, "field": "wearRate", "value": 0.5
        }));
        events.push(serde_json::json!({
            "type": "deck-effect", "frameOffset": 7, "field": "warpMm", "value": 2.5
        }));

        let performance: ScratchPerformance =
            serde_json::from_value(performance_with(events)).unwrap();
        let normalized = normalize_scratch_performance(performance, 48_000.0, 48_000.0)
            .expect("performance should normalize");

        let pitches = normalized
            .events
            .iter()
            .filter(|event| event.event_type == ScratchPerformanceEventType::Pitch)
            .collect::<Vec<_>>();
        assert_eq!(pitches.len(), 2, "a quantum should keep one pitch");
        assert_eq!(
            pitches[0].value,
            Some(48.0),
            "the last value in the quantum wins"
        );
        assert_eq!(pitches[1].value, Some(33.0), "the next quantum is its own");

        let nudges = normalized
            .events
            .iter()
            .filter(|event| event.event_type == ScratchPerformanceEventType::Nudge)
            .count();
        assert_eq!(nudges, 3, "a nudge is cumulative and must not be dropped");

        let warps = normalized
            .events
            .iter()
            .filter(|event| event.field.as_deref() == Some("warpMm"))
            .collect::<Vec<_>>();
        assert_eq!(warps.len(), 1, "one field coalesces to one");
        assert_eq!(warps[0].value, Some(2.5));
        assert!(
            normalized
                .events
                .iter()
                .any(|event| event.field.as_deref() == Some("wearRate")),
            "a different field is a different control"
        );
    }

    #[test]
    fn every_type_has_one_code_and_it_is_its_place_in_the_vocabulary() {
        for (index, name) in EVENT_TYPES.iter().enumerate() {
            let event_type = ScratchPerformanceEventType::ALL[index];
            assert_eq!(event_type.name(), *name);
            assert_eq!(event_type.code(), index as u32);
            assert_eq!(
                ScratchPerformanceEventType::from_code(index as u32),
                Some(event_type)
            );
        }
        assert_eq!(ScratchPerformanceEventType::from_code(38), None);
        // The eight codes the phone's bridge already carries do not move.
        assert_eq!(ScratchPerformanceEventType::ScratchStart.code(), 0);
        assert_eq!(ScratchPerformanceEventType::SlipmatResponse.code(), 7);
        assert_eq!(field_code("warpMm"), Some(1));
        assert_eq!(field_code("halo"), Some(12));
        assert_eq!(field_name(14), Some("all"));
        assert_eq!(field_code("nonsense"), None);
        for name in DECK_EFFECT_FIELDS
            .iter()
            .chain(DECK_PHYSICS_FIELDS.iter())
            .chain(PLAYBACK_EFFECT_FIELDS.iter())
            .chain(WEAR_SCOPES.iter())
        {
            assert!(field_code(name).is_some(), "{name} has no code");
        }
    }

    #[test]
    fn the_world_is_kept_and_brought_into_range() {
        let mut document = performance_with(vec![]);
        document["initialState"]["world"] = serde_json::json!({
            "pressingSeed": 77,
            "eccentricityMm": 9.0,
            "warpMm": 0.5,
            "gateSectors": 64,
            "vfxScene": 6,
            "vfxAmount": 1.5,
            "surface": false,
            "lockedGrooveStart": 4800.5,
            "grooveWear": [0.25, 2.0, -1.0],
            "haloWear": [0.5]
        });
        let performance: ScratchPerformance = serde_json::from_value(document).unwrap();
        let normalized = normalize_scratch_performance(performance, 48_000.0, 48_000.0).unwrap();
        let world = normalized
            .initial_state
            .world
            .expect("the world was dropped");
        assert_eq!(world.pressing_seed, 77);
        assert_eq!(
            world.eccentricity_mm, 3.0,
            "eccentricity was not clamped to the engine's"
        );
        assert_eq!(world.warp_mm, 0.5);
        assert_eq!(world.gate_sectors, 32);
        assert_eq!(world.vfx_scene, 6);
        assert_eq!(world.vfx_amount, 1.0);
        assert!(!world.surface);
        assert!(world.acoustic, "an unstated effect is on");
        assert_eq!(
            world.bearing_friction, 1.0,
            "an unstated bearing is the stock deck"
        );
        assert_eq!(world.locked_groove_start, 4800.5);
        assert_eq!(
            ScratchPerformanceWorld::default().locked_groove_start,
            -1.0,
            "no ring is negative"
        );
        assert_eq!(world.groove_wear, vec![0.25, 1.0, 0.0]);
        assert_eq!(world.halo_wear, vec![0.5]);

        // A take cut before the world was kept has none, and says so.
        let bare: ScratchPerformance = serde_json::from_value(performance_with(vec![])).unwrap();
        let bare = normalize_scratch_performance(bare, 48_000.0, 48_000.0).unwrap();
        assert_eq!(bare.initial_state.world, None);
        let written = serde_json::to_value(&bare).unwrap();
        assert!(written["initialState"].get("world").is_none());
    }

    #[test]
    fn an_unknown_wear_scope_becomes_all() {
        let performance: ScratchPerformance = serde_json::from_value(performance_with(vec![
            serde_json::json!({"type": "wear-reset", "frameOffset": 0, "field": "nonsense"}),
            serde_json::json!({"type": "wear-reset", "frameOffset": 400, "field": "halo"}),
        ]))
        .unwrap();
        let normalized = normalize_scratch_performance(performance, 48_000.0, 48_000.0).unwrap();
        assert_eq!(normalized.events[0].field.as_deref(), Some("all"));
        assert_eq!(normalized.events[1].field.as_deref(), Some("halo"));
    }

    /// A minimal schema-5 performance carrying the given events.
    fn performance_with(events: Vec<serde_json::Value>) -> serde_json::Value {
        serde_json::json!({
            "id": "take-1",
            "schemaVersion": 5,
            "sourceSampleRate": 48_000.0,
            "outputSampleRate": 48_000.0,
            "engine": {
                "name": "vin.yl.player.acoustic",
                "version": ENGINE_VERSION,
                "gateAlgorithmVersion": GATE_ALGORITHM_VERSION,
                "recordProfile": "single45",
                "nativeRpm": 45.0
            },
            "initialState": {
                "positionFrames": 0.0, "rotationDegrees": 0.0, "rpm": 45.0,
                "nativeRpm": 45.0, "playbackRate": 1.0, "volume": 1.0,
                "crossfader": 0.5, "manualCrossfader": 0.5, "motorRunning": true,
                "playing": true, "needleLifted": false, "preset": "baby",
                "clicks": 1, "faderCurve": "sharp-0.08",
                "highFrequencyAccelerationLimit": 0.0, "stylusTracingLimit": 0.0
            },
            "events": events,
            "effects": {"acoustic": true, "surface": true, "deckEffectNames": []}
        })
    }

    #[test]
    fn normalization_matches_the_swift_replay_contract() {
        let input = serde_json::json!({
            "id": "take-1",
            "schemaVersion": 5,
            "name": "Take 1",
            "recordHash": "record",
            "releaseId": "release",
            "createdAt": "2026-08-15T00:00:00Z",
            "replaySeed": 0,
            "sourceSampleRate": 24000.0,
            "outputSampleRate": 24000.0,
            "durationFrames": 240,
            "durationMs": 10.0,
            "engine": {
                "name": "",
                "version": 6,
                "gateAlgorithmVersion": 5,
                "recordProfile": "single45",
                "nativeRpm": 45.0
            },
            "initialState": {
                "positionFrames": 12.0,
                "rotationDegrees": 2.0,
                "rpm": 45.0,
                "nativeRpm": 45.0,
                "playbackRate": 1.0,
                "volume": 1.0,
                "crossfader": 0.2,
                "manualCrossfader": 0.7,
                "motorRunning": true,
                "playing": true,
                "needleLifted": false,
                "preset": " CHIRP ",
                "clicks": 9,
                "faderCurve": "",
                "highFrequencyAccelerationLimit": 2.0,
                "stylusTracingLimit": -1.0
            },
            "events": [
                {"type": "scratch-end", "frameOffset": 12, "positionFrames": 6.0,
                 "rate": 20.0, "impulse": 2.0, "grip": 1.0},
                {"type": "scratch-preset", "frameOffset": 4, "preset": "NOPE"}
            ],
            "effects": {"acoustic": true, "surface": false, "deckEffectNames": []}
        });
        let performance: ScratchPerformance = serde_json::from_value(input).unwrap();
        let normalized = normalize_scratch_performance(performance, 48_000.0, 48_000.0)
            .expect("performance should normalize");
        assert_eq!(normalized.initial_state.position_frames, 24.0);
        assert_eq!(normalized.initial_state.preset, "chirp");
        assert_eq!(normalized.initial_state.clicks, 8);
        assert_eq!(normalized.initial_state.fader_curve, "sharp-0.08");
        assert_eq!(normalized.events[0].preset.as_deref(), Some("baby"));
        assert_eq!(normalized.events[1].position_frames, Some(12.0));
        assert_eq!(normalized.events[1].rate, Some(16.0));
        assert_eq!(normalized.events[1].resume_playback, Some(true));
        assert_eq!(normalized.duration_frames, 480);
        assert_eq!(normalized.replay_seed, DEFAULT_REPLAY_SEED);
        assert_eq!(normalized.engine.name, "vin.yl.player.acoustic");
    }
}
