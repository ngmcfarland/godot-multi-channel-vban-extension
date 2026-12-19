use std::error::Error;
use std::net::{SocketAddr, ToSocketAddrs, UdpSocket};
use std::thread;
use std::time::{Duration, Instant};

use vban_spatial_mixer::vban::{
    build_packet, next_frame_number, CHANNEL_COUNT, FRAMES_PER_PACKET, MAX_VBAN_PACKET_SIZE,
    SAMPLE_RATE, VBAN_HEADER_SIZE,
};

const DEFAULT_TARGET: &str = "192.168.1.100:6980";
const DEFAULT_STREAM_NAME: &str = "SPATIAL44";
const DEFAULT_FREQUENCY_HZ: f64 = 440.0;
const DEFAULT_AMPLITUDE: f64 = 0.01;
const DEFAULT_DURATION_SECONDS: f64 = 3.0;
const DEFAULT_SECONDS_PER_CHANNEL: f64 = 1.0;
const MAX_AMPLITUDE: f64 = 0.1;
const FADE_SECONDS: f64 = 0.01;

#[derive(Clone, Copy)]
enum Mode {
    Channel(usize),
    Sweep,
}

struct Options {
    target: SocketAddr,
    stream_name: String,
    mode: Mode,
    frequency_hz: f64,
    amplitude: f64,
    duration_frames: u64,
}

fn main() {
    if let Err(error) = run() {
        eprintln!("error: {error}");
        std::process::exit(2);
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let options = parse_args()?;
    let socket = UdpSocket::bind("0.0.0.0:0")?;
    let packet_interval = Duration::from_secs_f64(FRAMES_PER_PACKET as f64 / SAMPLE_RATE as f64);
    let mut next_deadline = Instant::now();
    let mut frame_number = 0_u32;
    let mut frames_sent = 0_u64;
    let mut samples = vec![0_i16; FRAMES_PER_PACKET * CHANNEL_COUNT];

    println!(
        "Sending {} Hz tone at {:.1}% full scale to {} as VBAN stream '{}' (Ctrl+C to stop).",
        options.frequency_hz,
        options.amplitude * 100.0,
        options.target,
        options.stream_name
    );
    match options.mode {
        Mode::Channel(channel) => println!("Active channel: {channel}"),
        Mode::Sweep => println!("Sweeping channels 0..{}.", CHANNEL_COUNT - 1),
    }

    while frames_sent < options.duration_frames {
        fill_packet_samples(&options, frames_sent, &mut samples);
        let packet = build_packet(&options.stream_name, frame_number, &samples)?;
        debug_assert!(packet.len() <= MAX_VBAN_PACKET_SIZE);
        let sent = socket.send_to(&packet, options.target)?;
        if sent != VBAN_HEADER_SIZE + samples.len() * 2 {
            return Err(format!("sent {sent} bytes, expected {} bytes", packet.len()).into());
        }

        frame_number = next_frame_number(frame_number);
        frames_sent += FRAMES_PER_PACKET as u64;
        next_deadline += packet_interval;
        sleep_until(next_deadline);
    }

    println!("Finished sending test tone.");
    Ok(())
}

fn parse_args() -> Result<Options, Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        print_help();
        std::process::exit(0);
    }

    let mut target_text = DEFAULT_TARGET.to_owned();
    let mut stream_name = DEFAULT_STREAM_NAME.to_owned();
    let mut channel = 0_usize;
    let mut sweep = false;
    let mut frequency_hz = DEFAULT_FREQUENCY_HZ;
    let mut amplitude = DEFAULT_AMPLITUDE;
    let mut duration_seconds = DEFAULT_DURATION_SECONDS;
    let mut seconds_per_channel = DEFAULT_SECONDS_PER_CHANNEL;

    let mut index = 0;
    while index < args.len() {
        let flag = args[index].as_str();
        let value = args
            .get(index + 1)
            .ok_or_else(|| format!("missing value for {flag}"))?;

        match flag {
            "--target" => target_text = value.clone(),
            "--stream" => stream_name = value.clone(),
            "--channel" => channel = value.parse()?,
            "--mode" => match value.as_str() {
                "channel" => sweep = false,
                "sweep" => sweep = true,
                _ => return Err("--mode must be 'channel' or 'sweep'".into()),
            },
            "--tone-hz" => frequency_hz = value.parse()?,
            "--amplitude" => amplitude = value.parse()?,
            "--duration-seconds" => duration_seconds = value.parse()?,
            "--seconds-per-channel" => seconds_per_channel = value.parse()?,
            _ => return Err(format!("unknown option: {flag}").into()),
        }
        index += 2;
    }

    validate_amplitude(amplitude)?;
    if !frequency_hz.is_finite() || !(0.0..(SAMPLE_RATE as f64 / 2.0)).contains(&frequency_hz) {
        return Err("--tone-hz must be finite and between 0 and 24000".into());
    }
    if channel >= CHANNEL_COUNT {
        return Err(format!("--channel must be between 0 and {}", CHANNEL_COUNT - 1).into());
    }

    validate_stream_name(&stream_name)?;
    let target = target_text
        .to_socket_addrs()?
        .next()
        .ok_or_else(|| format!("could not resolve target: {target_text}"))?;

    let duration_frames = if sweep {
        frames_for_seconds(seconds_per_channel)?
            .checked_mul(CHANNEL_COUNT as u64)
            .ok_or("sweep duration is too long")?
    } else {
        frames_for_seconds(duration_seconds)?
    };

    Ok(Options {
        target,
        stream_name,
        mode: if sweep {
            Mode::Sweep
        } else {
            Mode::Channel(channel)
        },
        frequency_hz,
        amplitude,
        duration_frames,
    })
}

fn validate_stream_name(stream_name: &str) -> Result<(), Box<dyn Error>> {
    let bytes = stream_name.as_bytes();
    if bytes.is_empty() || bytes.len() > 16 || !bytes.is_ascii() || bytes.contains(&0) {
        return Err("stream name must be 1-16 ASCII bytes without NUL".into());
    }
    Ok(())
}

fn validate_amplitude(amplitude: f64) -> Result<(), Box<dyn Error>> {
    if !amplitude.is_finite() || !(0.0..=MAX_AMPLITUDE).contains(&amplitude) {
        return Err(format!("--amplitude must be between 0 and {MAX_AMPLITUDE}").into());
    }
    Ok(())
}

fn frames_for_seconds(seconds: f64) -> Result<u64, Box<dyn Error>> {
    if !seconds.is_finite() || seconds <= 0.0 {
        return Err("durations must be positive finite numbers".into());
    }
    let raw_frames = seconds * SAMPLE_RATE as f64;
    if !raw_frames.is_finite() || raw_frames > u64::MAX as f64 {
        return Err("duration is too large".into());
    }
    let frames = raw_frames.round() as u64;
    let packet_frames = FRAMES_PER_PACKET as u64;
    let rounded = frames
        .checked_add(packet_frames - 1)
        .and_then(|frames| frames.checked_div(packet_frames))
        .and_then(|packets| packets.checked_mul(packet_frames))
        .ok_or("duration is too large")?;
    if rounded == 0 {
        return Err("duration is too short".into());
    }
    Ok(rounded)
}

fn fill_packet_samples(options: &Options, first_frame: u64, output: &mut [i16]) {
    let fade_frames = (SAMPLE_RATE as f64 * FADE_SECONDS) as u64;
    let sweep_channel_frames = match options.mode {
        Mode::Sweep => options.duration_frames / CHANNEL_COUNT as u64,
        Mode::Channel(_) => options.duration_frames,
    };

    for frame_offset in 0..FRAMES_PER_PACKET {
        let frame = first_frame + frame_offset as u64;
        let (active_channel, local_frame, segment_frames) = match options.mode {
            Mode::Channel(channel) => (channel, frame, options.duration_frames),
            Mode::Sweep => {
                let channel = (frame / sweep_channel_frames).min(CHANNEL_COUNT as u64 - 1);
                (
                    channel as usize,
                    frame % sweep_channel_frames,
                    sweep_channel_frames,
                )
            }
        };
        let fade_in = (local_frame as f64 / fade_frames as f64).min(1.0);
        let fade_out = ((segment_frames - local_frame) as f64 / fade_frames as f64).min(1.0);
        let envelope = fade_in.min(fade_out).max(0.0);
        let phase =
            std::f64::consts::TAU * options.frequency_hz * frame as f64 / SAMPLE_RATE as f64;
        let value = (phase.sin() * options.amplitude * envelope * i16::MAX as f64).round() as i16;

        for channel in 0..CHANNEL_COUNT {
            output[frame_offset * CHANNEL_COUNT + channel] =
                if channel == active_channel { value } else { 0 };
        }
    }
}

fn sleep_until(deadline: Instant) {
    loop {
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        let remaining = deadline - now;
        if remaining > Duration::from_micros(100) {
            thread::sleep(remaining - Duration::from_micros(50));
        } else {
            std::hint::spin_loop();
        }
    }
}

fn print_help() {
    println!(
        "VBAN 44-channel tone sender\n\
         \n\
         Usage:\n\
           vban-test-sender [OPTIONS]\n\
         \n\
         Options:\n\
           --target HOST:PORT          Destination (default {DEFAULT_TARGET})\n\
           --stream NAME               VBAN stream name (default {DEFAULT_STREAM_NAME})\n\
           --mode channel|sweep        Test one channel or sweep all 44 (default channel)\n\
           --channel N                 Channel 0..43 in channel mode (default 0)\n\
           --tone-hz HZ                Tone frequency (default {DEFAULT_FREQUENCY_HZ})\n\
           --amplitude VALUE           Peak 0.0..{MAX_AMPLITUDE} of full scale (default {DEFAULT_AMPLITUDE})\n\
           --duration-seconds SECONDS  Channel mode duration (default {DEFAULT_DURATION_SECONDS})\n\
           --seconds-per-channel SEC   Sweep dwell time (default {DEFAULT_SECONDS_PER_CHANNEL})\n\
           -h, --help                  Show this help"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_round_up_to_whole_packets() {
        assert_eq!(
            frames_for_seconds(0.0001).unwrap(),
            FRAMES_PER_PACKET as u64
        );
        assert_eq!(frames_for_seconds(1.0).unwrap(), SAMPLE_RATE as u64);
    }

    #[test]
    fn amplitude_is_capped_at_a_conservative_level() {
        assert!(validate_amplitude(0.11).is_err());
        assert!(validate_amplitude(0.1).is_ok());
        assert!(validate_amplitude(f64::NAN).is_err());
    }

    #[test]
    fn channel_mode_only_emits_on_the_selected_channel() {
        let options = Options {
            target: "127.0.0.1:6980".parse().unwrap(),
            stream_name: DEFAULT_STREAM_NAME.to_owned(),
            mode: Mode::Channel(7),
            frequency_hz: 1_000.0,
            amplitude: 0.1,
            duration_frames: SAMPLE_RATE as u64,
        };
        let mut samples = vec![0_i16; FRAMES_PER_PACKET * CHANNEL_COUNT];

        fill_packet_samples(&options, 1_000, &mut samples);

        assert!(samples
            .chunks_exact(CHANNEL_COUNT)
            .any(|frame| frame[7] != 0));
        assert!(samples
            .chunks_exact(CHANNEL_COUNT)
            .flat_map(|frame| frame.iter().enumerate())
            .all(|(channel, sample)| channel == 7 || *sample == 0));
    }
}
