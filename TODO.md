# TODO

## Pads-first console

The owner set this direction on 2026-10-24. The Beatmaker takes its sound from
records. It has no microphone or line capture. The pads are the first screen,
the playhead stays, and the other console parts fold away. The engine already
has the parts: see "THREE NEEDLES in the Beatmaker" in `README.md`.

### Console screen

- Keep: Play, Rec, the record strip with its playhead and pad flags, the
  tempo, the 16 pads, the lanes with their playhead.
- Pads become the body of the screen.
- Genre tabs become a chip on the tempo.
- The rail (Kit status, New samples, Keep kit, Tempo, Tap, Swing, Bars, the
  mini record) folds into one Deal action and the tempo chip.
- Chop, MIDI, Full and 16 levels move into the long-press pad sheet.
- Pattern slots, the song chain, Arrange and Play song become one Song button.

### Pad sheet

- Reuse the PADS room sheet from `player/pads.mjs`.
- Add SPREAD (the six rungs), needles on or off, and Chop.
- Show the pad re-pressing while the take worker re-cuts it.

### Phases

1. Pads-first console.
2. Vinyl rack on the pad sheet: SPREAD first, then the other scenes.
3. Records in: a second record, Skip Back (a 40 s ring buffer on the pad
   bus, about 15 MB in a worklet), resample.
4. Sample edit: trim, chop, loop, reverse, pitch, envelope.
5. Mix and share: per-pad filter, pan and level; master compressor with
   sidechain, delay, reverb, crush, limiter; stems, MIDI and the beat share.

Each phase ends with a test on the iPhone 13 mini.

### Open decisions

1. Genre picker, or SPREAD only.
2. SPREAD per pad, per pattern, or both. Decide this first.
3. Which scenes come after THREE NEEDLES: SPLIT WALLS, WORN HALO.
4. Keep baking the deck mechanics into each pad, or start each pad flat.
5. Resample as a shelf record, or as a pad.
6. Grid visible at all times, or on Rec.
