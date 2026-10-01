//! Renders a promo soundtrack in every style, with and without stems, the
//! way the promo's audio worker does: analyse, find the hooks, cut the kit,
//! compose, arrange and render, passing JSON between the steps.
//!
//!   cargo run --release --example promo_styles -- MIX.wav STEMS_DIR OUT_DIR [SECONDS] [VARIATION]
//!
//! STEMS_DIR holds drums.wav, bass.wav, other.wav and vocals.wav. The stems
//! are conformed to the mix's rate and length. Each output is a 32-bit float
//! WAV at the mix's rate, named STYLE-stems.wav or STYLE-mix.wav. A summary
//! of each render is printed as JSON.
use beatmaker::beatmaker::{programme, source, stems};
use serde_json::{json, Value};
use std::{fs, path::Path};

fn read_wav(path: &Path) -> Result<(Vec<i16>, u32, usize), String> {
    let bytes = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut at = 12;
    let (mut format, mut channels, mut rate, mut bits) = (0u16, 0usize, 0u32, 0u16);
    while at + 8 <= bytes.len() {
        let id = &bytes[at..at + 4];
        let size = u32::from_le_bytes(bytes[at + 4..at + 8].try_into().unwrap()) as usize;
        let body = &bytes[at + 8..(at + 8 + size).min(bytes.len())];
        if id == b"fmt " {
            format = u16::from_le_bytes([body[0], body[1]]);
            channels = u16::from_le_bytes([body[2], body[3]]) as usize;
            rate = u32::from_le_bytes(body[4..8].try_into().unwrap());
            bits = u16::from_le_bytes([body[14], body[15]]);
            if format == 0xfffe {
                format = u16::from_le_bytes([body[24], body[25]]);
            }
        } else if id == b"data" {
            let samples = match (format, bits) {
                (1, 16) => body
                    .chunks_exact(2)
                    .map(|b| i16::from_le_bytes([b[0], b[1]]))
                    .collect(),
                (1, 24) => body
                    .chunks_exact(3)
                    .map(|b| i16::from_le_bytes([b[1], b[2]]))
                    .collect(),
                (3, 32) => body
                    .chunks_exact(4)
                    .map(|b| {
                        (f32::from_le_bytes(b.try_into().unwrap()) * 32767.0)
                            .round()
                            .clamp(-32768.0, 32767.0) as i16
                    })
                    .collect(),
                _ => return Err(format!("{}: format {format}, {bits} bits", path.display())),
            };
            return Ok((samples, rate, channels));
        }
        at += 8 + size + size % 2;
    }
    Err(format!("{}: no data", path.display()))
}

fn write_wav(path: &Path, samples: &[f32], rate: u32) {
    let mut out = Vec::with_capacity(44 + samples.len() * 4);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + samples.len() as u32 * 4).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&3u16.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * 8).to_le_bytes());
    out.extend_from_slice(&8u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(samples.len() as u32 * 4).to_le_bytes());
    for value in samples {
        out.extend_from_slice(&value.to_le_bytes());
    }
    fs::write(path, out).unwrap();
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (mix_path, stems_dir, out_dir) = (
        Path::new(&args[0]),
        Path::new(&args[1]),
        Path::new(&args[2]),
    );
    let seconds: f64 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(30.0);
    let variation: u32 = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(0);
    fs::create_dir_all(out_dir).map_err(|e| e.to_string())?;
    let (mix, rate, channels) = read_wav(mix_path)?;
    let frames = mix.len() / channels;
    let conformed: Vec<Vec<i16>> = stems::ROLES
        .iter()
        .map(|role| {
            let (samples, stem_rate, stem_channels) =
                read_wav(&stems_dir.join(format!("{role}.wav")))?;
            stems::conform(&samples, stem_rate, stem_channels, rate, frames)
        })
        .collect::<Result<_, _>>()?;
    let packed = stems::pack([&conformed[0], &conformed[1], &conformed[2], &conformed[3]])?;
    for with_stems in [true, false] {
        let audio = stems::Audio::new(&mix, channels, with_stems.then_some(packed.as_slice()))?;
        let read = source::analyse_audio(&audio, rate, "lp")?;
        let analysis = serde_json::to_value(&read.analysis).unwrap();
        let bpm = read.analysis.audio.bpm;
        let hooks = source::hooks_audio(&audio, rate, bpm, read.analysis.audio.beat_offset)?;
        let hook = hooks.get(variation as usize % hooks.len().max(1)).cloned();
        let pads_input: source::PadsInput = serde_json::from_value(json!({
            "instrument": true, "variation": variation, "cutRpm": read.analysis.geometry.rpm, "hook": hook,
        }))
        .unwrap();
        let pads = source::pads_audio(&audio, rate, pads_input)?;
        let pads_json = serde_json::to_value(&pads).unwrap();
        let profiles: Vec<Value> = pads_json
            .as_array()
            .unwrap()
            .iter()
            .map(|pad| json!({ "index": pad["index"], "role": pad["role"], "profile": pad["profile"], "signature": pad["signature"], "rate": pad["rate"], "slice": pad["slice"] }))
            .collect();
        let genre = read
            .analysis
            .feels
            .first()
            .cloned()
            .unwrap_or_else(|| "hiphop".into());
        for style in ["chop", "mashup", "scratch", "cinematic"] {
            let genre = if style == "scratch" {
                "hiphop".to_string()
            } else {
                genre.clone()
            };
            let pattern = beatmaker::beat_pattern::generate(
                serde_json::from_value(json!({ "genre": genre, "bpm": read.analysis.play_bpm, "variation": variation, "bars": 4, "pads": profiles }))
                    .unwrap(),
            );
            let programme = programme::arrange(
                serde_json::from_value(json!({
                    "analysis": analysis, "pattern": pattern, "seconds": seconds, "style": style, "hook": hook,
                }))
                .unwrap(),
            );
            let render_input: programme::RenderInput =
                serde_json::from_value(json!({ "pads": pads_json, "programme": programme }))
                    .unwrap();
            let out = programme::render_audio(&audio, rate, &render_input)?;
            let name = format!("{style}-{}.wav", if with_stems { "stems" } else { "mix" });
            write_wav(&out_dir.join(&name), &out, rate);
            let peak = out.iter().fold(0.0_f32, |p, v| p.max(v.abs()));
            let rms =
                (out.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / out.len() as f64).sqrt();
            println!(
                "{}",
                json!({
                    "file": name, "bpm": programme.bpm, "hook_at": programme.source_start,
                    "hook_vocals": hook.as_ref().map(|h| h.vocals.clone()),
                    "sections": programme.sections.iter().map(|s| format!("{}@{:.1}", s.name, s.at)).collect::<Vec<_>>(),
                    "hits": programme.hits.len(), "windows": programme.source_windows.len(),
                    "scratches": programme.fx.scratches.len(), "peak": peak, "rms_db": 20.0 * rms.log10(),
                    "drum_pads_from_stems": pads.iter().filter(|p| p.source == stems::Source::Drums).count(),
                })
            );
        }
    }
    Ok(())
}
