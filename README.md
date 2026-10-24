# beatmaker

`beatmaker` is the shared Rust engine behind BITNEEDLE's Beatmaker and
SHORTS audio. It reads decoded record PCM, finds viable rings and head
spacings, builds and edits bounded beat patterns, and renders a finite stereo
programme.

The host owns file decoding, storage, playback, model calls, and UI. This
crate owns every musical decision and returns serializable documents and
bounded media results.

## Entry points

- `beatmaker` — the document reducer, source analysis, pad dealing,
  arrangements, and finite renderer.
- `beat_pattern` — deterministic pattern generation, editing, and timeline.
- `beat_composer` — sample signatures and the bounded composition exchange.
- `needle_fit` — record-ring scoring, head spacing, reach, and performance
  compilation.
- `tempo_detect` — onset-based tempo detection shared by the record source
  and deck host.
- `scratch_performance_schema` — the portable performance log Beatmaker
  compiles for the record-player host.

## How BITNEEDLE consumes it

BITNEEDLE's native core depends on this repository and re-exports the module
paths its C adapter already uses. The browser's WASM adapter links this crate
directly. BITNEEDLE keeps both public ABIs in the application repository.
This is the same boundary used for `record-player`: reusable engine decisions
live here; platform and product integration stay with the host.

## Test

```sh
cargo test
```

## Composition instruments and locked grooves

`source::pads` accepts `instrument: true` and a deterministic `variation` to
build a varied kit from attacks across the source. It selects short LOW/SNAP/TOP
voices plus separate CHOP fragments. Source crops and playback rates are
independent of record RPM; geometry only locates them in the source display.
The returned role, waveform and signature describe the actual playable crop.
Pass those roles into `beat_pattern::generate` for an instrument with separate
sample layers. Four-bar patterns distribute transient parts across the pad bank.
Chop motifs use adjacent strikes, stutters, and longer answering samples.
The engine and model protocol support sixteen layers. `togglePadStep` edits
one pad across its layers and can add an unused pad. Mixing headroom follows
simultaneous authored hits. Solo and mute preserve those gain values.
Instrument patterns omit `record` and therefore have no turn
cycle shaping. Keep the original `steps` path for explicit locked grooves and
historical programmes. The host must retain the matching kit variation when
switching between compositions.

## Hooks and the deck's deal

`source::hooks` and `source::hooks_pcm` find up to three hooks in a record.
A hook is a two-bar passage that is loud, busy and repeated elsewhere in
the record. Each hook has nine grid points in source frames: the eight
beats of its two bars, then the end. The function fits the tempo (within
2 %) and the beat phase again around each hook, so a late chorus stays on
its own grid. The downbeat is the beat phase with the most low-band attack.
Each grid point moves to an attack within 25 ms.

`source::deal` accepts `lead`, a list of ring starts. The deal lays these
rings first, in order, and then proposes the other rings. The deck gives
the two bar downbeats of a hook as `lead`, so its first two pads hold the
hook. `ProposalContext::beat_phase_frames` gives the source frame of one
beat. With it, a ring that starts on a beat ranks above a ring of equal fit
that starts between beats.

`source::pads` with `instrument: true` accepts `hook` and `regions`. With a
hook, the kit has eight `SLICE` pads (one beat of the hook each, with
`slice` 0 to 7) and eight drum pads: three LOW, three SNAP and two TOP.
With `regions` (the dealt rings, as `[start, frameCount]`), the drum pads
come from inside those rings. The drum ranking prefers hits that are quiet
before their attack and that decay after it.

## Hook patterns and the promo arc

`beat_pattern::generate` with `SLICE` pads plays the hook straight for two
bars and a flip of it for two bars. Each slice layer has the role `CHOP` and
a `hook` field with its beat. The model exchange omits `hook`. One main
voice of each drum role carries the groove, and a second voice plays ghost
notes, pickups and open hats.

`programme::arrange` gives an autopilot hook pattern the promo arc:

| Section | Content |
| --- | --- |
| HOOK | The hook under a low-pass filter; hats join halfway |
| BUILD | A kick on each beat, a snare roll that doubles each half bar, a stuttered first slice and an opening filter |
| DROP | The full loop from its first bar, with a kick and snare impact and the music bus ducked by each kick |
| BREAK, BUILD, DROP | A second peak when the drop is twelve bars or longer |
| RELEASE | Kick, snare and hook, a stutter tag, a final hit, then the hook fading under a closing filter |

The build ends with a reverse riser, a half-beat gap or a tape stop. The
pattern's `variation` selects the ending. `programme::promo_feels` ranks the
feels that suit a record, and `SourceAnalysis::feels` carries that list.

`Programme::fx` holds the mix automation that `programme::render` applies:
the music-bus filter and duck, reverse hits, gaps, the tape stop, and
`master`. With `master`, the renderer sets the level from the loud passages,
applies bus compression and a soft knee, and limits every sample to
-1 dBFS with a lookahead limiter. A 10 Hz high-pass removes DC. Every
arranged programme has `master`; auditions and composer reels do not.

## THREE NEEDLES in the Beatmaker

The Beatmaker is a record composer. Its source is a record, and its effects
come from the vinyl rack. THREE NEEDLES (vinyl scene 2) is the syncopation
engine: two extra heads read the groove behind the needle at a fraction of a
turn (`RUNGS`) and at twice it. `rung_amount` maps a rung to the engine's
SPREAD amount.

| SPREAD | Near head | Far head | On a loop of one turn per bar | Feel |
| --- | --- | --- | --- | --- |
| 1 | 1/16 turn | 1/8 turn | 16th and 8th | Tight roll |
| 2 | 1/8 turn | 1/4 turn | 8th and quarter | Straight eighths, house |
| 3 | 3/16 turn | 3/8 turn | Dotted 8th and dotted quarter | Dub delay |
| 4 | 1/4 turn | 1/2 turn | Beat 1 and beat 2 | On the grid |
| 5 | 1/3 turn | 2/3 turn | Quarter triplet, 3 against 4 | Jungle, footwork |
| 6 | 3/8 turn | 3/4 turn | Dotted quarter and dotted half | Wide |

Every pad plays with the heads out. A `Step` carries `needles` and `rung`.
`steps_to_performance` emits a `VinylVfx` event with scene 2 and
`rung_amount(step.rung)` when `needles` is true, and scene 0 when it is
false. `BeatmakerAction::SetStepNeedles` sets `needles` on one step. The
BITNEEDLE session turns needles on when the user picks a genre, and the deal
writes `needles` and the genre's rung into each step. The pad engine bakes the
scene, the amount, the preset and the deck mechanics into each pad at cut
time. A rack change is a re-cut of the pad in the take worker.

The console at `/beatmaker` shows none of these controls. The PADS room sheet
in `player/pads.mjs` has pressure, the RPM ladder, the needle position, the
needle group and the rack workbench. The pads-first console reuses that sheet
with SPREAD, needles on or off, and Chop added. `TODO.md` holds the plan.
