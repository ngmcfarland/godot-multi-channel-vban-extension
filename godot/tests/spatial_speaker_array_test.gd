extends SceneTree


func _initialize() -> void:
	call_deferred("_run")


func _run() -> void:
	var speaker_array := SpatialSpeakerArray.new()
	root.add_child(speaker_array)
	await process_frame

	if not _check(
		ClassDB.class_exists("VbanSpatialMixer")
		and speaker_array.speakers.size() == SpatialSpeakerArray.SPEAKER_COUNT,
		"Expected the GDExtension and all 43 speaker positions to load."
	):
		return
	var nearest_position: Vector3 = speaker_array.speakers[0]["position"]
	var gains := speaker_array.calculate_gains(nearest_position)

	var active_channels := 0
	for channel in range(SpatialSpeakerArray.SPEAKER_COUNT):
		if gains[channel] > 0.0:
			active_channels += 1
	if not _check(
		gains.size() == SpatialSpeakerArray.OUTPUT_CHANNEL_COUNT
		and gains[0] > 0.99
		and gains[43] == 0.0
		and active_channels <= speaker_array.neighbor_count,
		"Panner output failed the nearest-speaker, neighbor, or subwoofer-channel checks."
	):
		return

	var emitter := SpatialAudioEmitter.new()
	var wav := AudioStreamWAV.new()
	wav.format = AudioStreamWAV.FORMAT_16_BITS
	wav.mix_rate = 24_000
	wav.stereo = true
	wav.data = PackedByteArray([255, 127, 255, 127, 0, 0, 0, 0])
	var decoded := emitter._decode_wav(wav)
	var wav_valid := (
		decoded.size() == 4
		and decoded[0] > 0.99
		and decoded[1] > 0.49
		and decoded[1] < 0.51
		and is_zero_approx(decoded[2])
	)

	speaker_array.queue_free()
	emitter.free()
	await process_frame
	if not _check(wav_valid, "WAV downmix/resampling produced unexpected mono samples."):
		return
	print("Spatial speaker array tests passed.")
	quit()


func _check(condition: bool, message: String) -> bool:
	if condition:
		return true
	push_error(message)
	quit(1)
	return false
