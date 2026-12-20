class_name SpatialAudioEmitter
extends Node3D

const SAMPLE_RATE := 48_000

@export var emitter_id := -1
@export var pcm_f32 := PackedFloat32Array()
@export var audio_stream: AudioStreamWAV
@export var loop_audio := true
@export var generate_test_tone := true
@export_range(20.0, 2000.0, 1.0) var test_tone_hz := 80.0
@export_range(0.0, 0.1, 0.001) var test_tone_amplitude := 0.02
@export_range(0.1, 30.0, 0.1) var test_tone_seconds := 2.0
@export var animate_test_source := false
@export_range(0.5, 10.0, 0.1) var orbit_period_seconds := 6.0
@export_range(0.1, 3.0, 0.1) var orbit_radius := 2.0

var _starting_position := Vector3.ZERO
var _orbit_elapsed := 0.0


func _ready() -> void:
	_starting_position = position
	add_to_group("spatial_audio_sources")
	if audio_stream != null:
		var decoded := _decode_wav(audio_stream)
		if decoded.is_empty():
			set_process(false)
			return
		pcm_f32 = decoded
	elif generate_test_tone and pcm_f32.is_empty():
		pcm_f32 = _make_test_tone()


func _process(delta: float) -> void:
	if not animate_test_source:
		return
	_orbit_elapsed += delta
	var angle := TAU * _orbit_elapsed / orbit_period_seconds
	position = _starting_position + Vector3(cos(angle), 0.0, sin(angle)) * orbit_radius


func _make_test_tone() -> PackedFloat32Array:
	var sample_count := int(SAMPLE_RATE * test_tone_seconds)
	var samples := PackedFloat32Array()
	samples.resize(sample_count)
	for frame in range(sample_count):
		samples[frame] = (
			sin(TAU * test_tone_hz * frame / SAMPLE_RATE) * test_tone_amplitude
		)
	return samples


func _decode_wav(stream: AudioStreamWAV) -> PackedFloat32Array:
	if (
		stream.format != AudioStreamWAV.FORMAT_8_BITS
		and stream.format != AudioStreamWAV.FORMAT_16_BITS
	):
		push_error("Audio emitter '%s' supports uncompressed 8-bit or 16-bit WAV assets." % name)
		push_error("WAV Format Detected: '%s'" % stream.format)
		return PackedFloat32Array()
	if stream.mix_rate <= 0:
		push_error("Audio emitter '%s' has an invalid WAV sample rate." % name)
		return PackedFloat32Array()

	var bytes := stream.data
	var channel_count := 2 if stream.stereo else 1
	var bytes_per_sample := 1 if stream.format == AudioStreamWAV.FORMAT_8_BITS else 2
	var bytes_per_frame := channel_count * bytes_per_sample
	if bytes.is_empty() or bytes.size() % bytes_per_frame != 0:
		push_error("Audio emitter '%s' has an invalid WAV data buffer." % name)
		return PackedFloat32Array()

	var input_frames := bytes.size() / bytes_per_frame
	var output_frames := int(round(float(input_frames) * SAMPLE_RATE / stream.mix_rate))
	if output_frames <= 0:
		push_error("Audio emitter '%s' contains no audio frames." % name)
		return PackedFloat32Array()

	var samples := PackedFloat32Array()
	samples.resize(output_frames)
	for output_frame in range(output_frames):
		var source_position := float(output_frame) * stream.mix_rate / SAMPLE_RATE
		var lower_frame := mini(int(source_position), input_frames - 1)
		var upper_frame := mini(lower_frame + 1, input_frames - 1)
		var blend := source_position - lower_frame
		var lower_sample := _mono_wav_frame(bytes, lower_frame, channel_count, bytes_per_sample)
		var upper_sample := _mono_wav_frame(bytes, upper_frame, channel_count, bytes_per_sample)
		samples[output_frame] = lerpf(lower_sample, upper_sample, blend)
	return samples


func _mono_wav_frame(
	bytes: PackedByteArray,
	frame: int,
	channel_count: int,
	bytes_per_sample: int
) -> float:
	var left_offset := frame * channel_count * bytes_per_sample
	var left := _wav_sample(bytes, left_offset, bytes_per_sample)
	if channel_count == 1:
		return left
	var right := _wav_sample(bytes, left_offset + bytes_per_sample, bytes_per_sample)
	return (left + right) * 0.5


func _wav_sample(bytes: PackedByteArray, offset: int, bytes_per_sample: int) -> float:
	if bytes_per_sample == 1:
		return (float(bytes[offset]) - 128.0) / 128.0
	var value := int(bytes[offset]) | (int(bytes[offset + 1]) << 8)
	if value >= 32768:
		value -= 65536
	return float(value) / 32768.0
