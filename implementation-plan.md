# Implementation Plan: Godot 4.3 + Rust (`godot-rust` 0.2.4) 34.1.9 Spatial Audio over VBAN

## Overview
Build a 3D spatial audio pipeline in **Godot 4** using **Rust (`godot-rust`)** for a **34.1.9** speaker layout:
- **34 wall speakers** (`channels 0..33`)
- **9 ceiling speakers** in a 3x3 grid (`channels 34..42`)
- **1 subwoofer (.1)** (`channel 43`)

Godot computes per-emitter gain vectors for the 43 wall/ceiling speakers from their measured positions. A Rust GDExtension mixes mono voices into those 43 full-range channels, adds a 120 Hz low-pass send of every source to channel 43, and streams 44-channel VBAN audio over UDP to the audio PC running VB-Audio Matrix Potato.

The panner favors the nearest three speakers using inverse-distance weighting (power 4 by default), with overall distance attenuation and adjustable trim. The low-frequency send is position-independent; main speaker channels remain full-range. The room data below is explicitly provisional and must be replaced with measured speaker coordinates and confirmed channel assignments.

---

## Repository Structure
.
├── implementation-plan.md
├── godot/                        # Godot 4 project
│   ├── project.godot
│   ├── data/
│   │   └── room_34_1_9.json      # 43 speaker positions + subwoofer filter config
│   ├── scenes/
│   │   └── spatial_audio_test.tscn
│   └── scripts/
│       ├── spatial_speaker_array.gd  # Nearest-speaker panner & debug draw
│       ├── spatial_audio_emitter.gd  # WAV/PCM source and test tone
│       └── spatial_audio_rig.gd      # Connects moving emitters to the mixer
└── rust_extension/               # Rust GDExtension crate (cdylib)
    ├── Cargo.toml
    ├── src/
    │   ├── bridge.rs             # Godot node and worker-thread UDP sender
    │   ├── lib.rs
    │   ├── mixer.rs              # 44-channel mixer, gain ramps, subwoofer low-pass
    │   └── vban.rs               # VBAN packetizer
    └── tests/
        └── vban_packet_tests.rs

---

## Milestone 1: Rust GDExtension & VBAN Test Harness
**Goal:** Scaffold the `godot-rust` dynamic library, verify Godot loads it cleanly, and validate 44-channel VBAN UDP packet framing with `cargo test` and a quick test sender.

### Tasks
1. Create the Rust `cdylib` and Godot `rust_extension.gdextension` manifest.
2. Implement VBAN header construction and interleaved PCM payload framing sized safely below UDP MTU. VBAN stores the 16-frame and 44-channel counts as zero-based values (`15` and `43` in the header).
3. Add unit tests in `tests/vban_packet_tests.rs` verifying header byte offsets, channel count encoding, sample rate mapping, and frame counter wrap-around.
4. Provide a CLI helper to send a test tone/sweep across channels `0..43`.

**Status:** Complete. Packet framing, CLI tone/sweep, and packet tests are implemented. The user confirmed end-to-end reception on all 44 outputs, including the subwoofer with low-frequency content.

### Copilot Prompt
> "Following Milestone 1 in `implementation-plan.md`, scaffold the Rust `cdylib`, Godot GDExtension manifest, VBAN packetizer, and packet tests. Implement the 44-channel UDP tone sender and test sweep."

---

## Milestone 2: Measured Speaker Layout & Spatial Panner (GDScript)
**Goal:** Model the actual 43 wall/ceiling speakers and calculate a 44-element output vector per source. Channel 43 is reserved for the low-frequency audio send, not a spatial point.

### Tasks
1. Create `godot/data/room_34_1_9.json` storing 43 speaker positions, channel indices, coordinate metadata, and the subwoofer configuration.
2. Use a room-local coordinate system: origin at room center on the floor, +X east, +Y up, +Z south. The placeholder room is 18'10" square, with walls at 44" and 90" and ceiling at 11'. Wall placeholders alternate between the two heights; the ceiling is a centered, evenly spaced 3x3 grid.
3. Implement `SpatialSpeakerArray` in `godot/scripts/spatial_speaker_array.gd`: choose the nearest few speakers, weight them with a steep inverse-distance power, apply configurable overall distance attenuation and master trim, and leave channel 43 at zero in the gain vector.
4. Add a debug visualization of the speaker positions and current source-to-speaker gain weights.

### Copilot Prompt
> "Following Milestone 2 in `implementation-plan.md`, create a replaceable 43-speaker room layout and implement a nearest-speaker spatial panner. Use room-local coordinates, strong configurable distance weighting, a few smoothly blended neighboring speakers, and debug visualization. Reserve output channel 43 for the subwoofer low-frequency send."

**Status:** Implemented with provisional positions, three-neighbor panning, tunable falloff/trim, debug lines, and a runtime panner test. Replace the placeholder positions and channel order when measurements are available.

---

## Milestone 3: Real-Time 44-Channel Mixer & Godot Bridge (Rust)
**Goal:** Mix multiple voices into a 44-channel buffer in Rust at 48 kHz with per-sample gain ramping and stream frames over VBAN.

### Tasks
1. Implement `src/mixer.rs`:
   - Maintain active mono voices and ramp their 43 spatial gains smoothly toward their targets (e.g., over 10 ms).
   - Low-pass every voice at a configurable crossover (initially 120 Hz) and sum it to channel 43 regardless of source position. Keep the corresponding low frequencies in the 43 spatial channels.
   - Convert/clamp the final 44-channel mix to signed 16-bit PCM only at the VBAN packet boundary.
2. Implement `src/bridge.rs` exposing `VbanSpatialMixer` (`#[derive(GodotClass)]`, `#[base(Node)]`) with GDScript-callable methods:
   - `start_stream(target_ip: GString, port: i32, stream_name: GString, sample_rate: i32)`
   - `stop_stream()`
   - `set_emitter_gains(emitter_id: i32, gains: PackedFloat32Array)`
   - `play_buffer(emitter_id: i32, pcm_f32: PackedFloat32Array, loop_audio: bool)` for mono source samples
   - `stop_emitter(emitter_id: i32)`
   - `set_master_gain(gain: f32)`
3. Pass gain updates, triggers, and stop commands to the dedicated worker via message channels. The mixer state is owned by that worker; there is no mutex shared with Godot in the packet loop. Atomic values publish voice count and channel peaks back to Godot.

### Copilot Prompt
> "Following Milestone 3 in `implementation-plan.md`, implement the Rust mixer and `godot-rust` bridge. Mix mono voices into 43 spatial channels, route a 120 Hz low-pass copy from each voice to channel 43, smooth gain updates, and send VBAN packets from a dedicated worker."

**Status:** Implemented and covered by Rust unit tests, including filtering, gain ramps, and sample mixing.

---

## Milestone 4: 3D Scene Integration & Performance Tuning
**Goal:** Connect moving 3D objects in Godot to `SpatialSpeakerArray` and the Rust VBAN mixer, and tune performance alongside the 5 NDI camera feeds.

### Tasks
1. Build the Godot scene and rig to attach emitters to moving `Node3D` objects and push 44-float gain arrays only when an emitter moves (throttled to control rate).
2. Support mono PCM and uncompressed 8-/16-bit WAV assets, plus runtime readouts for target, stream, sample rate, voice count, and peak channel.
3. Verify sample rate consistency (`48 kHz`), network headroom with the 5 NDI streams, and audio-to-visual sync on the actual audio PC.

### Copilot Prompt
> "Following Milestone 4 in `implementation-plan.md`, wire moving 3D audio emitters through `SpatialSpeakerArray` into the Rust VBAN mixer, throttle updates for stationary sources, and expose runtime stream controls and diagnostics."

**Status:** Basic scene, asset input, panning updates, runtime diagnostics, and loopback UDP integration test are implemented. Actual-room channel calibration, measured speaker coordinates, audio-PC listening checks, NDI load, and sync tuning remain.
