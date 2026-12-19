# VBAN test sender

This Rust command-line tool sends a low-level 440 Hz tone as a 44-channel, 48 kHz, signed 16-bit VBAN stream. It defaults to channel 0, a 1% full-scale tone, and a three-second send to `192.168.1.100:6980`.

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
