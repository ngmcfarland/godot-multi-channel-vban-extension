use vban_spatial_mixer::vban::{
    build_packet, next_frame_number, PacketError, CHANNEL_COUNT, FRAMES_PER_PACKET,
    MAX_VBAN_PACKET_SIZE, VBAN_HEADER_SIZE,
};

#[test]
fn encodes_vban_header_and_interleaved_pcm_samples() {
    let mut samples = vec![0_i16; FRAMES_PER_PACKET * CHANNEL_COUNT];
    samples[0] = 0x1234;
    samples[CHANNEL_COUNT] = -2;

    let packet = build_packet("SPATIAL44", 0x7856_3412, &samples).unwrap();

    assert_eq!(&packet[0..4], b"VBAN");
    assert_eq!(packet[4], 3, "48 kHz sample-rate code");
    assert_eq!(packet[5], FRAMES_PER_PACKET as u8 - 1);
    assert_eq!(packet[6], CHANNEL_COUNT as u8 - 1);
    assert_eq!(packet[7], 0x01, "signed 16-bit PCM format");
    assert_eq!(&packet[8..17], b"SPATIAL44");
    assert!(packet[17..24].iter().all(|byte| *byte == 0));
    assert_eq!(&packet[24..28], &0x7856_3412_u32.to_le_bytes());
    assert_eq!(
        &packet[VBAN_HEADER_SIZE..VBAN_HEADER_SIZE + 2],
        &0x1234_i16.to_le_bytes()
    );
    assert_eq!(
        &packet[VBAN_HEADER_SIZE + CHANNEL_COUNT * 2..VBAN_HEADER_SIZE + CHANNEL_COUNT * 2 + 2],
        &(-2_i16).to_le_bytes()
    );
    assert_eq!(packet.len(), 1_436);
    assert!(packet.len() <= MAX_VBAN_PACKET_SIZE);
}

#[test]
fn rejects_invalid_channel_payload_size() {
    let error = build_packet("SPATIAL44", 0, &[0; 1]).unwrap_err();
    assert_eq!(
        error,
        PacketError::InvalidSampleCount {
            expected: FRAMES_PER_PACKET * CHANNEL_COUNT,
            actual: 1
        }
    );
}

#[test]
fn rejects_stream_names_that_do_not_fit_the_vban_header() {
    assert_eq!(
        build_packet("A-STREAM-NAME-TOO-LONG", 0, &[0; 16 * 44]).unwrap_err(),
        PacketError::InvalidStreamName
    );
    assert_eq!(
        build_packet("bad\0name", 0, &[0; 16 * 44]).unwrap_err(),
        PacketError::InvalidStreamName
    );
}

#[test]
fn wraps_the_vban_frame_counter() {
    assert_eq!(next_frame_number(u32::MAX), 0);
    assert_eq!(next_frame_number(41), 42);
}
