# Third-Party Licenses & Notices

**COMPLY // VR** is dual-licensed under MIT OR Apache-2.0. It is built from open-source Rust crates and optional dynamically linked media libraries:

## Core Rust Stack
- **Bevy Engine (`bevy` 0.19.x)** — Dual-licensed under MIT OR Apache-2.0.
- **OpenXR Integration (`bevy_mod_xr`, `bevy_mod_openxr`, `openxr`)** — Dual-licensed under MIT OR Apache-2.0.
- **Audio Decoding & Synthesis (`symphonia`, `cpal`, `fundsp`, `realfft`, `ringbuf`)** — MIT / Apache-2.0 / MPL-2.0 (Symphonia is MPL-2.0; unmodified crate usage).
- **UI & Utility Crates (`rfd`, `clap`, `serde`, `toml`, `directories`, `tracing`)** — MIT / Apache-2.0.

## Optional FFmpeg Video Decoder (`--features video-ffmpeg`)
- When built with the `video-ffmpeg` feature (full release packages), **COMPLY // VR** dynamically links against **FFmpeg** (`libavcodec`, `libavformat`, `libavutil`, `libswscale`, `libswresample`) configured under **LGPL v2.1+**.
- Bundled FFmpeg shared libraries (`.dll` on Windows / `.so` on Linux) may be freely replaced with user-compiled compatible LGPL builds by replacing the files alongside the `comply-vr` executable.
- Standalone `audio-only` builds (`--no-default-features --features desktop,audio-symphonia`) are 100% pure Rust and include **no** FFmpeg binaries.
- Full FFmpeg source code and LGPL v2.1 license text are available at https://ffmpeg.org/legal.html.
