# COMPLY // VR

**COMPLY // VR** is a consensual, privacy-first, Bring-Your-Own-Media (BYOM) and media-free hypnosis and meditative conditioning application built in Rust with **Bevy (`0.19`)**, **OpenXR**, and **WebAssembly (WASM)**.

Run sessions across **PCVR (OpenXR)**, **Desktop Simulator**, **Stereoscopic 3D AR Glasses** (Full-SBS / Half-SBS / Half-TB, e.g., RayNeo `3840×1080`), or the **Browser WebAssembly Desktop** build — playing your own local audio/video (including 180°/360° VR stereo domes) or launching directly into a pure visualizer/synth chamber with hard-wired safety guardrails.

---

## Core Safety & Privacy Invariants

1. **100% Offline & Zero Telemetry:** No external network requests (only an optional, user-enabled local `ws://127.0.0.1:12345` **Intiface Central** bridge). Local media paths are never persisted (`remember_recent_files = false` by default). Offline preferences live locally in `profile.toml` (or browser `localStorage` on Web). Sensitive session designations and **Flashing Entrainment Headset** medical waivers are strictly **RAM-only** — never written to disk, `localStorage`, or exported CLI arguments.
2. **Hardware Safeword Watchdog:** Hold **Both Controller Menu + Trigger (600ms)**, **Double-Tap `Esc`**, hold **`Shift + Esc`**, press **`Backspace`**, or click the on-screen **`SAFEWORD`** button (Web) at any moment to preempt the app within 1 frame, immediately cut all controller and Intiface haptics (`0ms` residual), smoothly ramp audio to zero over `150ms`, zero all opt-in conditioning overlays, and enter the bright grounding **Emergency Safe Room**.
3. **Mandatory Photosensitivity Guardrails (PSE):** Boots in **Tier 1 (`StrictSafe`)** by default with a mandatory 2-pass `16×16` GPU temporal luminance limiter (`assets/shaders/pse_limiter.wgsl`), saturated-red guard, and CPU-side frequency/contrast/spiral speed clamping strictly below the 3–65 Hz PSE danger band. **Tier 3 (`ExpandedHypno`)** and the **Flashing Entrainment Headset** require explicit per-session informed consent waivers.
4. **Never Hijack HMD Orientation:** Reclined and upright posture calibration rotates the tracking root (`RigRoot`) cleanly so you can lie flat looking at the ceiling with zero artificial camera pitch/roll locking. VR blur effects are excluded during the Intake Reception scene.

---

## Reception Check-In & Ergonomics

- **3D Wellness Reception Lounge:** Launches into a warm, modern reception setting with a strict 6-step linear check-in wizard:
  1. **Welcome** & posture calibration
  2. **Media Source** (Local file browser or **Media-Free Open-Ended Mode**)
  3. **Chamber Assignment** (3×3 visual card grid with live corridor door transom tint preview)
  4. **Chair Fit & Armrest Alignment** (3D ghost previews + manual/dual-grip calibration)
  5. **Conditioning Modules & Hardware Tabs** (opt-in protocols, audio/synth, Intiface, mic breath sync, photic waiver)
  6. **Informed Consent Sign-Off** (explicit Tier 3 / Painful gates + **Copy CLI Arguments** button for direct `--skip-intake` launches)
- **Diegetic Hand-Held Clinical Intake Clipboard (VR):** Close-range, grabbable clipboard prop in VR with stylus poke and controller laser interaction.
- **Visible 3D VR Hands, Elastic Wrist Restraints & Armrest Calibration:** Articulated stylized hands tied to dynamic chair-to-hand elastic tethers with distance-proportional pull-back controller haptics, plus configurable armrest half-width, height, and depth to match your real chair.
- **OpenXR VR Desktop Mirror Window:** Zero-redraw companion desktop eye mirror (`left`, `right`, `stereo`, `off`) with `fill` / `fit` framing and a pause-overlay toggle.

---

## Conditioning Chambers (9 Built-In)

All 9 chambers support automatic wall/ceiling retraction for VR180/VR360 dome video, parametric armrest calibration, elastic wrist tethers, and strict `#000000` OLED black fade during `SleepFadeOut`.

| Chamber ID | Display Name | Description |
|---|---|---|
| `clinical_chamber` | **Clinical Chamber** | Flagship gunmetal restraint bay, 4 sequential pneumatic latches, descending optical conditioning visor, and 8-zone reactive lighting. |
| `retro_crt_lab` | **Retro-CRT Mind Lab** | Stacked curved CRT phosphor wall, spinning reel-to-reel tape transport driven by `MediaClock`, and live FFT analog VU meters. |
| `monolith_void` | **Monolith Void** | Ultra-lightweight (`< 15k` tris) obsidian void with floating luminous monolith and breathing acoustic rings. |
| `dollhouse_salon` | **Dollhouse Salon** | Glossy rose-gold vanity arches, quilted blush velvet, and neon heart sconces. |
| `drone_hive` | **Drone Assembly Hive** | Hexagonal carbon honeycomb pod, wet-gloss latex restraints, and unit-sync telemetry. |
| `medical_suite` | **Neuro-Sedation Suite** | Hushed surgical induction bay, IV drip stand, live EEG cart, and anesthesia flowmeter. |
| `padded_cell` | **Medical Padded Cell** | Diamond-quilted soft-wall quiet room, recessed acrylic display, and soft vinyl restraints. |
| `kennel_cage` | **Pet Play Kennel** | Powder-coated steel kennel enclosure, plush floor bed, leather-brass restraints, and warm twilight room. |
| `massage_parlor` | **Massage Parlor Sanctuary** | Slatted cedar walls, backlit shoji alcoves, Himalayan salt lamps, aroma diffuser with rising mist rings, bamboo planters, and warm teak-bronze restraints. |

---

## Media, Visualizers & Audio Engine

- **Native Audio & Video Backends:**
  - Pure-Rust `symphonia` + `cpal` audio engine (`.mp3`, `.wav`, `.flac`, `.ogg`, `.m4a`) preserving exact binaural stereo separation.
  - Native **Windows Media Foundation** (`video-windows-mf`, default on Windows) for zero-FFmpeg local video & audio playback.
  - Optional threaded **FFmpeg NV12 GPU video decoder** (`video-ffmpeg`) for Linux and extended formats (`.mp4`, `.mkv`, `.webm`).
  - Supports **Flat**, **Curved**, **Optical Visor**, and **180°/360° Mono/SBS/TB** VR dome projections with auto-detection from filenames (`_180_SBS`, `_360_TB`).
- **Browser WebAssembly (`web`):** Client-side BYOM local audio playback with main-thread FFT telemetry, `HtmlVideoElement` Flat/VR180/VR360 video projection, Web Audio synth beds, `localStorage` preferences, and manual sidecar attachment.
- **Media-Free Open-Ended Mode (`--no-media`):** Run pure chamber + visualizer + audio synth + fallback mantras indefinitely until safeword exit.
- **8 Procedural WGSL Visualizers:** `logarithmic_spiral`, `classic_spiral`, `optical_pinwheel`, `concentric_depth_tunnel`, `pendulum`, `breathing_mandala`, `abyssal_drift`, `clinical_crt_oscilloscope`.
- **11 Curated Visualizer Palettes:** `clinical_cyan`, `classic_monochrome`, `velvet_magenta`, `bubblegum_glow`, `cyber_hive`, `surgical_mint`, `soft_sanctuary`, `warm_collar_amber`, `warm_lotus_amber`, `amber_terminal`, `deep_indigo`.
- **Spatial Synth, Sidecars & Fallback Mantras:** `fundsp` spatial chamber hum, `-6 dB` speech-ducking, Pink/Brown noise beds, Alpha (`10 Hz`) / Theta (`5.5 Hz`) binaural carriers, seek-safe `.comply.toml` / `.srt` / `.lrc` sidecar choreography, and 8 built-in fallback mantra banks (`off`, `deep_focus`, `calm_surrender`, `sleep_drift`, `pink_drift`, `drone_protocol`, `good_pet`, `spa_melt`) rendered in `teleprompter`, `drift`, or `pulse` styles.

---

## Opt-In Conditioning & Immersion Modules

All opt-in modules default to **Off** and respect `SafetyConfig`, `ComfortConfig`, and instant safeword preemption:

- **Passive Surrender & Active Resistance:** Optional `"OVERRIDE DENIED"` armrest loop and elastic restraint tension feedback.
- **Forced Focus Lock:** Gaze-tracked centering ring and depth-rate reward loop that keeps focus anchored without pulling gaze off-center.
- **Gaze Enforcement & Look-Away Punishment:** Configurable `mild`, `strict`, or informed-consent `painful` (harsh sensory aversion) look-away feedback, an independent `--pause-on-look-away` toggle, and Intiface `denial` vs `pulse` modes.
- **Unreliable Reality Engine & Spatial Creep:** Subtle HUD drift, serene denial, revisionist mantras, phantom latch clicks, and gaze-triggered spatial creep.
- **Mind-Drain / Identity Overwrite HUD:** 5-stage diegetic telemetry, peripheral tunneling, and RAM-only chamber designation (e.g., `UNIT 04`, `PATIENT 09`, `GOOD PUP`, `VALUED GUEST`).
- **Fractionation Engine:** Escalating sensory-deprivation -> sensory-flood macro cycles (`gentle` / `intense`).
- **Physical Nod-to-Confirm Compliance Prompts:** HMD pitch-gesture detection confirming compliance cues.
- **Dual-Stream Cognitive Overload ("Split-Mind"):** Per-eye stereo layering, dual-tap voice panning, and breath-paced imprints.
- **Flashing Entrainment Headset (AVE Photic Visor):** RAM-only per-session waiver, opaque full light-seal peripheral cowl, and selectable visor styles (**Clinical** and **Gas Mask Respirator**).
- **External Hardware & Biofeedback:** OpenXR controller haptics (`HapticSink`), local **Intiface Central** (Buttplug v3 WebSocket on both native and Web), and opt-in RAM-only **Local Microphone Breath-Pacer Sync** (native and Web).

---

## Quick Start

### Controls (Desktop Simulator & Reception)
| Input | Action |
|---|---|
| **Right-Click + Drag** | Look around (HMD yaw/pitch) |
| **`W` / `A` / `S` / `D` / `R` / `F`** | Move virtual hand/rig offset |
| **`Q` / `E`** | Left / Right virtual controller trigger |
| **`1` / `2`** | Left / Right virtual controller grip |
| **`M`** | Hold virtual controller menu button |
| **`J` / `L`** | Pull Left / Right elastic wrist restraint (desktop simulator) |
| **`C`** | Calibrate reclined/upright posture |
| **`Space`** | Toggle Meta-Pause overlay (includes VR Mirror toggle in OpenXR) |
| **Double-Tap `Esc` / `Shift+Esc` / `Backspace`** | Immediate Hardware Safeword -> Emergency Safe Room |
| **`PageDown` / `Alt+Right`** | Reception wizard: Next step |
| **`PageUp` / `Alt+Left`** | Reception wizard: Previous step |
| **`V` / `B`** | Cycle visualizer mode / color palette |
| **`J` / `K`** | Cycle video projection / stereo layout |
| **`P` / `Left` / `Right`** | Play-Pause / Seek -5s / Seek +5s |

### CLI Flags & Web Query Parameters
```bash
comply-vr --desktop --env massage_parlor --no-media --palette warm_lotus_amber --mantra-bank spa_melt
```
Reception Step 6 includes a **Copy CLI Arguments** button that exports your session settings (excluding RAM-only photic waivers) for direct `--skip-intake` launches.

- **Display, VR & Ergonomics:** `--desktop`, `--sbs`, `--stereo-desktop <MODE>`, `--swap-eyes`, `--monitor <INDEX>`, `--fullscreen`, `--vr-mirror <left|right|stereo|off>`, `--no-vr-mirror`, `--vr-mirror-framing <fill|fit>`, `--ipd-mm <MM>`, `--restraint-stretch-m <M>`, `--armrest-half-width <M>`, `--armrest-height <M>`, `--armrest-depth <M>`, `--posture <reclined|upright>`
- **Launch, Profile & Safety:** `--profile <PATH>`, `--skip-intake` (alias `--auto-start`), `--skip-lock-in`, `--safety-tier <strict|gentle|expanded>`, `--confirm-tier3`, `--confirm-painful`
- **Chamber, Media & Visuals:** `--env <ID>`, `--media <PATH>`, `--no-media`, `--video-backend <auto|mf|ffmpeg|ffmpeg-cli>`, `--video-projection <flat|curved|visor|vr180|vr360>`, `--video-stereo <mono|sbs|tb>`, `--visualizer <NAME>`, `--palette <NAME>`, `--spiral-direction <inward|outward>`
- **Conditioning Modules:** `--mode <passive|active>`, `--end-behavior <aftercare|sleep-fade>`, `--reality-drift <off|subtle|playful>`, `--focus-lock <off|gentle|strict>`, `--mind-drain <off|subtle|intense>`, `--fractionation <off|gentle|intense>`, `--nod-prompts <off|gentle|strict>`, `--cognitive-overload <off|subtle|intense>`, `--gaze-punishment <off|mild|strict|painful>`, `--pause-on-look-away`, `--gaze-punishment-intiface <denial|pulse>`, `--designation <TEXT>`
- **Audio, Mantras & Hardware:** `--chamber-hum <on|off>`, `--noise-bed <off|pink|brown>`, `--binaural <off|alpha|theta>`, `--synth-gain <0.0..1.0>`, `--mantra-bank <PRESET>`, `--mantra-style <teleprompter|drift|pulse>`, `--mic-breath <on|off>`, `--intiface`, `--intiface-url <WS_URL>`, `--intiface-drive <audio_breath|sub_bass|breathing_wave|sidecar_only>`, `--intiface-cap <0.05..1.0>`, `--elastic-haptics <on|off>`

**Web URL query parameters** mirror the desktop flags using snake_case/kebab-case keys (e.g., `?env=massage_parlor&no_media=1&palette=warm_lotus_amber&mantra_bank=spa_melt&sbs=1&ipd_mm=64.5`).

---

## Building from Source

### Prerequisites
- Rust `1.88+` (Edition 2024)
- **Windows:** Visual Studio Build Tools (MSVC). Default features (`desktop,audio-symphonia,video-windows-mf`) require **no FFmpeg**. Optional `video-ffmpeg` requires LGPL FFmpeg dev headers & DLLs (`FFMPEG_DIR` set).
- **Linux:** `libasound2-dev libudev-dev pkg-config libx11-dev libwayland-dev libxkbcommon-dev libgtk-3-dev` (plus `libavcodec-dev libavformat-dev libavutil-dev libswscale-dev libswresample-dev` for `video-ffmpeg`).
- **PCVR (OpenXR):** Active OpenXR runtime (SteamVR, Meta Quest Link, Virtual Desktop VDXR, or Monado on Linux).
- **WebAssembly (Optional):** `rustup target add wasm32-unknown-unknown` and `trunk`.

### Build & Test Commands
```bash
# Run full workspace test suite (endurance, GPU PSE limiter, safeword & chamber budget audits)
cargo test --workspace

# Run desktop build using workspace defaults (Windows: Media Foundation, zero FFmpeg)
cargo run -p comply_app -- --desktop

# Type-check OpenXR PCVR feature
cargo check -p comply_app --features openxr

# Build Windows PCVR release with native Media Foundation (zero FFmpeg)
cargo build -p comply_app --release --no-default-features --features desktop,openxr,audio-symphonia,video-windows-mf

# Build PCVR OpenXR + FFmpeg video release binary (cross-platform)
cargo build -p comply_app --release --no-default-features --features desktop,openxr,audio-symphonia,video-ffmpeg

# Check / serve / build WebAssembly desktop app (Trunk config in Trunk.toml -> web/index.html)
cargo check --workspace --target wasm32-unknown-unknown --no-default-features --features web
trunk serve
trunk build --release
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

## Workspace Architecture

| Crate | Responsibility |
|---|---|
| `comply_app` | Binary entrypoint (`comply-vr`), CLI & Web query parser, startup auto-launch, and endurance/safety integration tests. |
| `comply_xr` | OpenXR runtime bridge, desktop simulator, SBS stereo camera rig, posture calibration, and gaze/stillness/restraint telemetry. |
| `comply_safety` | `SafetyConfig` (PSE tiers), `ComfortConfig`, offline `profile.toml` / `localStorage` persistence, RAM-only waivers/designations, and Safeword Watchdog. |
| `comply_media` | `symphonia`/`cpal` audio, Windows Media Foundation & FFmpeg video backends, Web BYOM audio/video bridges, `MediaClock`, and border-color sampling. |
| `comply_dsp` | Real-time FFT telemetry, `fundsp` spatial chamber synth, speech-ducking, noise/binaural beds, and optional local mic breath sync. |
| `comply_director` | Session state machine, 9-chamber registry, sidecar parser, pacing, resistance, focus lock, gaze punishment, mind-drain, fractionation, nod prompts, cognitive overload, and unreliable reality. |
| `comply_visuals` | 3D Reception Lounge & hand-held VR clipboard, all 9 procedural chambers, `RestraintTheme` materials, 3D hands & elastic tethers, WGSL visualizers, GPU PSE limiter, photic visor styles, and OpenXR VR desktop mirror. |
| `comply_haptics` | Extensible `HapticSink` router driving OpenXR controller haptics, elastic restraint pull-back, and Intiface Central (native & Web) with `0ms` emergency cutoff. |

---

## Sidecar Choreography Format (`.comply.toml`)

Place `<audio_stem>.comply.toml` (or `.srt` / `.lrc`) in the same folder as your media file (or attach it manually in the Web build):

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
