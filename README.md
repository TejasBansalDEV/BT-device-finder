# BT Finder

A small Windows app that finds lost Bluetooth devices by signal strength. It works like a parking sensor: the closer you get, the faster it beeps.

**Download:** [`dist/BT-Finder.exe`](dist/BT-Finder.exe). One file, no installer, for 64-bit Windows 10 or 11.

The app isn't code-signed, so Windows may warn you the first time. Choose **More info**, then **Run anyway**.

## Use it

1. Turn Bluetooth on and open the app on a laptop you can carry.
2. Click the device you lost.
3. Walk slowly. The ring fills and the beeps speed up as you get closer. The small tick on the ring marks the strongest signal so far.

If the lost device is a speaker or headphones still connected to the PC, click **Play a loud sound** instead.

## What it can and can't find

| Device | What to expect |
|---|---|
| iPhone, iPad, Mac | Usually found, often listed only as "Apple device" |
| Android phone | Often silent while locked. Google's Find Hub is a better bet |
| Windows laptop | Found while awake, not while asleep or off |
| Speaker, headphones | Best in pairing mode. If connected to this PC, use the sound button |
| Anything switched off or flat | Can't be found |

Distances are rough. Walls, furniture and your own body all weaken the signal, so trust "warmer" and "colder" more than the metres.

Windows doesn't report signal strength for a connected device. Disconnect it to track it.

## Build it

On Windows, install [Rust](https://rustup.rs) and run:

```bash
cargo build --release
```

On Linux, install `gcc-mingw-w64-x86-64`, then run:

```bash
rustup target add x86_64-pc-windows-gnu
```

```bash
cargo build --release --target x86_64-pc-windows-gnu
```

Start it with `--demo` to see the app with simulated devices.
