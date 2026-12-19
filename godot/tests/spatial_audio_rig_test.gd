extends SceneTree


func _initialize() -> void:
	call_deferred("_run")


func _run() -> void:
	var receiver := PacketPeerUDP.new()
	var receiver_ready := receiver.bind(6980, "127.0.0.1") == OK
	var test_scene: PackedScene = load("res://scenes/spatial_audio_test.tscn")
	if not _check(
		receiver_ready and test_scene != null,
		"Could not bind the loopback receiver or load the spatial audio scene."
	):
		receiver.close()
		return
	var rig: SpatialAudioRig = test_scene.instantiate()
	rig.target_ip = "127.0.0.1"
	root.add_child(rig)
	await create_timer(0.1).timeout

	var mixer: Node = rig.get_node("VbanSpatialMixer")
	var active_voice_count: int = mixer.call("active_voice_count")
	var peaks: PackedFloat32Array = mixer.call("channel_peak_levels")
	var has_packet := receiver.get_available_packet_count() > 0
	var packet := receiver.get_packet() if has_packet else PackedByteArray()

	rig.queue_free()
	await process_frame
	receiver.close()

	var packet_valid := (
		packet.size() == 1436
		and packet.slice(0, 4).get_string_from_ascii() == "VBAN"
		and packet[5] == 15
		and packet[6] == 43
	)
	if not _check(
		active_voice_count == 1
		and peaks.size() == 44
		and peaks[43] > 0.0
		and packet_valid,
		"Audio playback, subwoofer peaks, or the 44-channel VBAN packet check failed."
	):
		return
	print("Spatial audio rig test passed.")
	quit()


func _check(condition: bool, message: String) -> bool:
	if condition:
		return true
	push_error(message)
	quit(1)
	return false
