class_name SpatialAudioRig
extends Node3D

@export var target_ip := "192.168.10.248"
@export_range(1, 65535, 1) var target_port := 6980
@export var stream_name := "SPATIAL44"
@export var sample_rate := 48_000
@export_range(0.0, 2.0, 0.01) var master_gain := 1.0
@export_range(0.01, 0.25, 0.01) var update_interval := 0.03
@export_range(0.001, 0.1, 0.001) var position_epsilon := 0.01

var mixer: Node
var _sources: Dictionary = {}
var _elapsed := 0.0
var _status_elapsed := 0.0
var _next_emitter_id := 1

@onready var speaker_array: SpatialSpeakerArray = $SpeakerArray
@onready var status_label: Label = $CanvasLayer/Status


func _ready() -> void:
	if speaker_array.speakers.size() != SpatialSpeakerArray.SPEAKER_COUNT:
		_set_status("Speaker layout failed to load; check the Godot output.")
		return
	var mixer_object: Object = ClassDB.instantiate("VbanSpatialMixer")
	if not mixer_object is Node:
		_set_status("VBAN extension class is unavailable; check the GDExtension library.")
		return
	mixer = mixer_object as Node
	mixer.name = "VbanSpatialMixer"
	add_child(mixer)

	if not bool(mixer.call("start_stream", target_ip, target_port, stream_name, sample_rate)):
		_set_status("VBAN start failed: " + str(mixer.call("last_error")))
		return
	if not bool(mixer.call("set_master_gain", master_gain)):
		_set_status("Master gain setup failed: " + str(mixer.call("last_error")))
		mixer.call("stop_stream")
		return

	var subwoofer: Dictionary = speaker_array.subwoofer_config
	if not bool(mixer.call("set_subwoofer_crossover", float(subwoofer["crossover_hz"]))):
		_set_status("Subwoofer crossover setup failed: " + str(mixer.call("last_error")))
		mixer.call("stop_stream")
		return
	if not bool(mixer.call("set_subwoofer_gain", float(subwoofer["send_gain"]))):
		_set_status("Subwoofer send setup failed: " + str(mixer.call("last_error")))
		mixer.call("stop_stream")
		return

	for node in get_tree().get_nodes_in_group("spatial_audio_sources"):
		if node is SpatialAudioEmitter:
			register_emitter(node)
	set_physics_process(true)
	set_process(true)


func _exit_tree() -> void:
	if is_instance_valid(mixer):
		mixer.call("stop_stream")


func register_emitter(source: SpatialAudioEmitter) -> bool:
	if not is_instance_valid(source) or source.pcm_f32.is_empty():
		push_error("Spatial audio emitters need a non-empty mono PCM buffer.")
		return false

	var emitter_id := source.emitter_id
	if emitter_id < 0:
		while _sources.has(_next_emitter_id):
			_next_emitter_id += 1
		emitter_id = _next_emitter_id
		_next_emitter_id += 1
		source.emitter_id = emitter_id
	if _sources.has(emitter_id):
		push_error("Spatial audio emitter ID %d is already registered." % emitter_id)
		return false
	if not bool(mixer.call("play_buffer", emitter_id, source.pcm_f32, source.loop_audio)):
		return false

	_sources[emitter_id] = {
		"source": weakref(source),
		"last_position": Vector3.INF,
	}
	_update_emitter_gain(emitter_id, source, true)
	return true


func unregister_emitter(emitter_id: int) -> void:
	if not _sources.erase(emitter_id):
		return
	mixer.call("stop_emitter", emitter_id)


func _physics_process(delta: float) -> void:
	_elapsed += delta
	if _elapsed < update_interval:
		return
	_elapsed = 0.0

	for emitter_id in _sources.keys():
		var source_ref: WeakRef = _sources[emitter_id]["source"]
		var source: Object = source_ref.get_ref()
		if source == null or not is_instance_valid(source):
			mixer.call("stop_emitter", emitter_id)
			_sources.erase(emitter_id)
			continue
		_update_emitter_gain(emitter_id, source as SpatialAudioEmitter)


func _process(delta: float) -> void:
	_status_elapsed += delta
	if _status_elapsed < 0.25:
		return
	_status_elapsed = 0.0

	var peaks: PackedFloat32Array = mixer.call("channel_peak_levels")
	var max_peak := 0.0
	var max_channel := 0
	for channel in range(peaks.size()):
		if peaks[channel] > max_peak:
			max_peak = peaks[channel]
			max_channel = channel
	_set_status(
		"VBAN %s:%d  |  %s  |  %d Hz\nVoices: %d  |  Peak ch %02d: %.3f"
		% [
			target_ip,
			target_port,
			stream_name,
			sample_rate,
			mixer.call("active_voice_count"),
			max_channel,
			max_peak
		]
	)


func _update_emitter_gain(
	emitter_id: int,
	source: SpatialAudioEmitter,
	force_update: bool = false
) -> void:
	var room_position := speaker_array.to_local(source.global_position)
	var source_state: Dictionary = _sources[emitter_id]
	var last_position: Vector3 = source_state["last_position"]
	if (
		not force_update
		and room_position.distance_squared_to(last_position)
		< position_epsilon * position_epsilon
	):
		return

	var gains := speaker_array.calculate_gains(room_position)
	if bool(mixer.call("set_emitter_gains", emitter_id, gains)):
		source_state["last_position"] = room_position
		speaker_array.update_debug(room_position, gains)


func _set_status(message: String) -> void:
	status_label.text = message
