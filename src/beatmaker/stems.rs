//! The record's stems: drums, bass, other and vocals, aligned with the mix.
//!
//! A host separates the record, conforms each stem to the mix's rate and
//! length with `conform`, and packs the four stereo stems into one buffer of
//! eight interleaved channels with `pack`. Pads, hits and placed windows name
//! a `Source`. Without stems, every source reads the mix.
use rubato::{FftFixedInOut, Resampler};
use serde::{Deserialize, Serialize};

/// Stem order in a packed buffer.
pub const ROLES: [&str; 4] = ["drums", "bass", "other", "vocals"];
/// Interleaved channels in a packed buffer: four stereo stems.
pub const PACKED_CHANNELS: usize = 8;

/// What a pad, a hit or a window plays.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Source {
    #[default]
    Mix,
    Drums,
    Bass,
    Other,
    Vocals,
    /// Everything except the vocals.
    Instrumental,
    /// Everything except the drums.
    Backing,
    /// The bass and the other instruments: no drums and no vocals.
    Music,
}

impl Source {
    /// Gains of the drums, bass, other and vocals stems that make this source.
    /// The mix has none: it reads the mix itself.
    pub fn weights(self) -> Option<[f32; 4]> {
        match self {
            Source::Mix => None,
            Source::Drums => Some([1.0, 0.0, 0.0, 0.0]),
            Source::Bass => Some([0.0, 1.0, 0.0, 0.0]),
            Source::Other => Some([0.0, 0.0, 1.0, 0.0]),
            Source::Vocals => Some([0.0, 0.0, 0.0, 1.0]),
            Source::Instrumental => Some([1.0, 1.0, 1.0, 0.0]),
            Source::Backing => Some([0.0, 1.0, 1.0, 1.0]),
            Source::Music => Some([0.0, 1.0, 1.0, 0.0]),
        }
    }

    pub fn is_vocal(self) -> bool {
        self == Source::Vocals
    }
}

/// The mix and, when the host has them, its stems at the same rate and length.
#[derive(Clone, Copy)]
pub struct Audio<'a> {
    pub mix: &'a [i16],
    pub channels: usize,
    pub frames: usize,
    stems: Option<&'a [i16]>,
}

/// Two-pole Butterworth low-pass filter used as an anti-aliasing pre-filter
/// before decimating analysis signals so high-frequency content (e.g. >6 kHz
/// cymbals) does not alias down into band energy ratios.
pub(super) struct Butterworth2Lpf {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1: f64,
    z2: f64,
}

impl Butterworth2Lpf {
    pub(super) fn new(sample_rate: f64, cutoff_hz: f64) -> Self {
        let fc = cutoff_hz.clamp(20.0, sample_rate * 0.48);
        let omega = std::f64::consts::TAU * fc / sample_rate;
        let cos_w = omega.cos();
        let alpha = omega.sin() / std::f64::consts::SQRT_2;
        let a0 = 1.0 + alpha;
        Self {
            b0: ((1.0 - cos_w) * 0.5) / a0,
            b1: (1.0 - cos_w) / a0,
            b2: ((1.0 - cos_w) * 0.5) / a0,
            a1: (-2.0 * cos_w) / a0,
            a2: (1.0 - alpha) / a0,
            z1: 0.0,
            z2: 0.0,
        }
    }

    #[inline]
    pub(super) fn process(&mut self, x: f64) -> f64 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }
}

impl<'a> Audio<'a> {
    pub fn new(mix: &'a [i16], channels: usize, stems: Option<&'a [i16]>) -> Result<Self, String> {
        if !(1..=2).contains(&channels) || mix.len() % channels != 0 {
            return Err("Invalid source audio.".into());
        }
        let frames = mix.len() / channels;
        let stems = stems.filter(|stems| !stems.is_empty());
        if let Some(stems) = stems {
            if stems.len() != frames * PACKED_CHANNELS {
                return Err("The stems do not match the record's length.".into());
            }
        }
        Ok(Self {
            mix,
            channels,
            frames,
            stems,
        })
    }

    pub fn has_stems(&self) -> bool {
        self.stems.is_some()
    }

    /// One sample of `source` in channel 0 (left) or 1 (right), full scale 1.
    #[inline]
    pub fn sample(&self, source: Source, frame: usize, channel: usize) -> f32 {
        match (self.stems, source.weights()) {
            (Some(stems), Some(weights)) => {
                let base = frame * PACKED_CHANNELS + channel;
                let mut sum = 0.0_f32;
                for (stem, weight) in weights.iter().enumerate() {
                    if *weight != 0.0 {
                        sum += f32::from(stems[base + stem * 2]) * weight;
                    }
                }
                sum / 32768.0
            }
            _ => {
                f32::from(self.mix[frame * self.channels + channel.min(self.channels - 1)])
                    / 32768.0
            }
        }
    }

    /// The source as mono at about 12 kHz, band-limited before decimation so
    /// high-frequency cymbals do not alias into lower bands, with the reduced rate.
    pub fn mono(&self, source: Source, sample_rate: u32) -> (Vec<f32>, f64) {
        let stride = (sample_rate as usize / 12000).max(1);
        let reduced_rate = f64::from(sample_rate) / stride as f64;
        if stride == 1 {
            let signal = (0..self.frames)
                .map(|frame| (self.sample(source, frame, 0) + self.sample(source, frame, 1)) * 0.5)
                .collect();
            return (signal, reduced_rate);
        }
        let mut lpf = Butterworth2Lpf::new(f64::from(sample_rate), reduced_rate * 0.45);
        let blocks = self.frames / stride;
        let mut signal = Vec::with_capacity(blocks);
        for block in 0..blocks {
            let mut sum = 0.0_f64;
            for frame in block * stride..(block + 1) * stride {
                let mono =
                    f64::from(self.sample(source, frame, 0) + self.sample(source, frame, 1)) * 0.5;
                sum += lpf.process(mono);
            }
            signal.push((sum / stride as f64) as f32);
        }
        (signal, reduced_rate)
    }
}

/// One stem as stereo i16 at `target_rate`, `target_frames` long: resampled
/// without delay, then padded with silence or cut to the mix's length.
pub fn conform(
    samples: &[i16],
    sample_rate: u32,
    channels: usize,
    target_rate: u32,
    target_frames: usize,
) -> Result<Vec<i16>, String> {
    if !(8000..=192000).contains(&sample_rate)
        || !(8000..=192000).contains(&target_rate)
        || !(1..=2).contains(&channels)
        || samples.len() % channels != 0
        || target_frames > target_rate as usize * 600
    {
        return Err("Invalid stem audio.".into());
    }
    let frames = samples.len() / channels;
    let input: [Vec<f32>; 2] = std::array::from_fn(|channel| {
        (0..frames)
            .map(|frame| f32::from(samples[frame * channels + channel.min(channels - 1)]) / 32768.0)
            .collect()
    });
    let output = if sample_rate == target_rate {
        input
    } else {
        let (rate, target) = (sample_rate as usize, target_rate as usize);
        let (mut a, mut b) = (rate, target);
        while b != 0 {
            (a, b) = (b, a % b);
        }
        // An even output block gives an integer filter delay.
        let unit = 2 * target / a;
        let chunk = 1024_usize.div_ceil(unit) * unit;
        let mut resampler =
            FftFixedInOut::<f32>::new(rate, target, chunk, 2).map_err(|e| e.to_string())?;
        let delay = resampler.output_delay();
        let total = (frames as u64 * target as u64 / rate as u64) as usize;
        let mut output = [
            Vec::with_capacity(total + delay),
            Vec::with_capacity(total + delay),
        ];
        let mut position = 0;
        while output[0].len() < total + delay {
            let count = resampler.input_frames_next();
            let available = frames.saturating_sub(position).min(count);
            let slices = [
                &input[0][position..position + available],
                &input[1][position..position + available],
            ];
            let block = resampler
                .process_partial(if available == 0 { None } else { Some(&slices) }, None)
                .map_err(|e| e.to_string())?;
            for channel in 0..2 {
                output[channel].extend_from_slice(&block[channel]);
            }
            position += available;
        }
        output.map(|channel| channel[delay..delay + total].to_vec())
    };
    let mut out = vec![0_i16; target_frames * 2];
    for frame in 0..target_frames.min(output[0].len()) {
        for channel in 0..2 {
            out[frame * 2 + channel] = (output[channel][frame] * 32768.0)
                .round()
                .clamp(-32768.0, 32767.0) as i16;
        }
    }
    Ok(out)
}

/// Four conformed stereo stems, in `ROLES` order, as one buffer of eight
/// interleaved channels.
pub fn pack(stems: [&[i16]; 4]) -> Result<Vec<i16>, String> {
    let frames = stems[0].len() / 2;
    if stems.iter().any(|stem| stem.len() != frames * 2) {
        return Err("The stems differ in length.".into());
    }
    let mut out = vec![0_i16; frames * PACKED_CHANNELS];
    for frame in 0..frames {
        for (index, stem) in stems.iter().enumerate() {
            out[frame * PACKED_CHANNELS + index * 2] = stem[frame * 2];
            out[frame * PACKED_CHANNELS + index * 2 + 1] = stem[frame * 2 + 1];
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sources_read_their_stems_and_fall_back_to_the_mix() {
        let mix = vec![1000_i16, 2000, 3000, 4000];
        let stems: Vec<i16> = (0..16).map(|value| value as i16 * 100).collect();
        let without = Audio::new(&mix, 2, None).unwrap();
        assert_eq!(without.sample(Source::Vocals, 1, 1), 4000.0 / 32768.0);
        let with = Audio::new(&mix, 2, Some(&stems)).unwrap();
        // Frame 1 holds 800..1500: drums 800/900, bass 1000/1100, other 1200/1300, vocals 1400/1500.
        assert_eq!(with.sample(Source::Vocals, 1, 0), 1400.0 / 32768.0);
        assert_eq!(
            with.sample(Source::Instrumental, 1, 1),
            (900.0 + 1100.0 + 1300.0) / 32768.0
        );
        assert_eq!(with.sample(Source::Mix, 1, 0), 3000.0 / 32768.0);
        assert!(Audio::new(&mix, 2, Some(&stems[..8])).is_err());
    }

    #[test]
    fn conform_keeps_timing_across_rates() {
        let rate = 44100;
        let samples: Vec<i16> = (0..rate)
            .flat_map(|frame| {
                let value = ((frame as f64 * std::f64::consts::TAU * 440.0 / rate as f64).sin()
                    * 12000.0) as i16;
                [value, -value]
            })
            .collect();
        let out = conform(&samples, rate as u32, 2, 48000, 48000).unwrap();
        assert_eq!(out.len(), 96000);
        for frame in (2000..46000).step_by(997) {
            let expected = (frame as f64 * std::f64::consts::TAU * 440.0 / 48000.0).sin() * 12000.0;
            assert!(
                (f64::from(out[frame * 2]) - expected).abs() < 120.0,
                "{frame}"
            );
            assert_eq!(out[frame * 2], -out[frame * 2 + 1]);
        }
    }
}
