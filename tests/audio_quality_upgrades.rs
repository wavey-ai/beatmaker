use beatmaker::{
    beat_pattern,
    beatmaker::{programme, source, stems},
    needle_fit, tempo_detect,
};
use serde_json::json;
use std::time::Instant;

fn hermite4(y0: f32, y1: f32, y2: f32, y3: f32, t: f32) -> f32 {
    let c0 = y1;
    let c1 = 0.5 * (y2 - y0);
    let c2 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
    let c3 = 0.5 * (y3 - y0) + 1.5 * (y1 - y2);
    ((c3 * t + c2) * t + c1) * t + c0
}

fn true_peak_4x(stereo: &[f32]) -> f32 {
    let frames = stereo.len() / 2;
    let mut peak = 0.0_f32;
    for frame in 0..frames {
        peak = peak.max(stereo[frame * 2].abs()).max(stereo[frame * 2 + 1].abs());
        if frame + 1 < frames {
            let i0 = frame.saturating_sub(1) * 2;
            let i1 = frame * 2;
            let i2 = (frame + 1) * 2;
            let i3 = (frame + 2).min(frames - 1) * 2;
            for ch in 0..2 {
                let (y0, y1, y2, y3) = (
                    stereo[i0 + ch],
                    stereo[i1 + ch],
                    stereo[i2 + ch],
                    stereo[i3 + ch],
                );
                peak = peak
                    .max(hermite4(y0, y1, y2, y3, 0.25).abs())
                    .max(hermite4(y0, y1, y2, y3, 0.5).abs())
                    .max(hermite4(y0, y1, y2, y3, 0.75).abs());
            }
        }
    }
    peak
}

#[test]
fn detect_onsets_covers_tracks_longer_than_150_seconds_past_120s() {
    let rate = 12_000.0;
    let duration = 160.0;
    let total = (duration * rate) as usize;
    let mut samples = vec![0.0_f32; total];
    // Place crisp broadband clicks every 2 seconds across the entire 160 s track.
    let click_len = (0.025 * rate) as usize;
    for sec in (2..158).step_by(2) {
        let pos = (sec as f64 * rate) as usize;
        for offset in 0..click_len {
            if pos + offset >= total {
                break;
            }
            let decay = 1.0 - offset as f32 / click_len as f32;
            let sign = if offset % 2 == 0 { 1.0 } else { -1.0 };
            samples[pos + offset] = 0.85 * decay * decay * sign;
        }
    }
    let onsets = tempo_detect::detect_onsets(&samples, rate, 2048);
    let past_120: Vec<f64> = onsets
        .iter()
        .copied()
        .map(|ratio| ratio * duration)
        .filter(|&seconds| seconds > 120.0)
        .collect();
    assert!(
        past_120.len() >= 15,
        "expected >= 15 onsets past 120 s on a 160 s track, got {} (max {:?})",
        past_120.len(),
        onsets.last().map(|r| r * duration)
    );
    assert!(
        past_120.iter().any(|&s| s > 150.0),
        "expected onsets past 150 s, max was {:?}",
        past_120.last()
    );
}

#[test]
fn phase_scan_matches_ring_score_bit_for_bit_and_is_dramatically_faster() {
    let fps = needle_fit::ENVELOPE_FPS;
    let sample_rate: f64 = 48_000.0;
    let frames_per_turn: f64 = sample_rate * 60.0 / (100.0 / 3.0); // 86_400 frames
    let duration_seconds = 240.0;
    let env_len = (duration_seconds * fps).round() as usize;
    // Synthesise a realistic 4-minute onset envelope (~41k frames).
    let envelope: Vec<f32> = (0..env_len)
        .map(|i| {
            let phase = (i as f64 * 120.0 / (60.0 * fps)).fract();
            let hit = if phase < 0.04 { 3.5 } else { 0.0 };
            let ripple = ((i as f64 * 0.13).sin() * 0.25 + 0.3) as f32;
            hit + ripple
        })
        .collect();
    let step = (frames_per_turn / 32.0).round() as u64;
    let span = ((duration_seconds - 3.0) * sample_rate) as u64;
    let rung = 1.0 / 3.0;

    let t0 = Instant::now();
    let scanned = needle_fit::phase_scan(
        &envelope,
        fps,
        sample_rate,
        frames_per_turn,
        rung,
        0,
        span,
        step,
    );
    let scan_elapsed = t0.elapsed();
    assert!(scanned.len() > 2_000, "scanned {} phases", scanned.len());

    // Exact parity against standalone `ring_score` on 32 evenly spaced samples,
    // while timing standalone calls to estimate unhoisted baseline cost.
    let sample_count = 32usize;
    let stride = (scanned.len() / sample_count).max(1);
    let t1 = Instant::now();
    for idx in (0..scanned.len()).step_by(stride).take(sample_count) {
        let expected = needle_fit::ring_score(
            &envelope,
            fps,
            sample_rate,
            frames_per_turn,
            rung,
            scanned[idx].start_frame,
        );
        let got = &scanned[idx];
        assert_eq!(got.start_frame, expected.start_frame);
        assert!((got.three_step - expected.three_step).abs() < 1e-12);
        assert!((got.lock - expected.lock).abs() < 1e-12);
        assert!((got.flip - expected.flip).abs() < 1e-12);
        assert!((got.smear - expected.smear).abs() < 1e-12);
        assert!((got.onset_density - expected.onset_density).abs() < 1e-12);
    }
    let single_32_elapsed = t1.elapsed();
    let projected_naive =
        single_32_elapsed.as_secs_f64() * (scanned.len() as f64 / sample_count as f64);
    let speedup = projected_naive / scan_elapsed.as_secs_f64().max(1e-9);
    eprintln!(
        "phase_scan ({} steps over 4 min env): {:?} vs projected naive {:.3}s => {:.1}x speedup",
        scanned.len(),
        scan_elapsed,
        projected_naive,
        speedup
    );
    assert!(
        speedup > 15.0,
        "expected major phase_scan speedup vs unhoisted ring_score, got {speedup:.1}x (scan={scan_elapsed:?}, projected_naive={projected_naive:.3}s)"
    );
}

#[test]
fn filter_sweep_riser_duck_and_slice_seams_have_no_click_discontinuities() {
    let rate = 48_000u32;
    let rate_f = f64::from(rate);
    let frames = rate as usize * 6;
    // Smooth 220 Hz tone so any filter bypass pop, riser tail cliff, or ducking
    // span step stands out immediately as a large sample-to-sample jump.
    let tone_max_step = (std::f64::consts::TAU * 220.0 / rate_f * 0.6) as f32; // ~0.017
    let mut pcm = vec![0_i16; frames * 2];
    for frame in 0..frames {
        let t = frame as f64 / rate_f;
        let v = ((t * 220.0 * std::f64::consts::TAU).sin() * 0.55 * 32767.0) as i16;
        pcm[frame * 2] = v;
        pcm[frame * 2 + 1] = v;
    }

    // 1. Filter sweep opening past 19_999 Hz to 20_000 Hz and closing back down,
    //    plus duck_bus span start/end transitions with active kicks.
    let filter_and_duck = programme::RenderInput {
        pads: Vec::new(),
        programme: programme::Soundtrack {
            duration: 4.0,
            source_start: 0.0,
            chop_mix: 1.0,
            mix_cues: Vec::new(),
            source_windows: vec![programme::SourceWindow::new(0.0, 0.0, 4.0)],
            hits: Vec::new(),
            fx: programme::Fx {
                filter: vec![
                    [0.0, 400.0],
                    [1.0, 14_000.0],
                    [1.25, 20_000.0],
                    [2.0, 20_000.0],
                    [2.5, 600.0],
                ],
                duck: vec![[1.2, 2.8, 0.5]],
                kicks: vec![1.0, 1.25, 1.75, 2.25, 2.75],
                master: false,
                ..programme::Fx::default()
            },
        },
    };
    let out = programme::render(&pcm, rate, 2, &filter_and_duck).unwrap();
    // Inspect interior [0.2s .. 3.6s] covering filter bypass open/close & duck span edges.
    let a = (0.2 * rate_f) as usize;
    let b = (3.6 * rate_f) as usize;
    let mut max_jump = 0.0_f32;
    for frame in (a + 1)..b {
        for ch in 0..2 {
            let jump = (out[frame * 2 + ch] - out[(frame - 1) * 2 + ch]).abs();
            max_jump = max_jump.max(jump);
        }
    }
    assert!(
        max_jump < tone_max_step * 2.5,
        "filter/duck seam pop detected: max delta {max_jump:.5} (tone natural max step {tone_max_step:.5})"
    );

    // 2. Reverse riser tail must fade smoothly over 2.5 ms instead of snapping
    //    from full amplitude to 0 on the drop boundary.
    let riser_input = programme::RenderInput {
        pads: vec![programme::Pad {
            index: Some(0),
            start_frame: 0,
            frame_count: rate as usize * 2,
            rate: 1.0,
            source: stems::Source::Mix,
            release: 1.0,
        }],
        programme: programme::Soundtrack {
            duration: 2.0,
            source_start: 0.0,
            chop_mix: 1.0,
            mix_cues: Vec::new(),
            source_windows: Vec::new(),
            hits: Vec::new(),
            fx: programme::Fx {
                reverse: vec![programme::ReverseHit {
                    at: 0.25,
                    pad: 0,
                    duration: 0.75,
                    gain: 0.9,
                }],
                master: false,
                ..programme::Fx::default()
            },
        },
    };
    let riser_out = programme::render(&pcm, rate, 2, &riser_input).unwrap();
    // Check right across the riser's end at t = 1.0 s (±5 ms).
    let seam = rate as usize;
    let mut riser_max_jump = 0.0_f32;
    for frame in (seam - 240)..(seam + 240) {
        let jump = (riser_out[frame * 2] - riser_out[(frame - 1) * 2]).abs();
        riser_max_jump = riser_max_jump.max(jump);
    }
    assert!(
        riser_max_jump < 0.04,
        "reverse riser end cliff detected: max delta {riser_max_jump:.5}"
    );

    // 3. Punchy 0.5 ms half-cosine attack preserves initial drum transient snap
    //    while starting cleanly at 0 (no DC step click).
    let mut impulse_pcm = vec![0_i16; rate as usize * 2 * 2];
    for frame in 0..(rate as usize / 2) {
        let t = frame as f64 / rate_f;
        // Fast punchy kick transient peaking immediately in first 2 ms.
        let v = (((t * 110.0 * std::f64::consts::TAU).cos()) * (-t * 40.0).exp() * 28000.0) as i16;
        impulse_pcm[frame * 2] = v;
        impulse_pcm[frame * 2 + 1] = v;
    }
    let hit_input = programme::RenderInput {
        pads: vec![programme::Pad {
            index: Some(0),
            start_frame: 0,
            frame_count: rate as usize / 2,
            rate: 1.0,
            source: stems::Source::Mix,
            release: 1.0,
        }],
        programme: programme::Soundtrack {
            duration: 1.0,
            source_start: 0.0,
            chop_mix: 1.0,
            mix_cues: Vec::new(),
            source_windows: Vec::new(),
            hits: vec![beat_pattern::Hit {
                layer: 0,
                pad: 0,
                step: 0,
                at: 0.1,
                duration: 0.25,
                velocity: 1.0,
                gain: 1.0,
                offset: 0.0,
                rate: 1.0,
                source: None,
                send: 0.0,
            }],
            fx: programme::Fx::default(),
        },
    };
    let hit_out = programme::render(&impulse_pcm, rate, 2, &hit_input).unwrap();
    let hit_start = (0.1 * rate_f) as usize;
    // At frame 0 of the hit, half-cosine starts cleanly with no step click
    // relative to the preceding sample (accounting for non-master DC centering).
    let entry_jump = (hit_out[hit_start * 2] - hit_out[(hit_start - 1) * 2]).abs();
    assert!(
        entry_jump < 1e-3,
        "hit entry had step click: {entry_jump:.5}"
    );
    // By 1 ms in (48 samples), attack has fully opened (not shaved by a 4 ms linear fade).
    let snap_peak = (hit_start..hit_start + 72)
        .map(|f| hit_out[f * 2].abs())
        .fold(0.0_f32, f32::max);
    assert!(
        snap_peak > 0.65,
        "drum transient was shaved too much: 1.5 ms snap peak = {snap_peak:.3}"
    );
}

#[test]
fn master_enforces_true_peak_ceiling_and_club_loudness_on_sub_heavy_inter_sample_peaks() {
    let rate = 48_000u32;
    let rate_f = f64::from(rate);
    let frames = rate as usize * 3;
    // Construct a hot, sub-heavy + Nyquist/4 inter-sample-peak test signal
    // (45 Hz club sub + 12 kHz 45°-phase sine whose inter-sample peaks exceed
    // its sample peaks by +3 dB!).
    let mut pcm = vec![0_i16; frames * 2];
    for frame in 0..frames {
        let t = frame as f64 / rate_f;
        let sub = (t * 45.0 * std::f64::consts::TAU).sin() * 0.55;
        let mid = (t * 330.0 * std::f64::consts::TAU).sin() * 0.25;
        let isp = ((frame as f64 * std::f64::consts::FRAC_PI_2) + std::f64::consts::FRAC_PI_4)
            .sin()
            * 0.35;
        let s = ((sub + mid + isp).clamp(-1.0, 1.0) * 32767.0) as i16;
        pcm[frame * 2] = s;
        pcm[frame * 2 + 1] = s;
    }
    let input = programme::RenderInput {
        pads: Vec::new(),
        programme: programme::Soundtrack {
            duration: 3.0,
            source_start: 0.0,
            chop_mix: 1.0,
            mix_cues: Vec::new(),
            source_windows: vec![programme::SourceWindow::new(0.0, 0.0, 3.0)],
            hits: Vec::new(),
            fx: programme::Fx {
                master: true,
                ..programme::Fx::default()
            },
        },
    };
    let out = programme::render(&pcm, rate, 2, &input).unwrap();
    let sample_peak = out.iter().fold(0.0_f32, |p, v| p.max(v.abs()));
    let tp = true_peak_4x(&out);
    assert!(
        sample_peak <= 0.8915,
        "sample peak exceeded -1 dBFS ceiling: {sample_peak:.5}"
    );
    assert!(
        tp <= 0.896,
        "4x true peak exceeded -1 dBTP ceiling: {tp:.5} (sample peak {sample_peak:.5})"
    );
    let rms = (out.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / out.len() as f64).sqrt();
    let rms_db = 20.0 * rms.log10();
    assert!(
        rms_db > -14.0,
        "sub-heavy mix should hit with solid club weight, got {rms_db:.2} dBFS RMS"
    );
}

#[test]
fn styles_do_not_double_trigger_kick_pad_at_drop_downbeat() {
    let rate = 12_000u32;
    let bpm = 120.0;
    let beat = 60.0 / bpm;
    let seconds = 40.0;
    let frames = (f64::from(rate) * seconds) as usize;
    let mut mix = vec![0.0_f64; frames];
    let mut index = 0;
    while 0.25 + index as f64 * beat < seconds - 0.5 {
        let from = ((0.25 + index as f64 * beat) * f64::from(rate)) as usize;
        for frame in 0..(rate as usize / 4) {
            let t = frame as f64 / f64::from(rate);
            let value = match index % 4 {
                0 => (t * 55.0 * std::f64::consts::TAU).sin() * (-t * 18.0).exp() * 0.85,
                2 => (t * 210.0 * std::f64::consts::TAU).sin() * (-t * 30.0).exp() * 0.55,
                _ => 0.0,
            };
            if let Some(slot) = mix.get_mut(from + frame) {
                *slot += value;
            }
        }
        index += 1;
    }
    let pcm: Vec<i16> = mix
        .iter()
        .map(|v| (v.clamp(-1.0, 1.0) * 30000.0) as i16)
        .collect();
    let reading = source::analyse(&pcm, rate, 1, "lp").unwrap();
    let hook = source::hooks_pcm(&pcm, rate, 1, bpm, 0.25).unwrap().remove(0);
    let pads = source::pads(
        &pcm,
        rate,
        1,
        serde_json::from_value(json!({ "instrument": true, "cutRpm": 100.0 / 3.0, "hook": hook }))
            .unwrap(),
    )
    .unwrap();
    let profiles: Vec<_> = serde_json::to_value(&pads)
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            json!({
                "index": p["index"], "role": p["role"], "profile": p["profile"],
                "signature": p["signature"], "rate": p["rate"], "slice": p.get("slice"),
            })
        })
        .collect();
    let pattern = beat_pattern::generate(
        serde_json::from_value(json!({
            "genre": "house", "bpm": bpm, "pads": profiles, "bars": 4
        }))
        .unwrap(),
    );
    for style in ["chop", "mashup", "scratch"] {
        let programme = programme::arrange(
            serde_json::from_value(json!({
                "analysis": serde_json::to_value(&reading.analysis).unwrap(),
                "pattern": pattern,
                "seconds": 15.0,
                "style": style,
                "hook": hook,
            }))
            .unwrap(),
        );
        let drop = programme
            .sections
            .iter()
            .find(|s| s.name == "DROP")
            .unwrap()
            .at;
        let downbeat_kicks: Vec<_> = programme
            .hits
            .iter()
            .filter(|h| {
                (h.note.at - drop).abs() < 1e-6
                    && beat_pattern::role_index(&programme.pattern.layers[h.note.layer].name) == 0
            })
            .collect();
        // No duplicate hits on the exact same kick pad at the drop downbeat.
        let mut pads_hit: Vec<usize> = downbeat_kicks.iter().map(|h| h.note.pad).collect();
        let total = pads_hit.len();
        pads_hit.sort_unstable();
        pads_hit.dedup();
        assert_eq!(
            total,
            pads_hit.len(),
            "{style}: duplicate kick pad stacked at drop downbeat {drop}: {downbeat_kicks:?}"
        );
        assert!(total >= 1, "{style}: drop downbeat should still have a kick");
    }
}

#[test]
fn anti_aliasing_attenuates_above_nyquist_cymbals_before_decimation() {
    let rate = 48_000u32;
    let frames = rate as usize * 2;
    // Pure 10 kHz tone at 48 kHz: without anti-aliasing, decimation to 12 kHz
    // aliases 10 kHz straight down to 2 kHz!
    let pcm: Vec<i16> = (0..frames)
        .flat_map(|f| {
            let t = f as f64 / f64::from(rate);
            let s = ((t * 10_000.0 * std::f64::consts::TAU).sin() * 28000.0) as i16;
            [s, s]
        })
        .collect();
    let audio = stems::Audio::new(&pcm, 2, None).unwrap();
    let (decimated, decimated_rate) = audio.mono(stems::Source::Mix, rate);
    assert!((decimated_rate - 12_000.0).abs() < 1e-6);
    // Measure steady-state RMS after filter settles.
    let steady = &decimated[200..];
    let rms = (steady.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / steady.len() as f64)
        .sqrt();
    // Original RMS is ~0.604. 2-pole Butterworth + 4-sample average attenuates 10 kHz
    // by > 24 dB (below 0.04 RMS).
    assert!(
        rms < 0.05,
        "10 kHz tone aliased too loudly into 12 kHz mono signal: RMS = {rms:.4}"
    );
}

#[test]
fn beat_offset_does_not_drift_when_chorus_starts_late_and_tempo_is_rounded() {
    // A 160 s track at 93.75 BPM (exact 60-hop period, which `tempo_choice`
    // rounds to 94.0 BPM) whose loud chorus starts at 60 s so `highlight()`
    // selects start ≈ 60 s. True beat phase is 0.25 s.
    // Modding `start ≈ 60 s` by the rounded 94.0 BPM period would drift by ~160 ms!
    let rate = 12_000u32;
    let bpm = 93.75;
    let beat = 60.0 / bpm;
    let seconds = 160.0;
    let frames = (f64::from(rate) * seconds) as usize;
    let mut out = vec![0.0_f64; frames];
    let mut index = 0;
    while 0.25 + index as f64 * beat < seconds - 0.5 {
        let at = 0.25 + index as f64 * beat;
        let from = (at * f64::from(rate)) as usize;
        // Make 0..60 s quiet and 60..150 s loud so highlight() picks ~60 s.
        let gain = if (60.0..150.0).contains(&at) { 0.9 } else { 0.12 };
        let click_len = (0.02 * f64::from(rate)) as usize;
        for offset in 0..click_len {
            if from + offset >= frames {
                break;
            }
            let decay = 1.0 - offset as f64 / click_len as f64;
            let sign = if offset % 2 == 0 { 1.0 } else { -1.0 };
            out[from + offset] += gain * decay * decay * sign;
        }
        index += 1;
    }
    let pcm: Vec<i16> = out
        .iter()
        .map(|v| (v.clamp(-1.0, 1.0) * 30000.0) as i16)
        .collect();
    let read = source::analyse(&pcm, rate, 1, "lp").unwrap();
    assert!((read.analysis.audio.bpm - 94.0).abs() < 1.0);
    // Beat offset should sit near 0.25 s (within 30 ms), NOT drifted by ~160 ms
    // from modding `start ≈ 60 s` by the rounded 94.0 BPM period.
    let play_beat = 60.0 / read.analysis.audio.bpm;
    let expected = 0.25_f64.rem_euclid(play_beat);
    let diff = (read.analysis.audio.beat_offset - expected)
        .abs()
        .min(play_beat - (read.analysis.audio.beat_offset - expected).abs());
    eprintln!(
        "beat_offset check: raw={:.3} BPM, choice={:.1} BPM, beat_offset={:.4}s vs expected {:.4}s (diff={:.4}s)",
        read.analysis.tempo.detected_bpm,
        read.analysis.audio.bpm,
        read.analysis.audio.beat_offset,
        expected,
        diff
    );
    assert!(
        diff < 0.03,
        "beat_offset drifted: raw={:.3} BPM, choice={:.1} BPM, got {:.4}s, expected ~{:.4}s (diff {:.4}s)",
        read.analysis.tempo.detected_bpm,
        read.analysis.audio.bpm,
        read.analysis.audio.beat_offset,
        expected,
        diff
    );
}

#[test]
fn pads_audio_without_precomputed_hook_uses_stems_to_find_sung_hook() {
    let rate = 12_000u32;
    let bpm = 120.0;
    let beat = 60.0 / bpm;
    let seconds = 40.0;
    let frames = (f64::from(rate) * seconds) as usize;
    let tau = std::f64::consts::TAU;
    let chorus = |t: f64| (8.0..16.0).contains(&t) || (26.0..34.0).contains(&t);
    let mut drums = vec![0.0_f64; frames];
    let mut index = 0;
    while 0.25 + index as f64 * beat < seconds - 0.5 {
        let from = ((0.25 + index as f64 * beat) * f64::from(rate)) as usize;
        for frame in 0..(rate as usize / 4) {
            let t = frame as f64 / f64::from(rate);
            let value = match index % 4 {
                0 => (t * 55.0 * tau).sin() * (-t * 18.0).exp() * 0.8,
                2 => (t * 190.0 * tau).sin() * (-t * 30.0).exp() * 0.5,
                _ => 0.0,
            };
            if let Some(slot) = drums.get_mut(from + frame) {
                *slot += value;
            }
        }
        index += 1;
    }
    let bass: Vec<f64> = (0..frames)
        .map(|f| (f as f64 / f64::from(rate) * 55.0 * tau).sin() * 0.1)
        .collect();
    let other: Vec<f64> = (0..frames)
        .map(|f| (f as f64 / f64::from(rate) * 440.0 * tau).sin() * 0.08)
        .collect();
    // Put vocals ONLY in the chorus so stem-aware hook finding picks the chorus.
    let vocals: Vec<f64> = (0..frames)
        .map(|f| {
            let t = f as f64 / f64::from(rate);
            if chorus(t) {
                (t * 330.0 * tau).sin() * 0.25
            } else {
                0.0
            }
        })
        .collect();
    let to_stereo = |sig: &[f64]| -> Vec<i16> {
        sig.iter()
            .flat_map(|v| [(v.clamp(-1.0, 1.0) * 30000.0) as i16; 2])
            .collect()
    };
    let mix: Vec<f64> = (0..frames)
        .map(|f| drums[f] + bass[f] + other[f] + vocals[f])
        .collect();
    let mix_pcm = to_stereo(&mix);
    let d_pcm = to_stereo(&drums);
    let b_pcm = to_stereo(&bass);
    let o_pcm = to_stereo(&other);
    let v_pcm = to_stereo(&vocals);
    let packed = stems::pack([&d_pcm, &b_pcm, &o_pcm, &v_pcm]).unwrap();
    let audio = stems::Audio::new(&mix_pcm, 2, Some(&packed)).unwrap();
    // Call pads_audio with `hook: None` and `bpm: Some(120.0)` — must pass full Signals!
    let pads = source::pads_audio(
        &audio,
        rate,
        serde_json::from_value(json!({
            "instrument": true,
            "cutRpm": 100.0 / 3.0,
            "bpm": bpm,
            "beatOffset": 0.25
        }))
        .unwrap(),
    )
    .unwrap();
    let slices: Vec<_> = pads.iter().filter(|p| p.slice.is_some()).collect();
    assert_eq!(slices.len(), 8);
    let first_sec = slices[0].start_frame as f64 / f64::from(rate);
    assert!(
        (7.5..16.5).contains(&first_sec) || (25.5..34.5).contains(&first_sec),
        "stem-aware hook search should land in the sung chorus, got {first_sec:.2}s"
    );
    let drum_pads: Vec<_> = pads.iter().filter(|p| p.slice.is_none()).collect();
    assert!(drum_pads.iter().all(|p| p.source == stems::Source::Drums));
}
