class_name SpatialSpeakerArray
extends Node3D

const SPEAKER_COUNT := 43
const OUTPUT_CHANNEL_COUNT := 44

@export_file("*.json") var layout_path := "res://data/room_34_1_9.json"
@export_range(1, SPEAKER_COUNT, 1) var neighbor_count := 3
@export_range(1.0, 8.0, 0.1) var distance_weight_power := 4.0
@export_range(0.0, 1.0, 0.001) var minimum_distance := 0.1
@export_range(0.0, 1.0, 0.001) var distance_attenuation := 0.04
@export_range(1.0, 4.0, 0.1) var distance_attenuation_power := 2.0
@export_range(0.0, 2.0, 0.01) var master_trim := 1.0
@export var debug_enabled := false

var speakers: Array[Dictionary] = []
var subwoofer_config: Dictionary = {}
var _debug_mesh: ImmediateMesh
var _debug_instance: MeshInstance3D
var _debug_material: StandardMaterial3D


func _ready() -> void:
	if not load_layout():
		set_process(false)
		return
	if debug_enabled:
		_setup_debug_draw()


func load_layout() -> bool:
	speakers.clear()
	subwoofer_config.clear()
	var data := _read_layout_data()
	if data.is_empty():
		return false

	var parsed_speakers := _parse_speakers(data.get("speakers"))
	var parsed_subwoofer := _parse_subwoofer(data.get("subwoofer"))
	if parsed_speakers.size() != SPEAKER_COUNT or parsed_subwoofer.is_empty():
		return false

	speakers = parsed_speakers
	speakers.sort_custom(_channel_less)
	subwoofer_config = parsed_subwoofer
	return true


func _read_layout_data() -> Dictionary:
	var file := FileAccess.open(layout_path, FileAccess.READ)
	if file == null:
		push_error("Cannot open speaker layout '%s': %s" % [layout_path, FileAccess.get_open_error()])
		return {}

	var parser := JSON.new()
	var parse_error := parser.parse(file.get_as_text())
	if parse_error != OK:
		push_error(
			"Cannot parse speaker layout '%s' at line %d: %s"
			% [layout_path, parser.get_error_line(), parser.get_error_message()]
		)
		return {}

	var data: Variant = parser.data
	if typeof(data) != TYPE_DICTIONARY:
		push_error("Speaker layout root must be a JSON object.")
		return {}
	return data


func _parse_speakers(raw_speakers: Variant) -> Array[Dictionary]:
	var parsed_speakers: Array[Dictionary] = []
	if typeof(raw_speakers) != TYPE_ARRAY or raw_speakers.size() != SPEAKER_COUNT:
		push_error("Speaker layout must contain exactly %d speaker entries." % SPEAKER_COUNT)
		return parsed_speakers

	var used_channels: Dictionary = {}
	for raw_speaker in raw_speakers:
		var speaker := _parse_speaker(raw_speaker)
		if speaker.is_empty():
			parsed_speakers.clear()
			return parsed_speakers
		var channel: int = speaker["channel"]
		if used_channels.has(channel):
			push_error("Speaker channel indices must be unique values from 0 to 42.")
			parsed_speakers.clear()
			return parsed_speakers
		used_channels[channel] = true
		parsed_speakers.append(speaker)
	return parsed_speakers


func _parse_speaker(raw_speaker: Variant) -> Dictionary:
	if typeof(raw_speaker) != TYPE_DICTIONARY:
		push_error("Each speaker entry must be a JSON object.")
		return {}
	if not raw_speaker.has("channel") or not raw_speaker.has("position"):
		push_error("Each speaker entry must define a channel and position.")
		return {}

	var channel: int = int(raw_speaker["channel"])
	var raw_position: Variant = raw_speaker["position"]
	if channel < 0 or channel >= SPEAKER_COUNT:
		push_error("Speaker channel indices must be unique values from 0 to 42.")
		return {}
	if not _valid_position(raw_position):
		return {}

	return {
		"channel": channel,
		"id": str(raw_speaker.get("id", "speaker_%02d" % channel)),
		"position": Vector3(
			float(raw_position[0]),
			float(raw_position[1]),
			float(raw_position[2])
		)
	}


func _valid_position(raw_position: Variant) -> bool:
	if typeof(raw_position) != TYPE_ARRAY or raw_position.size() != 3:
		push_error("Speaker positions must be three-element [x, y, z] arrays.")
		return false
	for component in raw_position:
		if typeof(component) != TYPE_INT and typeof(component) != TYPE_FLOAT:
			push_error("Speaker position components must be finite numbers.")
			return false
		if not is_finite(float(component)):
			push_error("Speaker position components must be finite numbers.")
			return false
	return true


func _parse_subwoofer(raw_subwoofer: Variant) -> Dictionary:
	if typeof(raw_subwoofer) != TYPE_DICTIONARY:
		push_error("Speaker layout must define subwoofer settings.")
		return {}
	if int(raw_subwoofer.get("channel", -1)) != 43:
		push_error("Subwoofer output must use channel 43.")
		return {}
	var crossover_hz := float(raw_subwoofer.get("crossover_hz", 0.0))
	var send_gain := float(raw_subwoofer.get("send_gain", -1.0))
	if int(raw_subwoofer.get("filter_order", 0)) != 2:
		push_error("The current subwoofer filter supports a 2nd-order low-pass only.")
		return {}
	if not bool(raw_subwoofer.get("keep_main_channels_full_range", false)):
		push_error("The current subwoofer routing keeps the main speaker channels full-range.")
		return {}
	if (
		not is_finite(crossover_hz)
		or crossover_hz <= 0.0
		or crossover_hz >= 24_000.0
		or not is_finite(send_gain)
		or send_gain < 0.0
	):
		push_error("Subwoofer crossover and send gain must be finite and non-negative.")
		return {}
	return raw_subwoofer


func calculate_gains(room_local_source_position: Vector3) -> PackedFloat32Array:
	var gains := PackedFloat32Array()
	gains.resize(OUTPUT_CHANNEL_COUNT)
	gains.fill(0.0)
	if speakers.size() != SPEAKER_COUNT:
		push_error("Cannot calculate spatial gains before a valid room layout is loaded.")
		return gains

	var candidates: Array[Dictionary] = []
	for speaker in speakers:
		var distance := room_local_source_position.distance_to(speaker["position"])
		candidates.append({
			"channel": speaker["channel"],
			"distance": distance
		})
	candidates.sort_custom(_distance_less)

	var selected_count := mini(neighbor_count, candidates.size())
	var raw_weights: Array[float] = []
	var weight_sum := 0.0
	for index in range(selected_count):
		var distance: float = candidates[index]["distance"]
		var safe_distance := maxf(distance, maxf(minimum_distance, 0.001))
		var weight := 1.0 / pow(safe_distance, distance_weight_power)
		raw_weights.append(weight)
		weight_sum += weight

	if weight_sum <= 0.0:
		return gains

	var nearest_distance: float = candidates[0]["distance"]
	var attenuation := 1.0 / (
		1.0 + distance_attenuation * pow(nearest_distance, distance_attenuation_power)
	)
	for index in range(selected_count):
		var channel: int = candidates[index]["channel"]
		gains[channel] = (
			raw_weights[index] / weight_sum * attenuation * master_trim
		)

	return gains


func update_debug(room_local_source_position: Vector3, gains: PackedFloat32Array) -> void:
	if not debug_enabled or _debug_mesh == null:
		return
	_debug_mesh.clear_surfaces()
	_debug_mesh.surface_begin(Mesh.PRIMITIVE_LINES, _debug_material)
	for speaker in speakers:
		var channel: int = speaker["channel"]
		var point: Vector3 = speaker["position"]
		var gain := clampf(gains[channel], 0.0, 1.0)
		_debug_mesh.surface_set_color(Color(1.0 - gain, gain, 0.1, 1.0))
		_add_debug_line(point + Vector3(-0.08, 0.0, 0.0), point + Vector3(0.08, 0.0, 0.0))
		_add_debug_line(point + Vector3(0.0, -0.08, 0.0), point + Vector3(0.0, 0.08, 0.0))
		_add_debug_line(point + Vector3(0.0, 0.0, -0.08), point + Vector3(0.0, 0.0, 0.08))
		if gain > 0.001:
			_add_debug_line(room_local_source_position, point)
	_debug_mesh.surface_end()


func _setup_debug_draw() -> void:
	_debug_mesh = ImmediateMesh.new()
	_debug_material = StandardMaterial3D.new()
	_debug_material.shading_mode = BaseMaterial3D.SHADING_MODE_UNSHADED
	_debug_material.vertex_color_use_as_albedo = true
	_debug_instance = MeshInstance3D.new()
	_debug_instance.mesh = _debug_mesh
	_debug_instance.cast_shadow = GeometryInstance3D.SHADOW_CASTING_SETTING_OFF
	add_child(_debug_instance)


func _add_debug_line(from: Vector3, to: Vector3) -> void:
	_debug_mesh.surface_add_vertex(from)
	_debug_mesh.surface_add_vertex(to)


func _channel_less(a: Dictionary, b: Dictionary) -> bool:
	return int(a["channel"]) < int(b["channel"])


func _distance_less(a: Dictionary, b: Dictionary) -> bool:
	var distance_a: float = a["distance"]
	var distance_b: float = b["distance"]
	if is_equal_approx(distance_a, distance_b):
		return int(a["channel"]) < int(b["channel"])
	return distance_a < distance_b
