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

BITNEEDLE depends on this repository from `bitneedle-native-core`, re-exports
the module paths its native and WASM adapters already use, and keeps the
public C/JavaScript ABI in the application repository. This is the same
boundary used for `record-player`: reusable engine decisions live here;
platform and product integration stay with the host.

## Test

```sh
cargo test
```
