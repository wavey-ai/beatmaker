use beatmaker::{beat_pattern, beatmaker::programme, beatmaker::source};
use serde_json::json;

const RATE: u32 = 12000;

/// A 40-second record at 121.8 BPM, a little off the 122 it is told, so a
/// late passage drifts from the global grid. Kicks mark each downbeat, a
/// snare every second and fourth beat, and a bright chord runs through a
/// chorus that comes back twice. Everything else is quiet.
fn record() -> (Vec<i16>, f64) {
    let bpm = 121.8;
    let beat = 60.0 / bpm;
    let seconds = 40.0;
    let mut out = vec![0.0_f64; (RATE as f64 * seconds) as usize];
    let chorus = |t: f64| (8.0..16.0).contains(&t) || (26.0..34.0).contains(&t);
    let mut index = 0;
    loop {
        let at = 0.25 + index as f64 * beat;
        if at >= seconds - 0.5 {
            break;
        }
        let from = (at * RATE as f64) as usize;
        let (hz, decay, level) = match index % 4 {
            0 => (55.0, 18.0, 0.9),
            2 => (190.0, 30.0, 0.55),
            _ => (0.0, 0.0, 0.0),
        };
        for frame in 0..(RATE as usize / 4) {
            let t = frame as f64 / RATE as f64;
            let noise = ((frame * 7919 + index * 104729) % 1000) as f64 / 500.0 - 1.0;
            let body = if index % 4 == 2 {
                (t * hz * std::f64::consts::TAU).sin() * 0.4 + noise * 0.6
            } else {
                (t * hz * std::f64::consts::TAU * (1.0 + (-t * 30.0).exp())).sin()
            };
            if let Some(slot) = out.get_mut(from + frame) {
                *slot += body * (-t * decay).exp() * level;
            }
        }
        index += 1;
    }
    for (frame, slot) in out.iter_mut().enumerate() {
        let t = frame as f64 / RATE as f64;
        if chorus(t) {
            *slot += ((t * 440.0 * std::f64::consts::TAU).sin()
                + (t * 660.0 * std::f64::consts::TAU).sin())
                * 0.12;
        }
    }
    (
        out.iter()
            .map(|v| (v.clamp(-1.0, 1.0) * 30000.0) as i16)
            .collect(),
        bpm,
    )
}

#[test]
fn the_hook_is_the_chorus_on_its_downbeat_despite_a_drifting_clock() {
    let (pcm, bpm) = record();
    let hooks = source::hooks_pcm(&pcm, RATE, 1, 122.0, 0.25).unwrap();
    assert!(!hooks.is_empty(), "a record with a chorus has a hook");
    let beat = 60.0 / bpm;
    for hook in &hooks {
        assert_eq!(hook.beats.len(), 9);
        let start = hook.beats[0] as f64 / RATE as f64;
        // On a downbeat: a whole number of bars after the first kick.
        let bars = (start - 0.25) / (beat * 4.0);
        assert!(
            (bars - bars.round()).abs() * beat * 4.0 < 0.03,
            "hook at {start} is off the downbeat"
        );
        // Every slice starts on the record's own grid.
        for &at in &hook.beats[..8] {
            let beats = (at as f64 / RATE as f64 - 0.25) / beat;
            assert!(
                (beats - beats.round()).abs() * beat < 0.03,
                "slice at {at} is off the beat"
            );
        }
        assert!(
            (hook.bpm - bpm).abs() < 1.0,
            "the local grid refits the tempo: {}",
            hook.bpm
        );
    }
    let first = hooks[0].beats[0] as f64 / RATE as f64;
    assert!(
        (7.0..16.0).contains(&first) || (25.0..34.0).contains(&first),
        "the strongest hook is the chorus, not {first}"
    );
}

fn deal_with(pcm: &[i16], lead: Vec<u64>) -> source::Deal {
    let reading = source::analyse(pcm, RATE, 1, "lp").unwrap();
    let fpt = RATE as f64 * 60.0 / (100.0 / 3.0);
    let side = beatmaker::needle_fit::phase_scan(
        &reading.envelope,
        reading.fps,
        RATE as f64,
        fpt,
        reading.rung,
        0,
        pcm.len() as u64 - fpt as u64 - 1,
        (fpt / 32.0) as u64,
    );
    let ids: Vec<String> = (0..8).map(|i| format!("s{i}")).collect();
    source::deal(serde_json::from_value(json!({
        "document": serde_json::to_value(&reading.document).unwrap(),
        "side": side, "ids": ids, "lead": lead,
        "context": {"framesPerTurn": fpt, "framesPerBeat": RATE as f64 * 0.5, "beatPhaseFrames": 0.25 * RATE as f64},
    })).unwrap()).unwrap()
}

#[test]
fn the_deal_leads_with_the_hook_bars_and_then_finds_other_turns() {
    let (pcm, _) = record();
    let hook = source::hooks_pcm(&pcm, RATE, 1, 122.0, 0.25)
        .unwrap()
        .remove(0);
    let deal = deal_with(&pcm, vec![hook.beats[0], hook.beats[4]]);
    assert_eq!(deal.dealt[0].ring_start_frame, hook.beats[0]);
    assert_eq!(deal.dealt[1].ring_start_frame, hook.beats[4]);
    let fpt = RATE as f64 * 1.8;
    for (index, step) in deal.dealt.iter().enumerate().skip(2) {
        assert!(deal.dealt[..index]
            .iter()
            .all(
                |other| (other.ring_start_frame as f64 - step.ring_start_frame as f64).abs()
                    >= fpt * 0.2
            ));
    }
    // A deal without a lead is the deal the deck always made.
    assert_ne!(
        deal_with(&pcm, vec![]).dealt[0].ring_start_frame,
        hook.beats[0]
    );
}

fn kit(
    pcm: &[i16],
    variation: u32,
    regions: Vec<[u64; 2]>,
) -> (Vec<source::SamplePad>, beat_pattern::Pattern) {
    let pads = source::pads(pcm, RATE, 1, serde_json::from_value(json!({
        "instrument": true, "variation": variation, "cutRpm": 100.0 / 3.0, "bpm": 122.0, "beatOffset": 0.25, "regions": regions,
    })).unwrap()).unwrap();
    let profiles: Vec<_> = serde_json::to_value(&pads).unwrap().as_array().unwrap().iter().map(|p| json!({
        "index": p["index"], "role": p["role"], "profile": p["profile"], "signature": p["signature"], "rate": p["rate"], "slice": p.get("slice"),
    })).collect();
    let pattern = beat_pattern::generate(
        serde_json::from_value(json!({
            "genre": "house", "bpm": 122.0, "pads": profiles, "variation": variation, "bars": 4,
        }))
        .unwrap(),
    );
    (pads, pattern)
}

#[test]
fn a_hook_kit_has_eight_slices_a_main_kit_and_hits_from_the_dealt_rings() {
    let (pcm, _) = record();
    let regions = vec![
        [RATE as u64 * 2, RATE as u64 * 2],
        [RATE as u64 * 20, RATE as u64 * 2],
    ];
    let (pads, pattern) = kit(&pcm, 0, regions.clone());
    let slices: Vec<_> = pads.iter().filter(|p| p.role == "SLICE").collect();
    assert_eq!(slices.len(), 8);
    assert_eq!(
        slices.iter().map(|p| p.slice.unwrap()).collect::<Vec<_>>(),
        (0..8).collect::<Vec<_>>()
    );
    for pad in pads.iter().filter(|p| p.role != "SLICE") {
        assert!(
            regions
                .iter()
                .any(|[from, count]| (*from as usize..(from + count) as usize)
                    .contains(&pad.start_frame)),
            "drum pad at {} is outside the dealt rings",
            pad.start_frame
        );
    }
    // The model exchange sees CHOP; the hook tag stays on the layer.
    let hooked: Vec<_> = pattern.layers.iter().filter(|l| l.hook.is_some()).collect();
    assert_eq!(hooked.len(), 8);
    assert!(hooked.iter().all(|l| l.name == "CHOP"));
    // The first two bars play the hook straight, one slice per beat.
    for beat in 0..8 {
        let layer = hooked.iter().find(|l| l.hook == Some(beat)).unwrap();
        assert!(layer.notes.iter().any(|n| n.step == beat * 4));
    }
    // One main kick carries the downbeats of every bar.
    let kick = pattern
        .layers
        .iter()
        .filter(|l| l.name == "LOW")
        .max_by_key(|l| l.notes.len())
        .unwrap();
    assert!((0..4).all(|bar| kick.notes.iter().any(|n| n.step == bar * 16)));
}

fn arranged(variation: u32, seconds: f64) -> (programme::Programme, Vec<f32>) {
    let (pcm, _) = record();
    let (pads, pattern) = kit(&pcm, variation, vec![]);
    let reading = source::analyse(&pcm, RATE, 1, "lp").unwrap();
    let analysis = serde_json::to_value(&reading.analysis).unwrap();
    let programme = programme::arrange(serde_json::from_value(json!({
        "analysis": analysis, "pattern": pattern, "seconds": seconds, "soundtrackPreset": "chops",
    })).unwrap());
    let render: Vec<_> = pads.iter().map(|p| json!({"index": p.index, "startFrame": p.start_frame, "frameCount": p.frame_count, "rate": p.rate})).collect();
    let input: programme::RenderInput = serde_json::from_value(
        json!({"pads": render, "programme": serde_json::to_value(&programme).unwrap()}),
    )
    .unwrap();
    let audio = programme::render(&pcm, RATE, 1, &input).unwrap();
    (programme, audio)
}

#[test]
fn the_promo_arc_teases_builds_drops_and_ends_on_a_button() {
    let mut endings = std::collections::HashSet::new();
    for variation in 0..3 {
        let (programme, audio) = arranged(variation, 15.0);
        let names: Vec<_> = programme.sections.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["HOOK", "BUILD", "DROP", "RELEASE"]);
        let bar = programme.beat * 4.0;
        for section in &programme.sections[1..] {
            assert!(
                ((section.at / bar) - (section.at / bar).round()).abs() < 1e-6,
                "{} is on a bar line",
                section.name
            );
        }
        let drop = programme.sections[2].at;
        let fx = &programme.fx;
        assert!(fx.master);
        endings.insert((fx.reverse.len(), fx.gaps.len(), fx.stop.is_some()));
        assert!(programme.hits.iter().all(|hit| fx
            .gaps
            .iter()
            .all(|gap| hit.note.at < gap[0] || hit.note.at >= gap[1])));
        // The filter is closed in the teaser and open at the drop.
        let cutoff = |at: f64| fx.filter.iter().rev().find(|p| p[0] <= at).unwrap()[1];
        assert!(cutoff(0.1) < 1000.0 && cutoff(drop) >= 19_999.0);
        // No drums in the teaser but hats; the drop opens with the kick.
        let role = |layer: usize| beat_pattern::role_index(&programme.pattern.layers[layer].name);
        let hooked = |layer: usize| programme.pattern.layers[layer].hook.is_some();
        assert!(programme
            .hits
            .iter()
            .filter(|h| h.note.at < programme.sections[1].at)
            .all(|h| hooked(h.note.layer) || role(h.note.layer) == 2));
        assert!(programme
            .hits
            .iter()
            .any(|h| (h.note.at - drop).abs() < 1e-6 && role(h.note.layer) == 0));
        // The build's kick keeps to the beat while the snare rolls faster.
        let build = &programme.sections[1];
        let kicks: Vec<_> = programme
            .fx
            .kicks
            .iter()
            .filter(|&&at| at >= build.at && at < build.end)
            .collect();
        assert!(kicks
            .iter()
            .all(
                |&&at| (((at - build.at) / programme.beat).round() * programme.beat
                    - (at - build.at))
                    .abs()
                    < 1e-6
            ));
        // The mix is loud and never passes -1 dBFS.
        let peak = audio.iter().fold(0.0_f32, |p, v| p.max(v.abs()));
        let rms =
            (audio.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / audio.len() as f64).sqrt();
        assert!(peak <= 0.8913 + 1e-4, "peak {peak}");
        assert!(
            20.0 * rms.log10() > -20.0,
            "rms {:.1} dBFS",
            20.0 * rms.log10()
        );
        // The last second is the hook fading out, not silence.
        let tail = &audio[audio.len() - RATE as usize..audio.len() - RATE as usize / 4];
        assert!(tail.iter().any(|v| v.abs() > 0.01));
    }
    assert_eq!(
        endings.len(),
        3,
        "a riser, a gap and a tape stop across takes"
    );
}

#[test]
fn a_long_promo_breaks_and_builds_again() {
    let (programme, _) = arranged(0, 60.0);
    let names: Vec<_> = programme.sections.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(
        names,
        ["HOOK", "BUILD", "DROP", "BREAK", "BUILD", "DROP", "RELEASE"]
    );
    assert!(programme
        .sections
        .windows(2)
        .all(|pair| pair[0].end == pair[1].at && pair[0].at < pair[1].at));
}

#[test]
fn feels_follow_the_record() {
    let profile = beat_pattern::SourceProfile::default();
    assert_eq!(programme::promo_feels(150.0, 75.0, &profile)[0], "dubstep");
    assert_eq!(programme::promo_feels(124.0, 124.0, &profile)[0], "house");
    assert_eq!(programme::promo_feels(132.0, 132.0, &profile)[0], "garage");
    assert_eq!(programme::promo_feels(172.0, 172.0, &profile)[0], "jungle");
    assert_eq!(programme::promo_feels(90.0, 90.0, &profile)[0], "hiphop");
}
