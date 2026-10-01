use beatmaker::{
    beat_pattern,
    beatmaker::{programme, source, stems},
};
use serde_json::json;

const RATE: u32 = 12000;
const SECONDS: f64 = 40.0;
const BPM: f64 = 120.0;

/// A 40-second record at 120 BPM as four stems: kicks and snares, a low
/// bass note, a chord, and a voice that sings through a chorus heard twice.
fn stems_of_record() -> [Vec<f64>; 4] {
    let frames = (f64::from(RATE) * SECONDS) as usize;
    let beat = 60.0 / BPM;
    let chorus = |t: f64| (8.0..16.0).contains(&t) || (26.0..34.0).contains(&t);
    let tau = std::f64::consts::TAU;
    let mut drums = vec![0.0; frames];
    let mut index = 0;
    while 0.25 + index as f64 * beat < SECONDS - 0.5 {
        let from = ((0.25 + index as f64 * beat) * f64::from(RATE)) as usize;
        for frame in 0..(RATE as usize / 4) {
            let t = frame as f64 / f64::from(RATE);
            let noise = ((frame * 7919 + index * 104729) % 1000) as f64 / 500.0 - 1.0;
            let value = match index % 4 {
                0 => (t * 55.0 * tau * (1.0 + (-t * 30.0).exp())).sin() * (-t * 18.0).exp() * 0.8,
                2 => ((t * 190.0 * tau).sin() * 0.4 + noise * 0.6) * (-t * 30.0).exp() * 0.5,
                _ => 0.0,
            };
            if let Some(slot) = drums.get_mut(from + frame) {
                *slot += value;
            }
        }
        index += 1;
    }
    let bass: Vec<f64> = (0..frames)
        .map(|f| (f as f64 / f64::from(RATE) * 55.0 * tau).sin() * 0.1)
        .collect();
    let other: Vec<f64> = (0..frames)
        .map(|f| {
            let t = f as f64 / f64::from(RATE);
            ((t * 440.0 * tau).sin() + (t * 660.0 * tau).sin())
                * if chorus(t) { 0.08 } else { 0.03 }
        })
        .collect();
    // The voice sings a word on each beat of the chorus.
    let vocals: Vec<f64> = (0..frames)
        .map(|f| {
            let t = f as f64 / f64::from(RATE);
            let word = ((t - 0.25).rem_euclid(beat) / beat) < 0.6;
            if chorus(t) && word {
                (t * 330.0 * tau + (t * 5.0 * tau).sin() * 2.0).sin() * 0.2
            } else {
                0.0
            }
        })
        .collect();
    [drums, bass, other, vocals]
}

fn pcm(signal: &[f64]) -> Vec<i16> {
    signal
        .iter()
        .flat_map(|v| [(v.clamp(-1.0, 1.0) * 30000.0) as i16; 2])
        .collect()
}

struct Record {
    mix: Vec<i16>,
    packed: Vec<i16>,
}

fn record() -> Record {
    let parts = stems_of_record();
    let mix: Vec<f64> = (0..parts[0].len())
        .map(|f| parts.iter().map(|p| p[f]).sum())
        .collect();
    let stereo: Vec<Vec<i16>> = parts.iter().map(|p| pcm(p)).collect();
    Record {
        mix: pcm(&mix),
        packed: stems::pack([&stereo[0], &stereo[1], &stereo[2], &stereo[3]]).unwrap(),
    }
}

fn hook(audio: &stems::Audio) -> source::SourceHook {
    source::hooks_audio(audio, RATE, BPM, 0.25)
        .unwrap()
        .remove(0)
}

#[test]
fn stems_find_the_sung_hook_and_cut_the_drums_from_the_drums() {
    let record = record();
    let audio = stems::Audio::new(&record.mix, 2, Some(&record.packed)).unwrap();
    let hook = hook(&audio);
    let at = hook.beats[0] as f64 / hook.rate;
    assert!(
        (8.0..16.0).contains(&at) || (26.0..34.0).contains(&at),
        "the hook at {at} s is in a chorus"
    );
    assert_eq!(hook.vocals.len(), 8);
    assert!(
        hook.vocals.iter().all(|share| *share > 0.2),
        "every slice of the hook is sung: {:?}",
        hook.vocals
    );
    assert_eq!(hook.voice_onsets.len(), 8);
    let pads = source::pads_audio(
        &audio,
        RATE,
        serde_json::from_value(json!({ "instrument": true, "cutRpm": 100.0 / 3.0, "hook": hook }))
            .unwrap(),
    )
    .unwrap();
    let drums: Vec<_> = pads.iter().filter(|pad| pad.slice.is_none()).collect();
    assert!(!drums.is_empty());
    assert!(
        drums.iter().all(|pad| pad.source == stems::Source::Drums),
        "drum pads come from the drums stem"
    );
}

fn arranged(
    audio: &stems::Audio,
    style: &str,
    seconds: f64,
) -> (programme::Programme, Vec<f32>, source::SourceHook) {
    let reading = source::analyse_audio(audio, RATE, "lp").unwrap();
    let hook = hook(audio);
    let pads = source::pads_audio(
        audio,
        RATE,
        serde_json::from_value(json!({ "instrument": true, "cutRpm": 100.0 / 3.0, "hook": hook }))
            .unwrap(),
    )
    .unwrap();
    let pads_json = serde_json::to_value(&pads).unwrap();
    let profiles: Vec<_> = pads_json
        .as_array()
        .unwrap()
        .iter()
        .map(|p| json!({ "index": p["index"], "role": p["role"], "profile": p["profile"], "signature": p["signature"], "rate": p["rate"], "slice": p.get("slice") }))
        .collect();
    let pattern = beat_pattern::generate(
        serde_json::from_value(
            json!({ "genre": "house", "bpm": BPM, "pads": profiles, "bars": 4 }),
        )
        .unwrap(),
    );
    let programme = programme::arrange(
        serde_json::from_value(json!({
            "analysis": serde_json::to_value(&reading.analysis).unwrap(), "pattern": pattern,
            "seconds": seconds, "style": style, "hook": hook,
        }))
        .unwrap(),
    );
    let input: programme::RenderInput =
        serde_json::from_value(json!({ "pads": pads_json, "programme": programme })).unwrap();
    let out = programme::render_audio(audio, RATE, &input).unwrap();
    (programme, out, hook)
}

fn level(out: &[f32], from: f64, to: f64) -> f64 {
    let (a, b) = (
        (from * f64::from(RATE)) as usize * 2,
        ((to * f64::from(RATE)) as usize * 2).min(out.len()),
    );
    (out[a..b].iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / (b - a).max(1) as f64).sqrt()
}

#[test]
fn every_style_renders_its_sections_with_and_without_stems() {
    let record = record();
    for with_stems in [true, false] {
        let audio = stems::Audio::new(
            &record.mix,
            2,
            with_stems.then_some(record.packed.as_slice()),
        )
        .unwrap();
        for style in ["chop", "mashup", "scratch", "cinematic"] {
            let (programme, out, _) = arranged(&audio, style, 15.0);
            assert_eq!(out.len(), (15.0 * f64::from(RATE)).ceil() as usize * 2);
            assert!(
                out.iter().all(|v| v.is_finite() && v.abs() <= 1.0),
                "{style}: finite and under full scale"
            );
            let names: Vec<_> = programme.sections.iter().map(|s| s.name.as_str()).collect();
            assert!(
                names.contains(&"DROP") && names.contains(&"RELEASE"),
                "{style}: {names:?}"
            );
            let drop = programme
                .sections
                .iter()
                .find(|s| s.name == "DROP")
                .unwrap();
            assert!(
                level(&out, drop.at, drop.end) > 0.02,
                "{style}: the drop is heard"
            );
        }
    }
}

#[test]
fn record_styles_land_the_hook_on_the_drop() {
    let record = record();
    let audio = stems::Audio::new(&record.mix, 2, Some(&record.packed)).unwrap();
    for style in ["mashup", "cinematic"] {
        let (programme, _, hook) = arranged(&audio, style, 15.0);
        let hook_at = hook.beats[0] as f64 / hook.rate;
        let drop = programme
            .sections
            .iter()
            .find(|s| s.name == "DROP")
            .unwrap();
        let window = programme
            .source_windows
            .iter()
            .find(|w| (w.at - drop.at).abs() < 1e-6 && w.source != Some(stems::Source::Vocals))
            .unwrap_or_else(|| panic!("{style}: a window starts on the drop"));
        assert!(
            (window.source_start - hook_at).abs() < 1e-3,
            "{style}: the drop plays the hook's downbeat"
        );
        assert!(
            (programme.bpm - hook.bpm).abs() < 0.01,
            "{style}: the beat takes the record's tempo"
        );
        assert!(
            programme
                .source_windows
                .iter()
                .any(|w| w.source == Some(stems::Source::Vocals)),
            "{style}: the voice has its own bus"
        );
    }
}

#[test]
fn chop_drops_the_slices_drums_and_scratch_cuts_the_voice() {
    let record = record();
    let audio = stems::Audio::new(&record.mix, 2, Some(&record.packed)).unwrap();
    let (chop, _, _) = arranged(&audio, "chop", 15.0);
    let drop = chop.sections.iter().find(|s| s.name == "DROP").unwrap();
    let slices: Vec<_> = chop
        .hits
        .iter()
        .filter(|hit| {
            (drop.at..drop.end).contains(&hit.note.at)
                && chop.pattern.layers[hit.note.layer].hook.is_some()
        })
        .collect();
    assert!(!slices.is_empty());
    assert!(
        slices
            .iter()
            .all(|hit| hit.note.source == Some(stems::Source::Backing)),
        "the kit's drums replace the record's"
    );
    let (scratch, out, _) = arranged(&audio, "scratch", 15.0);
    assert!(scratch.fx.scratches.len() >= 3);
    assert!(scratch
        .fx
        .scratches
        .iter()
        .any(|s| s.source == Some(stems::Source::Vocals)));
    let first = &scratch.fx.scratches[0];
    assert!(
        level(&out, first.at, first.at + first.duration) > 0.02,
        "the scratch is heard"
    );
}

#[test]
fn cinematic_holds_the_voice_back_until_the_build() {
    let record = record();
    let audio = stems::Audio::new(&record.mix, 2, Some(&record.packed)).unwrap();
    let (programme, _, _) = arranged(&audio, "cinematic", 30.0);
    let build = programme
        .sections
        .iter()
        .find(|s| s.name == "BUILD")
        .unwrap();
    let voice = programme
        .source_windows
        .iter()
        .find(|w| w.source == Some(stems::Source::Vocals))
        .unwrap();
    assert!((voice.at - build.at).abs() < 1e-6);
    assert!(programme.fx.reverb.is_some());
    assert!(
        programme.hits.iter().any(|hit| hit.note.send > 0.5),
        "impacts ring into the reverb"
    );
}
