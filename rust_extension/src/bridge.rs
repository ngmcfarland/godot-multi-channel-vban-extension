use std::net::{ToSocketAddrs, UdpSocket};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use godot::prelude::*;

use crate::mixer::{
    Mixer, MixerError, DEFAULT_CROSSOVER_HZ, DEFAULT_GAIN_RAMP_SECONDS, OUTPUT_CHANNEL_COUNT,
};
use crate::vban::{build_packet, next_frame_number, CHANNEL_COUNT, FRAMES_PER_PACKET, SAMPLE_RATE};

enum WorkerCommand {
    SetGains(i32, Vec<f32>),
    PlayBuffer(i32, Vec<f32>, bool),
    StopEmitter(i32),
    SetMasterGain(f32),
    SetSubwooferGain(f32),
    SetSubwooferCrossover(f32),
    Stop,
}

struct WorkerHandle {
    commands: Sender<WorkerCommand>,
    errors: Receiver<String>,
    voice_count: Arc<AtomicUsize>,
    peak_levels: Arc<[AtomicU32; OUTPUT_CHANNEL_COUNT]>,
    thread: Option<JoinHandle<()>>,
}

impl WorkerHandle {
    fn stop(mut self) {
        let _ = self.commands.send(WorkerCommand::Stop);
        if let Some(thread) = self.thread.take() {
            if thread.join().is_err() {
                godot_error!("VBAN audio worker panicked while stopping.");
            }
        }
    }

    fn finish(mut self) {
        if let Some(thread) = self.thread.take() {
            if thread.join().is_err() {
                godot_error!("VBAN audio worker panicked.");
            }
        }
    }
}

#[derive(GodotClass)]
#[class(base=Node)]
pub struct VbanSpatialMixer {
    #[base]
    base: Base<Node>,
    worker: Option<WorkerHandle>,
    last_error: String,
}

#[godot_api]
impl INode for VbanSpatialMixer {
    fn init(base: Base<Node>) -> Self {
        Self {
            base,
            worker: None,
            last_error: String::new(),
        }
    }

    fn ready(&mut self) {
        self.base_mut().set_process(true);
    }

    fn process(&mut self, _delta: f64) {
        let mut finished = false;
        if let Some(worker) = self.worker.as_ref() {
            for error in worker.errors.try_iter() {
                self.last_error = error.clone();
                godot_error!("VBAN audio worker: {}", error);
            }
            finished = worker.thread.as_ref().is_some_and(JoinHandle::is_finished);
        }
        if finished {
            if let Some(worker) = self.worker.take() {
                worker.finish();
            }
        }
    }

    fn exit_tree(&mut self) {
        self.stop_worker();
    }
}

#[godot_api]
impl VbanSpatialMixer {
    #[func]
    pub fn start_stream(
        &mut self,
        target_ip: GString,
        port: i32,
        stream_name: GString,
        sample_rate: i32,
    ) -> bool {
        self.stop_worker();
        self.last_error.clear();

        if !(1..=u16::MAX as i32).contains(&port) {
            return self.report_error("UDP port must be between 1 and 65535.");
        }
        if sample_rate != SAMPLE_RATE as i32 {
            return self
                .report_error("The current VBAN packetizer requires a 48000 Hz sample rate.");
        }

        let address_text = format!("{target_ip}:{port}");
        let target = match address_text.to_socket_addrs() {
            Ok(mut addresses) => match addresses.next() {
                Some(address) => address,
                None => return self.report_error("Target hostname resolved to no addresses."),
            },
            Err(error) => {
                return self.report_error(&format!("Invalid VBAN target '{address_text}': {error}"))
            }
        };
        let socket = match UdpSocket::bind("0.0.0.0:0") {
            Ok(socket) => socket,
            Err(error) => return self.report_error(&format!("Cannot open UDP socket: {error}")),
        };
        if let Err(error) = socket.connect(target) {
            return self.report_error(&format!("Cannot connect UDP socket to {target}: {error}"));
        }

        let stream_name = stream_name.to_string();
        let silence = [0_i16; FRAMES_PER_PACKET * CHANNEL_COUNT];
        if let Err(error) = build_packet(&stream_name, 0, &silence) {
            return self.report_error(&format!("Invalid VBAN stream name: {error}"));
        }

        let mixer = match Mixer::new(
            sample_rate as u32,
            DEFAULT_CROSSOVER_HZ,
            DEFAULT_GAIN_RAMP_SECONDS,
            1.0,
        ) {
            Ok(mixer) => mixer,
            Err(error) => return self.report_error(&format!("Cannot create audio mixer: {error}")),
        };

        let (command_tx, command_rx) = mpsc::channel();
        let (error_tx, error_rx) = mpsc::channel();
        let voice_count = Arc::new(AtomicUsize::new(0));
        let peak_levels = Arc::new(std::array::from_fn(|_| AtomicU32::new(0)));
        let worker_voice_count = Arc::clone(&voice_count);
        let worker_peak_levels = Arc::clone(&peak_levels);
        let thread = match thread::Builder::new()
            .name("vban-audio".to_owned())
            .spawn(move || {
                audio_worker(
                    socket,
                    command_rx,
                    error_tx,
                    worker_voice_count,
                    worker_peak_levels,
                    mixer,
                    stream_name,
                );
            }) {
            Ok(thread) => thread,
            Err(error) => {
                return self.report_error(&format!("Cannot start VBAN audio worker: {error}"))
            }
        };

        self.worker = Some(WorkerHandle {
            commands: command_tx,
            errors: error_rx,
            voice_count,
            peak_levels,
            thread: Some(thread),
        });
        true
    }

    #[func]
    pub fn stop_stream(&mut self) {
        self.stop_worker();
    }

    #[func]
    pub fn set_emitter_gains(&mut self, emitter_id: i32, gains: PackedFloat32Array) -> bool {
        if gains.len() != OUTPUT_CHANNEL_COUNT {
            return self.report_error(&format!(
                "Emitter gains must contain {OUTPUT_CHANNEL_COUNT} values."
            ));
        }
        self.send_command(WorkerCommand::SetGains(
            emitter_id,
            gains.as_slice().to_vec(),
        ))
    }

    #[func]
    pub fn play_buffer(
        &mut self,
        emitter_id: i32,
        pcm_f32: PackedFloat32Array,
        loop_audio: bool,
    ) -> bool {
        self.send_command(WorkerCommand::PlayBuffer(
            emitter_id,
            pcm_f32.as_slice().to_vec(),
            loop_audio,
        ))
    }

    #[func]
    pub fn stop_emitter(&mut self, emitter_id: i32) -> bool {
        self.send_command(WorkerCommand::StopEmitter(emitter_id))
    }

    #[func]
    pub fn set_master_gain(&mut self, gain: f32) -> bool {
        self.send_command(WorkerCommand::SetMasterGain(gain))
    }

    #[func]
    pub fn set_subwoofer_gain(&mut self, gain: f32) -> bool {
        self.send_command(WorkerCommand::SetSubwooferGain(gain))
    }

    #[func]
    pub fn set_subwoofer_crossover(&mut self, crossover_hz: f32) -> bool {
        self.send_command(WorkerCommand::SetSubwooferCrossover(crossover_hz))
    }

    #[func]
    pub fn active_voice_count(&self) -> i32 {
        self.worker
            .as_ref()
            .map(|worker| worker.voice_count.load(Ordering::Relaxed) as i32)
            .unwrap_or(0)
    }

    #[func]
    pub fn channel_peak_levels(&self) -> PackedFloat32Array {
        let mut peaks = PackedFloat32Array::new();
        if let Some(worker) = self.worker.as_ref() {
            for peak in worker.peak_levels.iter() {
                peaks.push(f32::from_bits(peak.load(Ordering::Relaxed)));
            }
        } else {
            for _ in 0..OUTPUT_CHANNEL_COUNT {
                peaks.push(0.0);
            }
        }
        peaks
    }

    #[func]
    pub fn last_error(&self) -> GString {
        self.last_error.clone().into()
    }

    fn send_command(&mut self, command: WorkerCommand) -> bool {
        let Some(worker) = self.worker.as_ref() else {
            return self.report_error("VBAN stream is not running.");
        };
        if let Err(error) = worker.commands.send(command) {
            return self.report_error(&format!("VBAN audio worker is unavailable: {error}"));
        }
        true
    }

    fn stop_worker(&mut self) {
        if let Some(worker) = self.worker.take() {
            worker.stop();
        }
    }

    fn report_error(&mut self, message: &str) -> bool {
        self.last_error = message.to_owned();
        godot_error!("{}", message);
        false
    }
}

fn audio_worker(
    socket: UdpSocket,
    commands: Receiver<WorkerCommand>,
    errors: Sender<String>,
    voice_count: Arc<AtomicUsize>,
    peak_levels: Arc<[AtomicU32; OUTPUT_CHANNEL_COUNT]>,
    mut mixer: Mixer,
    stream_name: String,
) {
    let interval = Duration::from_secs_f64(FRAMES_PER_PACKET as f64 / SAMPLE_RATE as f64);
    let mut next_packet = Instant::now();
    let mut frame_number = 0_u32;
    let mut mix_samples = vec![0.0_f32; FRAMES_PER_PACKET * CHANNEL_COUNT];
    let mut pcm_samples = vec![0_i16; FRAMES_PER_PACKET * CHANNEL_COUNT];

    loop {
        let wait = next_packet.saturating_duration_since(Instant::now());
        if !wait.is_zero() {
            match commands.recv_timeout(wait) {
                Ok(command) => {
                    if !apply_command(command, &mut mixer, &errors) {
                        break;
                    }
                    voice_count.store(mixer.active_voice_count(), Ordering::Relaxed);
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => {}
            }
        }

        loop {
            match commands.try_recv() {
                Ok(command) => {
                    if !apply_command(command, &mut mixer, &errors) {
                        voice_count.store(0, Ordering::Relaxed);
                        return;
                    }
                    voice_count.store(mixer.active_voice_count(), Ordering::Relaxed);
                }
                Err(TryRecvError::Disconnected) => {
                    voice_count.store(0, Ordering::Relaxed);
                    return;
                }
                Err(TryRecvError::Empty) => break,
            }
        }

        if let Err(error) = mixer.mix_into(&mut mix_samples) {
            let _ = errors.send(format!("Audio mix failed: {error}"));
            break;
        }
        update_peak_levels(&mix_samples, &peak_levels);
        voice_count.store(mixer.active_voice_count(), Ordering::Relaxed);
        for (pcm, sample) in pcm_samples.iter_mut().zip(mix_samples.iter().copied()) {
            *pcm = float_to_i16(sample);
        }
        let packet = match build_packet(&stream_name, frame_number, &pcm_samples) {
            Ok(packet) => packet,
            Err(error) => {
                let _ = errors.send(format!("VBAN packet build failed: {error}"));
                break;
            }
        };
        if let Err(error) = socket.send(&packet) {
            let _ = errors.send(format!("VBAN UDP send failed: {error}"));
            break;
        }

        frame_number = next_frame_number(frame_number);
        next_packet += interval;
        let now = Instant::now();
        if next_packet <= now {
            next_packet = now + interval;
        }
    }

    voice_count.store(0, Ordering::Relaxed);
}

fn apply_command(command: WorkerCommand, mixer: &mut Mixer, errors: &Sender<String>) -> bool {
    let result: Result<(), MixerError> = match command {
        WorkerCommand::SetGains(emitter_id, gains) => mixer.set_gains(emitter_id, &gains),
        WorkerCommand::PlayBuffer(emitter_id, samples, loop_audio) => {
            mixer.play_buffer(emitter_id, samples, loop_audio)
        }
        WorkerCommand::StopEmitter(emitter_id) => {
            mixer.stop_emitter(emitter_id);
            Ok(())
        }
        WorkerCommand::SetMasterGain(gain) => mixer.set_master_gain(gain),
        WorkerCommand::SetSubwooferGain(gain) => mixer.set_subwoofer_gain(gain),
        WorkerCommand::SetSubwooferCrossover(crossover_hz) => {
            mixer.set_subwoofer_crossover(crossover_hz)
        }
        WorkerCommand::Stop => return false,
    };
    if let Err(error) = result {
        let _ = errors.send(error.to_string());
    }
    true
}

fn float_to_i16(sample: f32) -> i16 {
    let sample = sample.clamp(-1.0, 1.0);
    if sample <= -1.0 {
        i16::MIN
    } else {
        (sample * i16::MAX as f32).round() as i16
    }
}

fn update_peak_levels(samples: &[f32], peak_levels: &[AtomicU32; OUTPUT_CHANNEL_COUNT]) {
    let mut peaks = [0.0_f32; OUTPUT_CHANNEL_COUNT];
    for frame in samples.chunks_exact(OUTPUT_CHANNEL_COUNT) {
        for (channel, sample) in frame.iter().enumerate() {
            peaks[channel] = peaks[channel].max(sample.abs());
        }
    }
    for (peak, value) in peak_levels.iter().zip(peaks) {
        peak.store(value.to_bits(), Ordering::Relaxed);
    }
}
