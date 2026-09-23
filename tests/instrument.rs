use beatmaker::{beat_pattern, beatmaker::programme, beatmaker::source};
use serde_json::json;

fn pcm() -> Vec<i16> {
    let rate = 12000.0;
    (0..(rate * 18.0) as usize)
        .map(|frame| {
            let t = frame as f64 / rate;
            let index = (t / 0.29) as usize;
            let phase = t % 0.29;
            let hz = [67.0, 530.0, 3400.0, 183.0, 790.0, 2600.0][index % 6];
            let body = (t * std::f64::consts::TAU * hz).sin()
                * (-phase * [35.0, 55.0, 80.0, 12.0][index % 4]).exp();
            (body * (11000 + index * 37) as f64) as i16
        })
        .collect()
}
fn pads(pcm: &[i16], rpm: f64, variation: u32) -> Vec<source::SamplePad> {
    source::pads(
        pcm,
        12000,
        1,
        serde_json::from_value(json!({"instrument":true,"cutRpm":rpm,"variation":variation}))
            .unwrap(),
    )
    .unwrap()
}

#[test]
fn independent_crops_are_varied_unique_and_not_limited_by_revolutions() {
    let pcm = pcm();
    let kit = pads(&pcm, 45.0, 0);
    let lp = pads(&pcm, 100.0 / 3.0, 0);
    assert_eq!(kit.len(), 16);
    assert_eq!(
        kit.iter()
            .map(|p| (p.start_frame, p.frame_count))
            .collect::<Vec<_>>(),
        lp.iter()
            .map(|p| (p.start_frame, p.frame_count))
            .collect::<Vec<_>>()
    );
    assert!(kit
        .iter()
        .filter(|p| p.role != "CHOP")
        .all(|p| p.frame_count <= 1320));
    assert!(
        kit.iter().any(|p| p.frame_count > 16000),
        "sample fragments can exceed a 45 RPM revolution"
    );
    assert!(
        kit.iter().any(|p| p.frame_count > 21600),
        "sample fragments can exceed an LP revolution"
    );
    for (i, p) in kit.iter().enumerate() {
        assert!(p.start_frame + p.frame_count <= pcm.len());
        assert_eq!(p.rate, 1.0);
        assert!(kit[..i]
            .iter()
            .all(|old| old.start_frame.abs_diff(p.start_frame) > 420
                && old.signature.fingerprint != p.signature.fingerprint));
        assert!(p
            .signature
            .voices
            .iter()
            .all(|v| v.offset == 0.0 && v.body_seconds == p.signature.seconds));
    }
    let next = pads(&pcm, 45.0, 1);
    assert_ne!(
        kit.iter().map(|p| p.start_frame).collect::<Vec<_>>(),
        next.iter().map(|p| p.start_frame).collect::<Vec<_>>()
    );
    assert_eq!(
        serde_json::to_value(&kit).unwrap(),
        serde_json::to_value(pads(&pcm, 45.0, 0)).unwrap()
    );
}

#[test]
fn prepared_instrument_has_drums_plus_samples_and_consistent_auditions() {
    let pcm = pcm();
    let kit = pads(&pcm, 45.0, 0);
    let profiles: Vec<beat_pattern::PadProfile> = kit
        .iter()
        .map(|p| serde_json::from_value(serde_json::to_value(p).unwrap()).unwrap())
        .collect();
    let pattern = beat_pattern::generate(
        serde_json::from_value(json!({"genre":"hiphop","bpm":120,"bars":4,"pads":profiles}))
            .unwrap(),
    );
    assert!(pattern.record.is_none());
    assert_eq!(pattern.layers.len(), 16);
    assert_eq!(
        pattern.layers.iter().map(|l| l.pad).collect::<Vec<_>>(),
        (0..16).collect::<Vec<_>>()
    );
    assert!(pattern.layers.iter().all(|layer| !layer.notes.is_empty()));
    assert!(pattern
        .layers
        .iter()
        .filter(|l| l.name == "CHOP")
        .any(|layer| layer
            .notes
            .windows(2)
            .any(|pair| pair[1].step == pair[0].step + 1)));
    assert!(pattern
        .layers
        .iter()
        .filter(|l| l.name == "CHOP")
        .any(|layer| layer.notes.iter().any(|note| note.repeats > 1)));
    let clock = beat_pattern::timeline(pattern.clone());
    assert!(clock.hits.iter().any(|hit| hit.duration > 1.334));
    for hit in &clock.hits {
        let sum: f64 = clock
            .hits
            .iter()
            .filter(|other| other.at <= hit.at && other.at + other.duration > hit.at + 1e-9)
            .map(|h| h.gain)
            .sum();
        assert!(
            sum <= 0.850001,
            "concurrent pads retain summing headroom: {sum}"
        );
    }
    assert!(beat_pattern::timeline(pattern.clone())
        .turn_cycles
        .is_empty());
    for p in kit {
        let audition = programme::audition(
            serde_json::from_value(json!({"pad":p,"pattern":pattern})).unwrap(),
        );
        assert_eq!(audition.hits[0].offset, 0.0);
        assert!((audition.duration - p.frame_count as f64 / 12000.0).abs() < 0.001);
    }
}

#[test]
fn pad_edit_reaches_all_sixteen_pads_and_adjacent_steps() {
    let mut pattern = beat_pattern::generate(
        serde_json::from_value(json!({
            "genre":"hiphop", "bpm":120, "bars":4, "pads":[]
        }))
        .unwrap(),
    );
    for pad in 0..16 {
        for step in [0, 1] {
            pattern = beat_pattern::edit(
                serde_json::from_value(json!({
                    "pattern":pattern, "action":{"kind":"togglePadStep", "pad":pad, "step":step}
                }))
                .unwrap(),
            );
        }
    }
    assert_eq!(pattern.layers.len(), 16);
    assert_eq!(beat_pattern::timeline(pattern.clone()).hits.len(), 32);
    let original = pattern.clone();
    pattern = beat_pattern::edit(
        serde_json::from_value(json!({
            "pattern":pattern, "action":{"kind":"togglePadStep", "pad":15, "step":0}
        }))
        .unwrap(),
    );
    assert_eq!(pattern.layers[15].notes.len(), 1);
    assert_eq!(pattern.layers[15].notes[0].step, 1);
    assert_eq!(
        serde_json::to_value(&pattern.layers[..15]).unwrap(),
        serde_json::to_value(&original.layers[..15]).unwrap()
    );
}

#[test]
fn alternating_pads_share_headroom_and_solo_preserves_levels() {
    let mut pattern = beat_pattern::generate(
        serde_json::from_value(json!({
            "genre":"hiphop", "bpm":120, "bars":4, "pads":[]
        }))
        .unwrap(),
    );
    for pad in 0..16 {
        pattern = beat_pattern::edit(
            serde_json::from_value(json!({
                "pattern":pattern, "action":{"kind":"togglePadStep", "pad":pad, "step":pad*4}
            }))
            .unwrap(),
        );
    }
    let original = beat_pattern::timeline(pattern.clone());
    assert!(original.hits.iter().all(|hit| hit.gain > 0.6));
    pattern.layers[0].solo = true;
    let solo = beat_pattern::timeline(pattern);
    assert_eq!(solo.hits.len(), 1);
    assert_eq!(solo.hits[0].gain, original.hits[0].gain);
}
