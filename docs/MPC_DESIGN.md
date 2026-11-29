# Wavey MPC — Psychoacoustic Record Instrument

## 1. What Wavey is building (and what it is not)

Wavey is **not** a DJ booth app, and it is **not** a black-box AI beat generator.

Wavey is a **psychoacoustic record-sampling MPC** built on deterministic DSP, acoustics, and human auditory science — **pure vibes and science steering the musician's hands**, never AI fakery deciding the music for you.

### The clean boundary: Promo vs. Beatmaker (MPC)

Both surfaces run on the shared Rust `beatmaker` engine, with two distinct jobs:

| Surface | Job | Mental model | Primary output |
| --- | --- | --- | --- |
| **Promo (`/promo`)** | **One-shot outcome.** Drop a track and walk away with a beat-matched, mastered soundtrack and film. | Automated arc arranger & video cutter (`HOOK → BUILD → DROP → RELEASE`). | 15 / 30 / 60 s stereo MP4 (`9:16` Story or `4:5` Post). |
| **Beatmaker (`/beatmaker` & in-deck MPC)** | **Playable instrument.** Turn any record into a tactile 16-pad hardware-style MPC tuned to your ears and hands. | Physical sampler + psychoacoustic steering (pads first, zero clutter, vinyl physics at the core). | Live performance, patterns/songs, resampled grooves, stems, MIDI, and share links. |

---

## 2. How psychoacoustics steers the player without AI fakery

Every sound comes from real records. Instead of generating synthetic beats or slapping opaque neural prompts on top, Wavey measures the **physics and human perception** of the record and quietly shapes the instrument so every move feels musical:

1. **Perceptual Key, Scale & Harmonic Gravity (`psychoacoustics::analyze_harmony`)**
   - Measures harmonic chroma (55 Hz – 1.8 kHz perceptual pitch salience) and Krumhansl-Schmuckler tonal correlation to find the record's tonic, mode, Camelot code, and tonal confidence.
   - **Scale-locked 16-Level Pitch**: Playing a chop across 16 pads automatically maps to the record's own natural scale degrees (with tonic and fifth anchored) — or full chromatic when you want tension.
   - **Two-record harmonic fit** (Phase 3 "second record"): Scores how two records sit together harmonically and suggests the exact minimal semitone/RPM shift (`-6..+6`) to lock record B into record A's tonal center.

2. **Perceptual Attack Center — P-Center Alignment (`psychoacoustics::perceptual_attack_offset`)**
   - Humans do not hear a rhythmic hit at its first non-zero sample; we perceive the beat at its **P-center**, shaped by low/mid onset rise time.
   - A soft brush snare, brass stab, or vocal syllable needs 5–25 ms of pre-roll compared to a sharp rimshot to *feel* dead on the beat.
   - Beatmaker measures each pad's P-center automatically so every finger-drum strike and sequenced step lands in the pocket with zero sluggishness.

3. **K-Weighted Perceived Loudness & Spectral Unmasking (`psychoacoustics::kit_balance`)**
   - Peak normalization makes thin hi-hats piercingly loud and sub kicks feel weak. Wavey uses **ITU-R BS.1770 K-weighted loudness** so every pad hits with balanced *perceived* weight under your fingers.
   - Measures 4 perceptual critical-band zones (Sub/Punch `<140 Hz`, Warmth/Mud `140–450 Hz`, Presence `450–3500 Hz`, Air `>3500 Hz`) and crest factor.
   - Detects masking collisions between pads (e.g., overlapping low-mid mud or competing sub bodies) and computes deterministic unmasking guidance: gentle high-pass cutoffs, low-mid dip trims, kick-keyed ducking, and natural stereo spread.

4. **Groove Pocket & Syncopation Science (`psychoacoustics::analyze_groove_pocket` + `needle_fit`)**
   - Measures the record's actual micro-timing swing ratio and transient spacing rather than forcing rigid grid quantization.
   - Pairs the record's natural pocket with **THREE NEEDLES** (`SPREAD` rungs) and **Vinyl VFX** (`SPLIT WALLS`, `WORN HALO`), steering note-repeat and overdub feel toward the record's own human groove.

---

## 3. Tactile hardware ergonomics, the Wavey way

Inspired by the physical immediacy of tactile desktop samplers (Teenage Engineering EP-133 K.O. II / OP-1, Akai MPC, Roland SP-404 MKII), stripped of menus and grounded in vinyl geometry:

- **Pads first, one screen**: The 16 pads are the body of the console. Velocity-by-center, Force Touch / MIDI aftertouch pressure, drag-Y squeeze, momentary **Erase**, and drag-paint step lanes stay one touch away.
- **Hold-to-perform Punch-In Vinyl FX**: Momentary slip-synced gestures that bend the groove while held and snap cleanly back onto the bar on release: **STUTTER**, **BRAKE** (physical platter stop), **REVERSE** (slip rewind), **FILTER**, **NEEDLES** (`THREE NEEDLES` burst), and **DROP** (stem breakdown).
- **One Assignable Performance Fader**: Switches in one tap between `FILTER`, `SPREAD`, `PITCH`, `CRUSH`, and `LEVEL`, recording live step motion when **Rec** is armed.
- **4 Stem Groups (`DRUMS` · `BASS` · `MUSIC` · `VOCALS`)**: Instant performance mute/solo banks powered by Wavey's real 4-stem **HTDemucs v4** (`stemsplits`), not EQ approximations.
- **Live Tap-to-Chop + 16-Level Pitch**: Spin the record strip and tap pads in time (snapping to onset attacks + P-centers), then play any chop melodically in key.
- **Always-On 40 s Skip Back & Resample**: Continuous stereo AudioWorklet ring buffer (~15 MB) on the pad bus so any live jam immediately becomes a new pad or shelf groove.

---

## 4. Roadmap execution order (aligned with `beatmaker/TODO.md`)

1. **Psychoacoustic Core in Rust (`beatmaker::psychoacoustics`)** *(in progress)* — Deterministic harmony/key/scale-locked 16-level pitch, two-record harmonic fit, P-center perceptual attack alignment, K-weighted loudness + critical-band spectral unmasking, and groove pocket measurement. Shared identically by iPhone (C ABI) and browser (WASM).
2. **Sample Edit & 16-Level Pitch (`TODO.md` Phase 4 + Phase 1 polish)** — Scale-locked & chromatic 16-Level Pitch, Live Tap-to-Chop with P-center snap, per-pad Trim / Loop / Reverse / Pitch / Envelope, and Vinyl Rack scenes (`THREE NEEDLES`, `SPLIT WALLS`, `WORN HALO`).
3. **Sample-Accurate Pad AudioWorklet, Punch-In FX & Skip Back (`TODO.md` Phase 3 & 5)** — Dedicated AudioWorklet pad/FX bus replacing JS timers, 1 assignable Performance Fader with motion recording, 6 slip-synced Punch-In Vinyl FX, 40 s Skip-Back ring buffer, Resample, and Second Record intake with harmonic fit readout.
4. **Mix, Stem Groups & Export (`TODO.md` Phase 5)** — Per-pad filter/pan/level guided by `kit_balance` unmasking, master sidechain compressor / delay / reverb / crush / limiter, 4 Stem Group live mutes, MIDI Learn, and stems / WAV / MIDI / beat-link sharing.
