//! Turn-independent instrument voices. Ring scans locate music; they do not
//! set the duration, playback speed or clock of a composed sample instrument.
use super::{composer, pattern, source::SamplePad};

#[derive(Clone)]
struct Candidate {
    from: usize,
    end: usize,
    role: usize,
    profile: pattern::SourceProfile,
    level: f64,
}

fn level(signal: &[f32]) -> f64 {
    (signal.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / signal.len().max(1) as f64).sqrt()
}

fn colour(p: &pattern::SourceProfile, role: usize) -> f64 {
    match role {
        0 => p.low * 0.8 + p.transient * 0.2,
        1 => p.mid * 0.55 + p.transient * 0.45,
        2 => p.high * 0.8 + p.transient * 0.2,
        _ => p.mid * 0.65 + (1.0 - p.transient) * 0.35,
    }
}

fn distance(a: &pattern::SourceProfile, b: &pattern::SourceProfile) -> f64 {
    ((a.low - b.low).abs()
        + (a.mid - b.mid).abs()
        + (a.high - b.high).abs()
        + (a.transient - b.transient).abs())
        / 4.0
}

fn noise(seed: u32, frame: usize, seat: usize) -> f64 {
    let mut x =
        seed.wrapping_mul(0x9e3779b9) ^ frame as u32 ^ (seat as u32).wrapping_mul(0x85ebca6b);
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb352d);
    x ^= x >> 15;
    f64::from(x) / f64::from(u32::MAX)
}

pub(super) fn build(
    signal: &[f32],
    rate: f64,
    sample_rate: u32,
    source_frames: usize,
    variation: u32,
) -> Result<Vec<SamplePad>, String> {
    // Reuse the sampler's attack detector across the source, not the selected
    // groove windows. Bound expensive signature analysis to 96 source sites.
    let attacks = crate::tempo_detect::detect_onsets(signal, rate, 2048);
    let mut anchors: Vec<usize> = attacks
        .iter()
        .map(|ratio| (ratio * signal.len() as f64) as usize)
        .collect();
    if anchors.len() < 8 {
        // Sustained/quiet material can have few discrete attacks. Inspect a
        // bounded spread of real regions as well; silence is rejected below.
        anchors.extend((0..32).map(|i| i * signal.len() / 32));
        anchors.sort_unstable();
        anchors.dedup();
    }
    let stride = anchors.len().div_ceil(96).max(1);
    let mut candidates = Vec::new();
    for position in (variation as usize % stride..anchors.len()).step_by(stride) {
        let from = anchors[position].saturating_sub((rate * 0.004) as usize);
        let end = (from + (rate * 0.5) as usize).min(signal.len());
        if end - from < (rate * 0.025) as usize {
            continue;
        }
        let signature = composer::signature(&signal[from..end], rate)?;
        if signature.peak < 0.008 || signature.rms < 0.001 {
            continue;
        }
        for role in 0..3 {
            let voice = &signature.voices[role];
            let start = from + (voice.offset * (end - from) as f64).round() as usize;
            let maximum = [0.11_f64, 0.085, 0.05][role].min(voice.body_seconds);
            let mut stop = (start + (maximum * rate) as usize).min(signal.len());
            // Keep the attack and trim its decay when it falls below a useful
            // body level. Continuous material simply uses the short maximum.
            let hop = (rate * 0.005).round() as usize;
            let peak = signal[start..stop]
                .chunks(hop)
                .map(level)
                .fold(0.0_f64, f64::max);
            for at in ((start + (rate * 0.025) as usize)..stop).step_by(hop) {
                if level(&signal[at..(at + hop).min(stop)]) < peak * 0.16 {
                    stop = (at + hop).min(stop);
                    break;
                }
            }
            candidates.push(Candidate {
                from: start,
                end: stop,
                role,
                profile: voice.profile.clone(),
                level: level(&signal[start..stop]),
            });
        }
        // Separate sample fragments have their own attack-to-attack bounds.
        // They can cross any number of record revolutions. Different spans
        // retain syllables, answers and longer musical statements.
        let skip = [1, 2, 4, 8][position % 4];
        let stop = anchors.get(position + skip).copied().unwrap_or_else(|| {
            (from + (rate * [0.35, 0.65, 1.1, 2.4][position % 4]) as usize).min(signal.len())
        });
        let stop = stop
            .max(from + (rate * 0.18) as usize)
            .min(from + (rate * 3.2) as usize)
            .min(signal.len());
        if stop > from + (rate * 0.15) as usize {
            let profile = pattern::source_profile(&signal[from..stop], rate);
            candidates.push(Candidate {
                from,
                end: stop,
                role: 3,
                profile,
                level: level(&signal[from..stop]),
            });
        }
    }
    let maximum = candidates.iter().map(|c| c.level).fold(0.0_f64, f64::max);
    let mut chosen: Vec<&Candidate> = Vec::new();
    let mut pads = Vec::new();
    let frame_scale = f64::from(sample_rate) / rate;
    for seat in 0..16 {
        let role = if seat < 12 { seat % 3 } else { 3 };
        let rank = |c: &Candidate| {
            let same_role: Vec<_> = chosen.iter().filter(|old| old.role == role).collect();
            let novelty = same_role
                .iter()
                .map(|old| {
                    let timbre = distance(&old.profile, &c.profile);
                    let length = ((old.end - old.from) as f64 / (c.end - c.from).max(1) as f64)
                        .ln()
                        .abs()
                        .min(1.0);
                    if role == 3 {
                        timbre * 0.5 + length * 0.5
                    } else {
                        timbre
                    }
                })
                .fold(1.0_f64, f64::min);
            let spread = chosen
                .iter()
                .map(|old| old.from.abs_diff(c.from) as f64 / (rate * 2.0))
                .fold(1.0_f64, f64::min)
                .min(1.0);
            colour(&c.profile, role) * 0.5
                + (c.level / maximum.max(1e-9)).sqrt() * 0.1
                + novelty * 0.18
                + spread * 0.1
                + noise(variation, c.from, seat) * 0.12
        };
        let mut options: Vec<_> = candidates
            .iter()
            .filter(|c| {
                c.role == role
                    && c.level >= maximum * 0.04
                    && chosen
                        .iter()
                        .all(|old| old.from.abs_diff(c.from) as f64 > rate * 0.035)
            })
            .collect();
        options.sort_by(|a, b| rank(b).total_cmp(&rank(a)).then(a.from.cmp(&b.from)));
        // Rotate among several good candidates, not just tiny changes in
        // their ranking. Repeated NEW BEAT genuinely changes source material.
        let top = options.len().min(4);
        if top == 0 {
            continue;
        }
        options[..top].rotate_left(variation as usize % top);
        for candidate in options {
            let mut signature = composer::signature(&signal[candidate.from..candidate.end], rate)?;
            if pads
                .iter()
                .any(|p: &SamplePad| p.signature.fingerprint == signature.fingerprint)
            {
                continue;
            }
            // This is the instrument's actual sound. Audition, composition,
            // model descriptors and export all reference this exact crop.
            let profile = signature.profile.clone();
            for voice in &mut signature.voices {
                voice.offset = 0.0;
                voice.body_seconds = signature.seconds;
                voice.profile = profile.clone();
            }
            signature.profile.onset_ratio = 0.0;
            let start_frame = (candidate.from as f64 * frame_scale).round() as usize;
            let frame_count =
                ((candidate.end - candidate.from) as f64 * frame_scale).round() as usize;
            let frame_count = frame_count.min(source_frames.saturating_sub(start_frame));
            if frame_count == 0 {
                continue;
            }
            pads.push(SamplePad {
                index: pads.len(),
                start_frame,
                frame_count,
                rate: 1.0,
                profile,
                signature,
                waveform: crate::waveform_envelope(&signal[candidate.from..candidate.end], 40),
                role: ["LOW", "SNAP", "TOP", "CHOP"][role].into(),
                // Geometry is supplied later solely for the source display.
                ring: 0.0,
                score: rank(candidate),
                rung: 0.0,
            });
            chosen.push(candidate);
            break;
        }
    }
    if pads.is_empty() {
        return Err("No audible sample material was found.".into());
    }
    Ok(pads)
}
