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
