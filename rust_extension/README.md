# Godot spatial VBAN audio

The crate contains the Godot GDExtension, 44-channel mixer, and a standalone VBAN test sender.

## Test sender

The standalone command-line tool sends a low-level 440 Hz tone as a 44-channel, 48 kHz, signed 16-bit VBAN stream. It defaults to channel 0, a 1% full-scale tone, and a three-second send to `192.168.1.100:6980`.

Before running it, enable a VBAN audio input on the audio PC with the stream name `SPATIAL44`, allow UDP port `6980`, and route the input channels to the corresponding speaker outputs. Start with the amplifier and speaker levels turned down.

From `rust_extension/`:

```sh
cargo test
cargo run --release --bin vban-test-sender -- --target 192.168.1.100:6980 --channel 0
```

Test another output by changing `--channel` to a number from `0` to `43`. To play the tone on each channel for one second in sequence:

```sh
cargo run --release --bin vban-test-sender -- --target 192.168.1.100:6980 --mode sweep
```

The stream name, tone frequency, amplitude, and durations can be changed with `--stream`, `--tone-hz`, `--amplitude`, `--duration-seconds`, and `--seconds-per-channel`. The sender limits amplitude to 10% of full scale. Press Ctrl+C to stop a run early.

## Godot GDExtension

The extension currently targets Godot 4.3's GDExtension API. Build it for the same operating system and architecture as Godot, then copy the resulting library into the matching `godot/bin/<platform>/<profile>/` directory referenced by `godot/rust_extension.gdextension`.

For macOS, from the repository root:

```sh
cargo build --manifest-path rust_extension/Cargo.toml
mkdir -p godot/bin/macos/debug
cp rust_extension/target/debug/libvban_spatial_mixer.dylib godot/bin/macos/debug/

cargo build --release --manifest-path rust_extension/Cargo.toml
mkdir -p godot/bin/macos/release
cp rust_extension/target/release/libvban_spatial_mixer.dylib godot/bin/macos/release/
```

For Windows and Linux, build on the target platform and copy the generated `.dll` or `.so` to the corresponding directory in `godot/bin/`.

Open the `godot/` project in Godot and run `scenes/spatial_audio_test.tscn`. Configure the target IP, UDP port, and stream name on the `SpatialAudioTest` root. The test emitter loops a quiet 80 Hz tone while orbiting in the room; it sends full-range audio to the nearest wall/ceiling speakers and a 120 Hz low-pass copy to channel 43. For asset playback, assign an uncompressed 8-bit or 16-bit `AudioStreamWAV` to a `SpatialAudioEmitter`; stereo assets are downmixed to mono and resampled to 48 kHz. Keep amplifier levels low.

Headless checks can be run with:

```sh
godot --headless --path godot --script res://tests/spatial_speaker_array_test.gd
godot --headless --path godot --script res://tests/spatial_audio_rig_test.gd
```

The rig integration test binds a UDP receiver on loopback and checks the emitted VBAN packet; it does not send audio to the configured audio PC.

`data/room_34_1_9.json` uses provisional coordinates and channel order. Replace them with measured positions and the channel mapping confirmed by the sweep before using spatial placement as a reliable representation of the room.
