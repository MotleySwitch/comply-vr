# COMPLY // VR

**COMPLY // VR** is a consensual, privacy-first, Bring-Your-Own-Media (BYOM) hypnosis and meditative conditioning VR application built in Rust with **Bevy (`0.19`)** and **OpenXR**.

Play your own local audio (`.mp3`, `.wav`, `.flac`, `.ogg`, `.m4a`) or video (`.mp4`, `.mkv`, `.webm`, including 180°/360° VR stereo domes) inside custom audio-reactive conditioning chambers with hard-wired safety guardrails.

---

## Core Safety & Privacy Invariants

1. **100% Offline & Zero Telemetry:** Zero network calls. Local media paths are never persisted (`remember_recent_files = false` by default). Preferences live locally in `profile.toml`.
2. **Hardware Safeword Watchdog:** Hold **Both Controller Menu + Trigger (600ms)** or **Double-Tap `Esc`** at any moment to preempt the app within 1 frame, immediately cut all controller haptics (`0ms` residual vibration), smoothly ramp audio to zero over `150ms`, and enter the bright grounding **Emergency Safe Room**.
3. **Mandatory Photosensitivity Guardrails (PSE):** Boots in **Tier 1 (`StrictSafe`)** by default with a mandatory 2-pass `16×16` GPU temporal luminance limiter (`assets/shaders/pse_limiter.wgsl`) and CPU-side frequency/contrast/spiral speed clamping strictly below the 3–65 Hz PSE danger band.
4. **Never Hijack HMD Orientation:** Reclined posture calibration rotates the world/tracking root (`RigRoot`) cleanly so you can lie flat looking at the ceiling with zero artificial camera pitch/roll locking.

---

## Features

- **Environments (Selectable in Intake Lobby):**
  - **Clinical Chamber (`clinical_chamber`):** Flagship gunmetal restraint bay, 4 sequential pneumatic latches, descending optical conditioning visor, and 8-zone reactive lighting.
  - **Retro-CRT Mind Lab (`retro_crt_lab`):** Stacked curved 6-monitor CRT phosphor wall, spinning reel-to-reel tape transport driven by `MediaClock`, and live FFT analog VU meters.
  - **Monolith Void (`monolith_void`):** Ultra-lightweight (`< 15k` tris) obsidian void with floating luminous monolith and breathing acoustic rings.
- **Audio & Video Engine:**
  - Pure-Rust `symphonia` + `cpal` audio engine preserving exact binaural stereo separation, plus real-time `fundsp` spatial ambience, `-6 dB` speech-ducking, Pink/Brown noise, and Alpha (10 Hz) / Theta (5.5 Hz) binaural beds.
  - Optional threaded FFmpeg NV12 GPU video decoder (`video-ffmpeg`) with Flat, Curved Monolith, Optical Visor, and 180°/360° Mono/SBS/TB VR dome projections (auto-detected from `_180_SBS`, `_360_TB` filenames).
- **Gameplay & Choreography:**
  - **Passive Surrender** & **Active Resistance** (`"OVERRIDE DENIED"` armrest console & virtual wrist-restraint tension).
  - **Comfort-Safe Gaze Capture & Recapture Visor** (12° deadzone, peripheral shutter vignette, critically damped spring Recapture Visor).
  - **Sidecar Choreography Engine:** Auto-discovers sibling `<stem>.comply.toml`, `<stem>.srt`, and `<stem>.lrc` files with seek-safe reconstruction and `Teleprompter` / `SoftDrift` / `RhythmicPulse` mantra styles (all strictly clamped by `SafetyConfig` & `ComfortConfig`).
  - **OpenXR Controller Haptics:** Extensible `HapticSink` architecture driving rhythmic sub-bass beats, Lock-In latches, wrist tension, and sidecar cues with `0ms` cutoff on pause or Safeword.

---

## Quick Start

### Controls (Desktop Simulator Mode)
| Input | Action |
|---|---|
| **Right-Click + Drag** | Look around (HMD yaw/pitch) |
| **`C`** | Calibrate reclined/upright posture |
| **`Space`** | Toggle Meta-Pause overlay |
| **Double-Tap `Esc`** | Immediate Hardware Safeword -> Emergency Safe Room |
| **`Enter`** | Skip skippable Lock-In sequence |
| **`F` / `B` / `P`** | Seek +10s / Seek -10s / Play-Pause (conditioning dev hotkeys) |

### CLI Flags
```bash
comply-vr --desktop --env clinical_chamber --media "path/to/session.mp3"
```
- `--desktop`: Force flatscreen Desktop Simulator mode (skips OpenXR).
- `--env <clinical_chamber|retro_crt_lab|monolith_void>`: Pre-select starting chamber environment.
- `--media <PATH>`: Pre-select a local audio/video file in Intake Lobby.

---

## Building from Source

### Prerequisites
- Rust `1.88+` (Edition 2024)
- **Windows:** Visual Studio Build Tools (MSVC). Optional for `video-ffmpeg`: LGPL FFmpeg dev headers & DLLs (`FFMPEG_DIR` set).
- **Linux:** `libasound2-dev libudev-dev pkg-config libx11-dev libwayland-dev libxkbcommon-dev libgtk-3-dev` (plus `libavcodec-dev libavformat-dev libavutil-dev libswscale-dev libswresample-dev` for `video-ffmpeg`).
- **PCVR (OpenXR):** Active OpenXR runtime (SteamVR, Meta Quest Link, Virtual Desktop VDXR, or Monado on Linux).

### Build & Test Commands
```bash
# Run full workspace test suite (including 90-min endurance, GPU PSE & safeword tests)
cargo test --workspace

# Run desktop standalone audio-only build (pure Rust, zero FFmpeg)
cargo run -p comply_app -- --desktop

# Build PCVR OpenXR + FFmpeg video release binary
cargo build -p comply_app --release --no-default-features --features desktop,openxr,audio-symphonia,video-ffmpeg
```

---

## Release Packaging

### Windows (`.zip`)
```powershell
# Standalone pure-Rust audio-only archive (zero FFmpeg DLLs)
./scripts/package-windows.ps1 -Variant audio-only

# Full PCVR + FFmpeg archive (bundles LGPL FFmpeg DLLs automatically)
./scripts/package-windows.ps1 -Variant full -EnableOpenXr -FfmpegBinDir "C:\ffmpeg\bin"
```

### Linux (`.tar.gz`)
```bash
# Standalone pure-Rust audio-only archive
./scripts/package-linux.sh --variant audio-only

# Full PCVR + FFmpeg archive (bundles LGPL libav*.so* + run.sh launcher)
./scripts/package-linux.sh --variant full --openxr
```

---

## Sidecar Choreography Format (`.comply.toml`)

Place `<audio_stem>.comply.toml` (or `.srt` / `.lrc`) in the same folder as your media file:

```toml
schema_version = 1
title = "Calm Focus Demo"
recommended_environment = "clinical_chamber"

[defaults]
primary_color = "#1f4e78"
accent_color = "#54c2e8"
ambient_hum_gain = 0.16

[[cues]]
time_sec = 10.0
phase = "induction"
text = "Breathe in slowly... let everything else fade"
text_style = "soft_drift" # soft_drift | teleprompter | rhythmic_pulse
spiral_speed = 0.25
vignette_strength = 0.20
visor_distance_m = 2.2
haptic_pulse = { intensity = 0.35, duration_ms = 220 }
```

All sidecar cues are strictly clamped by the user's active `SafetyConfig` (`PhotosensitivityTier`), `ComfortConfig`, and anti-strobe dwell rate limits.
