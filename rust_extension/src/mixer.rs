use std::collections::HashMap;
use std::fmt;

pub const SPATIAL_CHANNEL_COUNT: usize = 43;
pub const OUTPUT_CHANNEL_COUNT: usize = 44;
pub const DEFAULT_CROSSOVER_HZ: f32 = 120.0;
pub const DEFAULT_GAIN_RAMP_SECONDS: f32 = 0.01;

#[derive(Debug, PartialEq)]
pub enum MixerError {
    InvalidSampleRate,
    InvalidCrossover,
    InvalidGain,
    InvalidSamples,
    InvalidGainCount { expected: usize, actual: usize },
    UnknownEmitter(i32),
    InvalidOutputLength(usize),
}

impl fmt::Display for MixerError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidSampleRate => write!(formatter, "sample rate must be positive"),
            Self::InvalidCrossover => write!(
                formatter,
                "subwoofer crossover must be above 0 Hz and below Nyquist"
            ),
            Self::InvalidGain => write!(formatter, "gains must be finite and non-negative"),
            Self::InvalidSamples => {
                write!(formatter, "voice samples must be non-empty and finite")
            }
            Self::InvalidGainCount { expected, actual } => write!(
                formatter,
                "expected {expected} spatial gains, received {actual}"
            ),
            Self::UnknownEmitter(emitter_id) => {
                write!(formatter, "emitter {emitter_id} is not playing")
            }
            Self::InvalidOutputLength(length) => write!(
                formatter,
                "output length {length} must be a multiple of {OUTPUT_CHANNEL_COUNT}"
            ),
        }
    }
}

impl std::error::Error for MixerError {}

pub struct Mixer {
    sample_rate: u32,
    crossover_hz: f32,
    gain_ramp_frames: usize,
    subwoofer_gain: f32,
    master_gain: f32,
    voices: HashMap<i32, Voice>,
}

impl Mixer {
    pub fn new(
        sample_rate: u32,
        crossover_hz: f32,
        gain_ramp_seconds: f32,
        subwoofer_gain: f32,
    ) -> Result<Self, MixerError> {
        if sample_rate == 0 {
            return Err(MixerError::InvalidSampleRate);
        }
        if !crossover_hz.is_finite()
            || crossover_hz <= 0.0
            || crossover_hz >= sample_rate as f32 / 2.0
        {
            return Err(MixerError::InvalidCrossover);
        }
        if !gain_ramp_seconds.is_finite() || gain_ramp_seconds < 0.0 || !valid_gain(subwoofer_gain)
        {
            return Err(MixerError::InvalidGain);
        }

        Ok(Self {
            sample_rate,
            crossover_hz,
            gain_ramp_frames: (gain_ramp_seconds * sample_rate as f32).round() as usize,
            subwoofer_gain,
            master_gain: 1.0,
            voices: HashMap::new(),
        })
    }

    pub fn play_buffer(
        &mut self,
        emitter_id: i32,
        samples: Vec<f32>,
        loop_audio: bool,
    ) -> Result<(), MixerError> {
        if samples.is_empty() || samples.iter().any(|sample| !sample.is_finite()) {
            return Err(MixerError::InvalidSamples);
        }

        let target_gains = self
            .voices
            .get(&emitter_id)
            .map(|voice| voice.target_gains)
            .unwrap_or([0.0; SPATIAL_CHANNEL_COUNT]);
        let mut voice = Voice::new(
            samples,
            loop_audio,
            target_gains,
            self.sample_rate,
            self.crossover_hz,
        );
        voice.set_target_gains(target_gains, self.gain_ramp_frames);
        self.voices.insert(emitter_id, voice);
        Ok(())
    }

    pub fn set_gains(&mut self, emitter_id: i32, gains: &[f32]) -> Result<(), MixerError> {
        if gains.len() != OUTPUT_CHANNEL_COUNT {
            return Err(MixerError::InvalidGainCount {
                expected: OUTPUT_CHANNEL_COUNT,
                actual: gains.len(),
            });
        }
        if gains.iter().any(|gain| !valid_gain(*gain)) {
            return Err(MixerError::InvalidGain);
        }
        let voice = self
            .voices
            .get_mut(&emitter_id)
            .ok_or(MixerError::UnknownEmitter(emitter_id))?;
        let mut spatial_gains = [0.0; SPATIAL_CHANNEL_COUNT];
        spatial_gains.copy_from_slice(&gains[..SPATIAL_CHANNEL_COUNT]);
        voice.set_target_gains(spatial_gains, self.gain_ramp_frames);
        Ok(())
    }

    pub fn stop_emitter(&mut self, emitter_id: i32) -> bool {
        self.voices.remove(&emitter_id).is_some()
    }

    pub fn set_master_gain(&mut self, gain: f32) -> Result<(), MixerError> {
        if !valid_gain(gain) {
            return Err(MixerError::InvalidGain);
        }
        self.master_gain = gain;
        Ok(())
    }

    pub fn set_subwoofer_gain(&mut self, gain: f32) -> Result<(), MixerError> {
        if !valid_gain(gain) {
            return Err(MixerError::InvalidGain);
        }
        self.subwoofer_gain = gain;
        Ok(())
    }

    pub fn set_subwoofer_crossover(&mut self, crossover_hz: f32) -> Result<(), MixerError> {
        if !crossover_hz.is_finite()
            || crossover_hz <= 0.0
            || crossover_hz >= self.sample_rate as f32 / 2.0
        {
            return Err(MixerError::InvalidCrossover);
        }
        self.crossover_hz = crossover_hz;
        for voice in self.voices.values_mut() {
            voice.low_pass = BiquadLowPass::new(self.sample_rate as f32, crossover_hz);
        }
        Ok(())
    }

    pub fn active_voice_count(&self) -> usize {
        self.voices.len()
    }

    pub fn mix_into(&mut self, output: &mut [f32]) -> Result<(), MixerError> {
        if output.len() % OUTPUT_CHANNEL_COUNT != 0 {
            return Err(MixerError::InvalidOutputLength(output.len()));
        }
        output.fill(0.0);
        let master_gain = self.master_gain;
        let subwoofer_gain = self.subwoofer_gain;

        for voice in self.voices.values_mut() {
            for frame in output.chunks_exact_mut(OUTPUT_CHANNEL_COUNT) {
                voice.advance_gains();
                let Some(sample) = voice.next_sample() else {
                    continue;
                };
                for (channel, output_sample) in
                    frame[..SPATIAL_CHANNEL_COUNT].iter_mut().enumerate()
                {
                    *output_sample += sample * voice.current_gains[channel] * master_gain;
                }
                frame[SPATIAL_CHANNEL_COUNT] +=
                    voice.low_pass.process(sample) * subwoofer_gain * master_gain;
            }
        }

        self.voices.retain(|_, voice| !voice.finished);
        Ok(())
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub fn crossover_hz(&self) -> f32 {
        self.crossover_hz
    }
}

struct Voice {
    samples: Vec<f32>,
    cursor: usize,
    loop_audio: bool,
    current_gains: [f32; SPATIAL_CHANNEL_COUNT],
    target_gains: [f32; SPATIAL_CHANNEL_COUNT],
    ramp_remaining: usize,
    low_pass: BiquadLowPass,
    finished: bool,
}

impl Voice {
    fn new(
        samples: Vec<f32>,
        loop_audio: bool,
        initial_gains: [f32; SPATIAL_CHANNEL_COUNT],
        sample_rate: u32,
        crossover_hz: f32,
    ) -> Self {
        Self {
            samples,
            cursor: 0,
            loop_audio,
            current_gains: initial_gains,
            target_gains: initial_gains,
            ramp_remaining: 0,
            low_pass: BiquadLowPass::new(sample_rate as f32, crossover_hz),
            finished: false,
        }
    }

    fn set_target_gains(&mut self, gains: [f32; SPATIAL_CHANNEL_COUNT], ramp_frames: usize) {
        self.target_gains = gains;
        self.ramp_remaining = ramp_frames;
        if ramp_frames == 0 {
            self.current_gains = gains;
        }
    }

    fn advance_gains(&mut self) {
        if self.ramp_remaining == 0 {
            return;
        }
        let remaining = self.ramp_remaining as f32;
        for channel in 0..SPATIAL_CHANNEL_COUNT {
            self.current_gains[channel] +=
                (self.target_gains[channel] - self.current_gains[channel]) / remaining;
        }
        self.ramp_remaining -= 1;
    }

    fn next_sample(&mut self) -> Option<f32> {
        if self.cursor >= self.samples.len() {
            if self.loop_audio {
                self.cursor = 0;
            } else {
                self.finished = true;
                return None;
            }
        }
        let sample = self.samples[self.cursor];
        self.cursor += 1;
        Some(sample)
    }
}

struct BiquadLowPass {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: f32,
    z2: f32,
}

impl BiquadLowPass {
    fn new(sample_rate: f32, cutoff_hz: f32) -> Self {
        let k = (std::f32::consts::PI * cutoff_hz / sample_rate).tan();
        let norm = 1.0 / (1.0 + std::f32::consts::SQRT_2 * k + k * k);
        let b0 = k * k * norm;
        Self {
            b0,
            b1: 2.0 * b0,
            b2: b0,
            a1: 2.0 * (k * k - 1.0) * norm,
            a2: (1.0 - std::f32::consts::SQRT_2 * k + k * k) * norm,
            z1: 0.0,
            z2: 0.0,
        }
    }

    fn process(&mut self, sample: f32) -> f32 {
        let output = self.b0 * sample + self.z1;
        self.z1 = self.b1 * sample - self.a1 * output + self.z2;
        self.z2 = self.b2 * sample - self.a2 * output;
        output
    }
}

fn valid_gain(gain: f32) -> bool {
    gain.is_finite() && gain >= 0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mixer(ramp_seconds: f32) -> Mixer {
        Mixer::new(48_000, DEFAULT_CROSSOVER_HZ, ramp_seconds, 1.0).unwrap()
    }

    #[test]
    fn mixes_mono_voice_to_spatial_channels_and_subwoofer() {
        let mut mixer = mixer(0.0);
        mixer.play_buffer(7, vec![1.0, 0.5], false).unwrap();
        let mut gains = [0.0; OUTPUT_CHANNEL_COUNT];
        gains[2] = 0.75;
        mixer.set_gains(7, &gains).unwrap();

        let mut output = [0.0; OUTPUT_CHANNEL_COUNT * 2];
        mixer.mix_into(&mut output).unwrap();

        assert_eq!(output[2], 0.75);
        assert_eq!(output[OUTPUT_CHANNEL_COUNT + 2], 0.375);
        for channel in 0..SPATIAL_CHANNEL_COUNT {
            if channel != 2 {
                assert_eq!(output[channel], 0.0);
            }
        }
        assert!(output[SPATIAL_CHANNEL_COUNT] > 0.0);
    }

    #[test]
    fn gain_updates_ramp_over_the_configured_duration() {
        let mut mixer = mixer(DEFAULT_GAIN_RAMP_SECONDS);
        mixer.play_buffer(1, vec![1.0; 481], false).unwrap();
        let mut gains = [0.0; OUTPUT_CHANNEL_COUNT];
        gains[0] = 1.0;
        mixer.set_gains(1, &gains).unwrap();
        let mut output = vec![0.0; 481 * OUTPUT_CHANNEL_COUNT];

        mixer.mix_into(&mut output).unwrap();

        assert!(output[0] > 0.0 && output[0] < 0.01);
        assert!((output[480 * OUTPUT_CHANNEL_COUNT] - 1.0).abs() < 1e-6);
    }

    #[test]
    fn low_pass_preserves_low_tones_and_reduces_high_tones() {
        let mut low_pass = BiquadLowPass::new(48_000.0, 120.0);
        let low_rms = tone_rms(&mut low_pass, 100.0);
        let mut low_pass = BiquadLowPass::new(48_000.0, 120.0);
        let high_rms = tone_rms(&mut low_pass, 1_000.0);

        assert!(low_rms > 0.55, "100 Hz RMS was {low_rms}");
        assert!(high_rms < 0.05, "1 kHz RMS was {high_rms}");
    }

    #[test]
    fn rejects_invalid_gain_vectors_and_output_lengths() {
        let mut mixer = mixer(0.0);
        mixer.play_buffer(4, vec![1.0], false).unwrap();
        assert!(matches!(
            mixer.set_gains(4, &[0.0; SPATIAL_CHANNEL_COUNT]),
            Err(MixerError::InvalidGainCount { .. })
        ));
        let mut invalid_gain = [0.0; OUTPUT_CHANNEL_COUNT];
        invalid_gain[0] = f32::NAN;
        assert_eq!(
            mixer.set_gains(4, &invalid_gain),
            Err(MixerError::InvalidGain)
        );
        assert_eq!(
            mixer.mix_into(&mut [0.0; OUTPUT_CHANNEL_COUNT - 1]),
            Err(MixerError::InvalidOutputLength(OUTPUT_CHANNEL_COUNT - 1))
        );
    }

    fn tone_rms(filter: &mut BiquadLowPass, frequency_hz: f32) -> f32 {
        let mut square_sum = 0.0;
        let sample_count = 48_000;
        for frame in 0..sample_count {
            let phase = std::f32::consts::TAU * frequency_hz * frame as f32 / 48_000.0;
            let filtered = filter.process(phase.sin());
            if frame > 2_400 {
                square_sum += filtered * filtered;
            }
        }
        (square_sum / (sample_count - 2_400) as f32).sqrt()
    }
}
