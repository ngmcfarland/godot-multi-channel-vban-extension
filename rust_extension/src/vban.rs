use std::fmt;

pub const CHANNEL_COUNT: usize = 44;
pub const SAMPLE_RATE: u32 = 48_000;
pub const FRAMES_PER_PACKET: usize = 16;
pub const VBAN_HEADER_SIZE: usize = 28;
pub const MAX_VBAN_PACKET_SIZE: usize = 1_464;

const SAMPLE_RATE_CODE_48_KHZ: u8 = 3;
const PCM_INT16_FORMAT: u8 = 0x01;
const STREAM_NAME_SIZE: usize = 16;

#[derive(Debug, PartialEq, Eq)]
pub enum PacketError {
    InvalidStreamName,
    InvalidSampleCount { expected: usize, actual: usize },
    PacketTooLarge { actual: usize, maximum: usize },
}

impl fmt::Display for PacketError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidStreamName => {
                write!(
                    formatter,
                    "stream name must be 1-16 ASCII bytes without NUL"
                )
            }
            Self::InvalidSampleCount { expected, actual } => write!(
                formatter,
                "expected {expected} interleaved samples, received {actual}"
            ),
            Self::PacketTooLarge { actual, maximum } => {
                write!(
                    formatter,
                    "VBAN packet is {actual} bytes; maximum is {maximum}"
                )
            }
        }
    }
}

impl std::error::Error for PacketError {}

pub fn build_packet(
    stream_name: &str,
    frame_number: u32,
    interleaved_samples: &[i16],
) -> Result<Vec<u8>, PacketError> {
    let name = stream_name.as_bytes();
    if name.is_empty() || name.len() > STREAM_NAME_SIZE || !name.is_ascii() || name.contains(&0) {
        return Err(PacketError::InvalidStreamName);
    }

    let expected_samples = FRAMES_PER_PACKET * CHANNEL_COUNT;
    if interleaved_samples.len() != expected_samples {
        return Err(PacketError::InvalidSampleCount {
            expected: expected_samples,
            actual: interleaved_samples.len(),
        });
    }

    let mut packet = Vec::with_capacity(VBAN_HEADER_SIZE + expected_samples * 2);
    packet.extend_from_slice(b"VBAN");
    packet.push(SAMPLE_RATE_CODE_48_KHZ);
    packet.push(FRAMES_PER_PACKET as u8 - 1);
    packet.push(CHANNEL_COUNT as u8 - 1);
    packet.push(PCM_INT16_FORMAT);
    packet.extend_from_slice(name);
    packet.resize(4 + 4 + STREAM_NAME_SIZE, 0);
    packet.extend_from_slice(&frame_number.to_le_bytes());

    for sample in interleaved_samples {
        packet.extend_from_slice(&sample.to_le_bytes());
    }

    if packet.len() > MAX_VBAN_PACKET_SIZE {
        return Err(PacketError::PacketTooLarge {
            actual: packet.len(),
            maximum: MAX_VBAN_PACKET_SIZE,
        });
    }

    Ok(packet)
}

pub fn next_frame_number(frame_number: u32) -> u32 {
    frame_number.wrapping_add(1)
}
