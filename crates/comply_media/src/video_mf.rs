#![cfg(all(target_os = "windows", feature = "video-windows-mf"))]

use std::collections::VecDeque;
use std::mem::ManuallyDrop;
use std::path::Path;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use ringbuf::HeapRb;
use ringbuf::traits::{Observer, Producer, Split};
use tracing::{info, warn};
use windows::Win32::Foundation::{RPC_E_CHANGED_MODE, S_FALSE, S_OK};
use windows::Win32::Media::MediaFoundation::{
    IMF2DBuffer, IMFAttributes, IMFMediaBuffer, IMFMediaType, IMFSample, IMFSourceReader,
    MF_MT_AUDIO_NUM_CHANNELS, MF_MT_AUDIO_SAMPLES_PER_SECOND, MF_MT_DEFAULT_STRIDE,
    MF_MT_FRAME_SIZE, MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE, MF_MT_VIDEO_NOMINAL_RANGE, MF_PD_DURATION,
    MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, MF_SOURCE_READER_ALL_STREAMS,
    MF_SOURCE_READER_ANY_STREAM, MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING,
    MF_SOURCE_READER_FIRST_AUDIO_STREAM, MF_SOURCE_READER_FIRST_VIDEO_STREAM,
    MF_SOURCE_READER_MEDIASOURCE, MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED,
    MF_SOURCE_READERF_ENDOFSTREAM, MF_SOURCE_READERF_ERROR, MF_SOURCE_READERF_STREAMTICK,
    MF_VERSION, MFAudioFormat_Float, MFAudioFormat_PCM, MFCreateAttributes, MFCreateMediaType,
    MFCreateSourceReaderFromURL, MFMediaType_Audio, MFMediaType_Video, MFNominalRange_0_255,
    MFNominalRange_16_235, MFNominalRange_Normal, MFNominalRange_Wide, MFSTARTUP_NOSOCKET,
    MFShutdown, MFStartup, MFVideoFormat_NV12,
};
use windows::Win32::System::Com::StructuredStorage::{
    PROPVARIANT, PROPVARIANT_0_0, PROPVARIANT_0_0_0, PropVariantClear,
};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::Variant::{VT_I8, VT_UI8};
use windows::core::{GUID, HSTRING, Interface};

use crate::audio_output::AudioCallbackControl;
use crate::clock::{INTERNAL_CHANNELS, INTERNAL_SAMPLE_RATE, MediaClock};
use crate::decoder::PCM_RING_CAPACITY_SAMPLES;
use crate::resampler::StereoResampler;
use crate::video_frame::{BoundedVideoFrameQueue, Nv12Frame, VideoColorRange};

const MAX_PENDING_VIDEO_FRAMES: usize = 64;
const ONE_SECOND_100NS: f64 = 10_000_000.0;

/// RAII guard initializing COM (`COINIT_MULTITHREADED`) and Windows Media Foundation on the
/// dedicated background decoder thread, shutting both down cleanly when the worker exits.
pub(crate) struct MfRuntimeGuard {
    owns_com: bool,
    mf_started: bool,
}

impl MfRuntimeGuard {
    pub(crate) fn init() -> Result<Self, String> {
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let owns_com = if hr == S_OK || hr == S_FALSE {
            true
        } else if hr == RPC_E_CHANGED_MODE {
            false
        } else {
            return Err(format!("CoInitializeEx failed: {hr:?}"));
        };

        if let Err(err) = unsafe { MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET) } {
            if owns_com {
                unsafe { CoUninitialize() };
            }
            return Err(format!("MFStartup failed: {err}"));
        }

        Ok(Self {
            owns_com,
            mf_started: true,
        })
    }
}

impl Drop for MfRuntimeGuard {
    fn drop(&mut self) {
        if self.mf_started {
            let _ = unsafe { MFShutdown() };
            self.mf_started = false;
        }
        if self.owns_com {
            unsafe { CoUninitialize() };
            self.owns_com = false;
        }
    }
}

struct Buffer2DLockGuard<'a> {
    buf: &'a IMF2DBuffer,
}

impl<'a> Buffer2DLockGuard<'a> {
    fn lock(buf: &'a IMF2DBuffer) -> windows::core::Result<(Self, *mut u8, i32)> {
        let mut scanline0: *mut u8 = std::ptr::null_mut();
        let mut pitch: i32 = 0;
        unsafe { buf.Lock2D(&mut scanline0, &mut pitch)? };
        Ok((Self { buf }, scanline0, pitch))
    }
}

impl Drop for Buffer2DLockGuard<'_> {
    fn drop(&mut self) {
        let _ = unsafe { self.buf.Unlock2D() };
    }
}

struct BufferLockGuard<'a> {
    buf: &'a IMFMediaBuffer,
}

impl<'a> BufferLockGuard<'a> {
    fn lock(buf: &'a IMFMediaBuffer) -> windows::core::Result<(Self, &'a [u8])> {
        let mut ptr: *mut u8 = std::ptr::null_mut();
        let mut current_len: u32 = 0;
        unsafe { buf.Lock(&mut ptr, None, Some(&mut current_len))? };
        let slice = if ptr.is_null() || current_len == 0 {
            &[][..]
        } else {
            unsafe { std::slice::from_raw_parts(ptr, current_len as usize) }
        };
        Ok((Self { buf }, slice))
    }
}

impl Drop for BufferLockGuard<'_> {
    fn drop(&mut self) {
        let _ = unsafe { self.buf.Unlock() };
    }
}

struct PropVariantGuard(PROPVARIANT);

impl Drop for PropVariantGuard {
    fn drop(&mut self) {
        let _ = unsafe { PropVariantClear(&mut self.0) };
    }
}

fn propvariant_from_i64(value: i64) -> PROPVARIANT {
    let mut pv = PROPVARIANT::default();
    pv.Anonymous.Anonymous = ManuallyDrop::new(PROPVARIANT_0_0 {
        vt: VT_I8,
        wReserved1: 0,
        wReserved2: 0,
        wReserved3: 0,
        Anonymous: PROPVARIANT_0_0_0 { hVal: value },
    });
    pv
}

fn propvariant_as_u64(pv: &PROPVARIANT) -> Option<u64> {
    let inner = unsafe { &pv.Anonymous.Anonymous };
    if inner.vt == VT_UI8 {
        Some(unsafe { inner.Anonymous.uhVal })
    } else if inner.vt == VT_I8 {
        let val = unsafe { inner.Anonymous.hVal };
        (val >= 0).then_some(val as u64)
    } else {
        None
    }
}

/// Computes the byte offset where the interleaved UV plane begins inside a linear NV12 buffer,
/// accounting for hardware-decoder DXVA vertical surface alignment (multiples of 16 scanlines).
pub(crate) fn compute_nv12_uv_offset(
    _width: u32,
    height: u32,
    stride: usize,
    buffer_len: usize,
) -> usize {
    let h = (height & !1).max(2) as usize;
    if stride == 0 {
        return 0;
    }
    let tight_uv_offset = stride.saturating_mul(h);
    let tight_total = tight_uv_offset.saturating_add(stride.saturating_mul(h / 2));

    // Hardware DXVA/MFT decoders often pad the luma plane height to a multiple of 16 lines.
    if buffer_len > tight_total {
        let total_lines = buffer_len / stride;
        let uv_lines = h / 2;
        if total_lines >= h + uv_lines && total_lines % 3 == 0 {
            let inferred_aligned_h = (total_lines * 2) / 3;
            let aligned_uv_offset = stride.saturating_mul(inferred_aligned_h);
            if inferred_aligned_h >= h
                && aligned_uv_offset.saturating_add(stride.saturating_mul(uv_lines)) <= buffer_len
            {
                return aligned_uv_offset;
            }
        }
    }

    tight_uv_offset.min(buffer_len)
}

/// Mixes interleaved `f32` PCM (`1`, `2`, or multi-channel surround) cleanly into stereo `[L, R]`.
pub(crate) fn mix_f32_channels_to_stereo(interleaved: &[f32], channels: usize, out: &mut Vec<f32>) {
    out.clear();
    if channels == 0 || interleaved.is_empty() {
        return;
    }
    let sanitize = |s: f32| if s.is_finite() { s } else { 0.0 };

    match channels {
        1 => {
            out.reserve(interleaved.len() * 2);
            for &s in interleaved {
                let v = sanitize(s);
                out.push(v);
                out.push(v);
            }
        }
        2 => {
            let frames = interleaved.len() / 2;
            out.reserve(frames * 2);
            for frame in interleaved.chunks_exact(2) {
                out.push(sanitize(frame[0]));
                out.push(sanitize(frame[1]));
            }
        }
        ch => {
            let frames = interleaved.len() / ch;
            out.reserve(frames * 2);
            for frame in interleaved.chunks_exact(ch) {
                let fl = sanitize(frame[0]);
                let fr = sanitize(frame[1]);
                let fc = if ch >= 3 { sanitize(frame[2]) } else { 0.0 };
                // Center at -3 dB; surround channels (excluding LFE at index 3 when >= 6ch) folded gently.
                let mut l = fl + 0.707_106_77 * fc;
                let mut r = fr + 0.707_106_77 * fc;
                if ch >= 6 {
                    let bl = sanitize(frame[4]);
                    let br = sanitize(frame[5]);
                    l += 0.5 * bl;
                    r += 0.5 * br;
                    if ch >= 8 {
                        l += 0.5 * sanitize(frame[6]);
                        r += 0.5 * sanitize(frame[7]);
                    }
                }
                out.push(l.clamp(-1.0, 1.0));
                out.push(r.clamp(-1.0, 1.0));
            }
        }
    }
}

/// Mixes interleaved 16-bit signed PCM (`1`, `2`, or multi-channel) cleanly into stereo `f32` `[L, R]`.
pub(crate) fn mix_i16_channels_to_stereo(interleaved: &[i16], channels: usize, out: &mut Vec<f32>) {
    out.clear();
    if channels == 0 || interleaved.is_empty() {
        return;
    }
    let to_f32 = |s: i16| s as f32 / 32768.0;

    match channels {
        1 => {
            out.reserve(interleaved.len() * 2);
            for &s in interleaved {
                let v = to_f32(s);
                out.push(v);
                out.push(v);
            }
        }
        2 => {
            let frames = interleaved.len() / 2;
            out.reserve(frames * 2);
            for frame in interleaved.chunks_exact(2) {
                out.push(to_f32(frame[0]));
                out.push(to_f32(frame[1]));
            }
        }
        ch => {
            let frames = interleaved.len() / ch;
            out.reserve(frames * 2);
            for frame in interleaved.chunks_exact(ch) {
                let fl = to_f32(frame[0]);
                let fr = to_f32(frame[1]);
                let fc = if ch >= 3 { to_f32(frame[2]) } else { 0.0 };
                let mut l = fl + 0.707_106_77 * fc;
                let mut r = fr + 0.707_106_77 * fc;
                if ch >= 6 {
                    l += 0.5 * to_f32(frame[4]);
                    r += 0.5 * to_f32(frame[5]);
                    if ch >= 8 {
                        l += 0.5 * to_f32(frame[6]);
                        r += 0.5 * to_f32(frame[7]);
                    }
                }
                out.push(l.clamp(-1.0, 1.0));
                out.push(r.clamp(-1.0, 1.0));
            }
        }
    }
}

fn find_first_concrete_streams(reader: &IMFSourceReader) -> (Option<u32>, Option<u32>) {
    let mut video_idx = None;
    let mut audio_idx = None;
    for idx in 0..32u32 {
        let Ok(mt) = (unsafe { reader.GetNativeMediaType(idx, 0) }) else {
            break;
        };
        let Ok(major) = (unsafe { mt.GetGUID(&MF_MT_MAJOR_TYPE) }) else {
            continue;
        };
        if major == MFMediaType_Video && video_idx.is_none() {
            video_idx = Some(idx);
        } else if major == MFMediaType_Audio && audio_idx.is_none() {
            audio_idx = Some(idx);
        }
        if video_idx.is_some() && audio_idx.is_some() {
            break;
        }
    }
    (video_idx, audio_idx)
}

fn read_video_format_details(
    mt: &IMFMediaType,
) -> Result<(u32, u32, i32, VideoColorRange), String> {
    let packed_size = unsafe { mt.GetUINT64(&MF_MT_FRAME_SIZE) }
        .map_err(|err| format!("Failed to read MF_MT_FRAME_SIZE: {err}"))?;
    let raw_w = (packed_size >> 32) as u32;
    let raw_h = (packed_size & 0xffff_ffff) as u32;
    let width = (raw_w & !1).max(2);
    let height = (raw_h & !1).max(2);

    let default_stride = match unsafe { mt.GetUINT32(&MF_MT_DEFAULT_STRIDE) } {
        Ok(raw) if raw != 0 => raw as i32,
        _ => width as i32,
    };

    let color_range = match unsafe { mt.GetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE) } {
        Ok(val)
            if val == MFNominalRange_0_255.0 as u32 || val == MFNominalRange_Normal.0 as u32 =>
        {
            VideoColorRange::FullBt709
        }
        Ok(val) if val == MFNominalRange_16_235.0 as u32 || val == MFNominalRange_Wide.0 as u32 => {
            VideoColorRange::LimitedBt709
        }
        _ => VideoColorRange::LimitedBt709,
    };

    Ok((width, height, default_stride, color_range))
}

fn read_audio_format_details(mt: &IMFMediaType) -> Result<(u32, usize, bool), String> {
    let subtype = unsafe { mt.GetGUID(&MF_MT_SUBTYPE) }
        .map_err(|err| format!("Failed to read audio MF_MT_SUBTYPE: {err}"))?;
    let is_float = if subtype == MFAudioFormat_Float {
        true
    } else if subtype == MFAudioFormat_PCM {
        false
    } else {
        return Err(format!(
            "Unsupported negotiated MF audio subtype: {subtype:?}"
        ));
    };
    let sample_rate = unsafe { mt.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND) }
        .unwrap_or(INTERNAL_SAMPLE_RATE)
        .max(1);
    let channels = unsafe { mt.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS) }
        .unwrap_or(2)
        .max(1) as usize;
    Ok((sample_rate, channels, is_float))
}

fn query_duration_secs(reader: &IMFSourceReader) -> Option<f64> {
    let pv = unsafe {
        reader
            .GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION)
            .ok()?
    };
    let guard = PropVariantGuard(pv);
    let dur_100ns = propvariant_as_u64(&guard.0)?;
    if dur_100ns == 0 {
        None
    } else {
        Some(dur_100ns as f64 / ONE_SECOND_100NS)
    }
}

fn copy_nv12_from_2d(
    scanline0: *const u8,
    pitch: i32,
    width: u32,
    height: u32,
    pts_secs: f64,
    generation: u64,
    color_range: VideoColorRange,
) -> Option<Nv12Frame> {
    if scanline0.is_null() || pitch == 0 {
        return None;
    }
    let w = (width & !1).max(2) as usize;
    let h = (height & !1).max(2) as usize;
    let uv_h = h / 2;
    let abs_stride = pitch.unsigned_abs() as usize;
    if abs_stride < w {
        return None;
    }

    let mut y_plane = vec![16u8; w * h];
    let mut uv_plane = vec![128u8; w * uv_h];
    // `pbScanline0` points to row 0 in image coordinates; when `pitch < 0` (bottom-up allocation),
    // offsetting by `row * pitch` steps downward in virtual address space row by row.
    let pitch_isize = pitch as isize;
    for row in 0..h {
        let src =
            unsafe { std::slice::from_raw_parts(scanline0.offset(row as isize * pitch_isize), w) };
        y_plane[row * w..(row + 1) * w].copy_from_slice(src);
    }
    let uv_base = unsafe { scanline0.offset(h as isize * pitch_isize) };
    for row in 0..uv_h {
        let src =
            unsafe { std::slice::from_raw_parts(uv_base.offset(row as isize * pitch_isize), w) };
        uv_plane[row * w..(row + 1) * w].copy_from_slice(src);
    }

    Some(Nv12Frame {
        width: w as u32,
        height: h as u32,
        pts_secs,
        generation,
        color_range,
        y_plane,
        uv_plane,
    })
}

fn extract_nv12_from_sample(
    sample: &IMFSample,
    width: u32,
    height: u32,
    default_stride: i32,
    pts_secs: f64,
    generation: u64,
    color_range: VideoColorRange,
) -> Option<Nv12Frame> {
    let media_buf = unsafe { sample.ConvertToContiguousBuffer().ok()? };

    if let Ok(buf_2d) = media_buf.cast::<IMF2DBuffer>() {
        if let Ok((_guard, scanline0, pitch)) = Buffer2DLockGuard::lock(&buf_2d) {
            let effective_pitch = if pitch != 0 { pitch } else { default_stride };
            if let Some(frame) = copy_nv12_from_2d(
                scanline0,
                effective_pitch,
                width,
                height,
                pts_secs,
                generation,
                color_range,
            ) {
                return Some(frame);
            }
        }
    }

    let (_guard, bytes) = BufferLockGuard::lock(&media_buf).ok()?;
    let stride = default_stride.unsigned_abs().max((width & !1).max(2)) as usize;
    let uv_offset = compute_nv12_uv_offset(width, height, stride, bytes.len());
    if uv_offset >= bytes.len() {
        return None;
    }

    Some(Nv12Frame::from_nv12_strided(
        width,
        height,
        &bytes[..uv_offset],
        stride,
        &bytes[uv_offset..],
        stride,
        pts_secs,
        generation,
        color_range,
    ))
}

fn configure_stream_audio_type(
    reader: &IMFSourceReader,
    stream_idx: u32,
) -> Result<(u32, usize, bool), String> {
    let float_mt = unsafe { MFCreateMediaType() }
        .map_err(|err| format!("MFCreateMediaType failed for audio: {err}"))?;
    unsafe {
        float_mt
            .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)
            .map_err(|err| format!("SetGUID(MFMediaType_Audio) failed: {err}"))?;
        float_mt
            .SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_Float)
            .map_err(|err| format!("SetGUID(MFAudioFormat_Float) failed: {err}"))?;
    }

    if unsafe { reader.SetCurrentMediaType(stream_idx, None, &float_mt) }.is_err() {
        let pcm_mt = unsafe { MFCreateMediaType() }
            .map_err(|err| format!("MFCreateMediaType failed for PCM fallback: {err}"))?;
        unsafe {
            pcm_mt
                .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)
                .map_err(|err| format!("SetGUID(MFMediaType_Audio) PCM fallback failed: {err}"))?;
            pcm_mt
                .SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)
                .map_err(|err| format!("SetGUID(MFAudioFormat_PCM) fallback failed: {err}"))?;
            reader
                .SetCurrentMediaType(stream_idx, None, &pcm_mt)
                .map_err(|err| format!("Failed to negotiate PCM audio output: {err}"))?;
        }
    }

    let negotiated = unsafe { reader.GetCurrentMediaType(stream_idx) }
        .map_err(|err| format!("GetCurrentMediaType(audio) failed: {err}"))?;
    read_audio_format_details(&negotiated)
}

/// Active Windows Media Foundation `IMFSourceReader` decoding session producing NV12 frames
/// + resampled 48 kHz stereo PCM into `AudioOutputProcessor` / `MediaClock`.
pub(crate) struct MfVideoSession {
    reader: IMFSourceReader,
    video_stream_idx: u32,
    audio_stream_idx: Option<u32>,
    width: u32,
    height: u32,
    default_stride: i32,
    color_range: VideoColorRange,
    duration_secs: Option<f64>,
    audio_channels: usize,
    audio_is_float: bool,
    audio_resampler: StereoResampler,
    stereo_scratch: Vec<f32>,
    resampled_scratch: Vec<f32>,
    pending_audio: Vec<f32>,
    pending_audio_offset: usize,
    pcm_producer: ringbuf::HeapProd<f32>,
    pending_video: VecDeque<Nv12Frame>,
    silent_frames_pushed: u64,
    seek_preroll_floor_secs: Option<f64>,
    generation: u64,
    video_eof: bool,
    audio_eof: bool,
    eof_signaled: bool,
}

impl MfVideoSession {
    pub(crate) fn open(
        path: &Path,
        generation: u64,
        clock: &MediaClock,
        control: &Arc<AudioCallbackControl>,
        video_queue: &BoundedVideoFrameQueue,
    ) -> Result<Self, String> {
        let mut attrs_opt: Option<IMFAttributes> = None;
        unsafe { MFCreateAttributes(&mut attrs_opt, 2) }
            .map_err(|err| format!("MFCreateAttributes failed: {err}"))?;
        let attrs = attrs_opt.ok_or_else(|| "MFCreateAttributes returned None".to_string())?;
        unsafe {
            attrs
                .SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)
                .map_err(|err| format!("Failed to enable MF video processing: {err}"))?;
            attrs
                .SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)
                .map_err(|err| format!("Failed to enable MF hardware transforms: {err}"))?;
        }

        let wide_path = HSTRING::from(path.as_os_str());
        let reader = unsafe { MFCreateSourceReaderFromURL(&wide_path, &attrs) }.map_err(|err| {
            format!(
                "Windows Media Foundation could not open '{}': {err}",
                path.display()
            )
        })?;

        let (resolved_video, resolved_audio) = find_first_concrete_streams(&reader);
        let video_stream_idx = resolved_video
            .ok_or_else(|| format!("No decodable video stream in '{}'", path.display()))?;

        // Deselect all streams first, then selectively enable first concrete video (+ optional audio).
        unsafe {
            reader
                .SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)
                .map_err(|err| format!("Failed to deselect MF streams: {err}"))?;
            reader
                .SetStreamSelection(video_stream_idx, true)
                .map_err(|err| {
                    format!("No decodable video stream in '{}': {err}", path.display())
                })?;
        }

        let nv12_mt = unsafe { MFCreateMediaType() }
            .map_err(|err| format!("MFCreateMediaType failed for video: {err}"))?;
        unsafe {
            nv12_mt
                .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                .map_err(|err| format!("SetGUID(MFMediaType_Video) failed: {err}"))?;
            nv12_mt
                .SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)
                .map_err(|err| format!("SetGUID(MFVideoFormat_NV12) failed: {err}"))?;
            reader
                .SetCurrentMediaType(video_stream_idx, None, &nv12_mt)
                .map_err(|err| {
                    format!(
                        "Windows Media Foundation failed to configure NV12 decode for '{}': {err}",
                        path.display()
                    )
                })?;
        }

        let negotiated_video = unsafe { reader.GetCurrentMediaType(video_stream_idx) }
            .map_err(|err| format!("GetCurrentMediaType(video) failed: {err}"))?;
        let (width, height, default_stride, color_range) =
            read_video_format_details(&negotiated_video)?;

        let duration_secs = query_duration_secs(&reader);

        let (audio_stream_idx, audio_rate, audio_channels, audio_is_float, audio_eof) =
            if let Some(audio_idx) = resolved_audio
                && unsafe { reader.SetStreamSelection(audio_idx, true) }.is_ok()
            {
                match configure_stream_audio_type(&reader, audio_idx) {
                    Ok((rate, ch, is_float)) => (Some(audio_idx), rate, ch, is_float, false),
                    Err(err) => {
                        warn!(
                            target: "comply::media",
                            path = %path.display(),
                            error = %err,
                            "Disabling incompatible MF audio stream; continuing video-only"
                        );
                        let _ = unsafe { reader.SetStreamSelection(audio_idx, false) };
                        (None, INTERNAL_SAMPLE_RATE, INTERNAL_CHANNELS, true, true)
                    }
                }
            } else {
                (None, INTERNAL_SAMPLE_RATE, INTERNAL_CHANNELS, true, true)
            };

        let (pcm_producer, pcm_consumer) = HeapRb::<f32>::new(PCM_RING_CAPACITY_SAMPLES).split();
        video_queue.flush();
        clock.set_duration_secs(duration_secs);
        clock.set_position_secs(0.0);
        clock.set_decoder_eof(false);
        control.swap_pcm_consumer(pcm_consumer);

        info!(
            target: "comply::media",
            path = %path.display(),
            video_stream_idx,
            ?audio_stream_idx,
            width,
            height,
            default_stride,
            has_audio = audio_stream_idx.is_some(),
            audio_rate,
            audio_channels,
            ?duration_secs,
            "Opened video container via Windows Media Foundation (NV12 GPU pipeline)"
        );

        Ok(Self {
            reader,
            video_stream_idx,
            audio_stream_idx,
            width,
            height,
            default_stride,
            color_range,
            duration_secs,
            audio_channels,
            audio_is_float,
            audio_resampler: StereoResampler::new(audio_rate, INTERNAL_SAMPLE_RATE),
            stereo_scratch: Vec::with_capacity(8192),
            resampled_scratch: Vec::with_capacity(8192),
            pending_audio: Vec::with_capacity(16384),
            pending_audio_offset: 0,
            pcm_producer,
            pending_video: VecDeque::with_capacity(32),
            silent_frames_pushed: 0,
            seek_preroll_floor_secs: None,
            generation,
            video_eof: false,
            audio_eof,
            eof_signaled: false,
        })
    }

    pub(crate) fn is_fully_eof(&self) -> bool {
        self.eof_signaled
    }

    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    pub(crate) fn seek(
        &mut self,
        target_secs: f64,
        generation: u64,
        clock: &MediaClock,
        control: &Arc<AudioCallbackControl>,
        video_queue: &BoundedVideoFrameQueue,
    ) -> Result<(), String> {
        let clamped = match self.duration_secs {
            Some(dur) => target_secs.clamp(0.0, dur),
            None => target_secs.max(0.0),
        };
        let target_100ns = (clamped * ONE_SECOND_100NS).round() as i64;
        let pv = propvariant_from_i64(target_100ns);
        let _guard = PropVariantGuard(pv);

        // SAFETY: `GUID::zeroed()` selects standard 100-ns reference time format in Media Foundation.
        unsafe { self.reader.SetCurrentPosition(&GUID::zeroed(), &_guard.0) }
            .map_err(|err| format!("Media Foundation seek failed: {err}"))?;

        self.audio_resampler.reset();
        self.pending_video.clear();
        self.pending_audio.clear();
        self.pending_audio_offset = 0;
        self.silent_frames_pushed = (clamped * INTERNAL_SAMPLE_RATE as f64) as u64;
        self.seek_preroll_floor_secs = Some((clamped - 0.04).max(0.0));
        self.generation = generation;
        self.video_eof = false;
        self.audio_eof = self.audio_stream_idx.is_none();
        self.eof_signaled = false;
        video_queue.flush();

        let (new_prod, new_cons) = HeapRb::<f32>::new(PCM_RING_CAPACITY_SAMPLES).split();
        self.pcm_producer = new_prod;
        clock.set_decoder_eof(false);
        clock.set_position_secs(clamped);
        control.swap_pcm_consumer(new_cons);
        Ok(())
    }

    /// Runs one incremental decode/pump step. Returns `true` if still active, or `false` once
    /// EOF has been fully pushed and the worker loop may block waiting for commands.
    pub(crate) fn step(
        &mut self,
        clock: &MediaClock,
        video_queue: &BoundedVideoFrameQueue,
    ) -> bool {
        if self.eof_signaled {
            return false;
        }

        // 1. Drain pending audio into the 48 kHz PCM ring buffer.
        if self.pending_audio_offset < self.pending_audio.len() {
            let pushed = self
                .pcm_producer
                .push_slice(&self.pending_audio[self.pending_audio_offset..]);
            self.pending_audio_offset += pushed;
            if self.pending_audio_offset >= self.pending_audio.len() {
                self.pending_audio.clear();
                self.pending_audio_offset = 0;
            }
        }

        // 2. Drain pending NV12 frames into the bounded GPU queue.
        while let Some(front) = self.pending_video.front() {
            if front.generation != clock.generation() {
                self.pending_video.pop_front();
                continue;
            }
            if video_queue.len() < video_queue.capacity() {
                if let Some(frame) = self.pending_video.pop_front() {
                    let _ = video_queue.try_push(frame);
                }
            } else {
                break;
            }
        }

        // 3. For silent (video-only) containers, feed 48 kHz silence so `MediaClock` advances
        //    smoothly at real-time speed.
        if self.audio_stream_idx.is_none() {
            let silence = [0.0_f32; 512 * INTERNAL_CHANNELS];
            let max_frames = self
                .duration_secs
                .map(|d| (d * INTERNAL_SAMPLE_RATE as f64) as u64);
            let allow_more =
                max_frames.is_none_or(|limit| self.silent_frames_pushed < limit) || !self.video_eof;
            if allow_more && self.pcm_producer.vacant_len() >= silence.len() {
                let pushed = self.pcm_producer.push_slice(&silence);
                self.silent_frames_pushed = self
                    .silent_frames_pushed
                    .saturating_add((pushed / INTERNAL_CHANNELS) as u64);
            }
        }

        // 4. Signal EOF once every active stream ended and our local audio backlog is flushed.
        if self.video_eof && self.audio_eof && self.pending_audio_offset >= self.pending_audio.len()
        {
            self.eof_signaled = true;
            if clock.generation() == self.generation {
                clock.set_decoder_eof(true);
            }
            return false;
        }

        // 5. Backpressure: wait briefly if queues are full so RAM stays bounded while commands
        //    (`Stop`/`Seek`/`Shutdown`) remain responsive within ~2 ms.
        let pending_audio_rem = self
            .pending_audio
            .len()
            .saturating_sub(self.pending_audio_offset);
        if (self.pending_video.len() >= MAX_PENDING_VIDEO_FRAMES || self.video_eof)
            && (pending_audio_rem > 4096
                || self.audio_stream_idx.is_none()
                || self.pcm_producer.occupied_len() >= (INTERNAL_SAMPLE_RATE as usize / 2))
        {
            thread::sleep(Duration::from_millis(2));
            return true;
        }

        // Don't pull unbounded ReadSample ahead if audio queue is already well stocked and video is full.
        if self.pending_video.len() >= MAX_PENDING_VIDEO_FRAMES
            && self.pcm_producer.occupied_len() >= (INTERNAL_SAMPLE_RATE as usize / 2)
        {
            thread::sleep(Duration::from_millis(2));
            return true;
        }

        // 6. Pull the next demuxed + decoded sample from Media Foundation.
        let mut actual_stream: u32 = 0;
        let mut flags: u32 = 0;
        let mut timestamp_100ns: i64 = 0;
        let mut sample_opt: Option<IMFSample> = None;

        let read_res = unsafe {
            self.reader.ReadSample(
                MF_SOURCE_READER_ANY_STREAM.0 as u32,
                0,
                Some(&mut actual_stream),
                Some(&mut flags),
                Some(&mut timestamp_100ns),
                Some(&mut sample_opt),
            )
        };

        if let Err(err) = read_res {
            warn!(
                target: "comply::media",
                error = %err,
                "Media Foundation ReadSample failed; marking EOF"
            );
            self.video_eof = true;
            self.audio_eof = true;
            return true;
        }

        if (flags & MF_SOURCE_READERF_ERROR.0 as u32) != 0 {
            warn!(target: "comply::media", stream = actual_stream, "Media Foundation reported stream error flag");
            if Some(actual_stream) == self.audio_stream_idx {
                self.audio_eof = true;
            } else {
                self.video_eof = true;
            }
            return true;
        }

        if (flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32) != 0 {
            if let Ok(mt) = unsafe { self.reader.GetCurrentMediaType(actual_stream) } {
                if self.audio_stream_idx == Some(actual_stream)
                    || actual_stream == MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32
                {
                    if let Ok((rate, ch, is_float)) = read_audio_format_details(&mt) {
                        self.audio_channels = ch;
                        self.audio_is_float = is_float;
                        self.audio_resampler = StereoResampler::new(rate, INTERNAL_SAMPLE_RATE);
                    }
                } else if let Ok((w, h, stride, range)) = read_video_format_details(&mt) {
                    self.video_stream_idx = actual_stream;
                    self.width = w;
                    self.height = h;
                    self.default_stride = stride;
                    self.color_range = range;
                }
            }
        }

        if (flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32) != 0 {
            if self.audio_stream_idx == Some(actual_stream)
                || actual_stream == MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32
            {
                self.audio_eof = true;
            } else {
                self.video_eof = true;
            }
        }

        if (flags & MF_SOURCE_READERF_STREAMTICK.0 as u32) != 0 {
            return true;
        }

        let Some(sample) = sample_opt else {
            return true;
        };

        let sample_time_100ns = unsafe { sample.GetSampleTime() }.unwrap_or(timestamp_100ns);
        let pts_secs = (sample_time_100ns as f64 / ONE_SECOND_100NS).max(0.0);

        // Identify whether sample belongs to audio or video stream.
        let is_audio = self.audio_stream_idx == Some(actual_stream);
        if is_audio {
            if self
                .seek_preroll_floor_secs
                .is_some_and(|floor| pts_secs + 0.02 < floor)
            {
                return true;
            }
            self.process_audio_sample(&sample);
        } else {
            // Rebind concrete video stream index if initially opened via FIRST_VIDEO_STREAM sentinel.
            if self.video_stream_idx == MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32 {
                self.video_stream_idx = actual_stream;
            }
            if self
                .seek_preroll_floor_secs
                .is_some_and(|floor| pts_secs < floor)
            {
                return true;
            }
            if let Some(frame) = extract_nv12_from_sample(
                &sample,
                self.width,
                self.height,
                self.default_stride,
                pts_secs,
                self.generation,
                self.color_range,
            ) {
                self.pending_video.push_back(frame);
            }
        }

        true
    }

    fn process_audio_sample(&mut self, sample: &IMFSample) {
        let Ok(media_buf) = (unsafe { sample.ConvertToContiguousBuffer() }) else {
            return;
        };
        let Ok((_guard, bytes)) = BufferLockGuard::lock(&media_buf) else {
            return;
        };

        if self.audio_is_float {
            let sample_count = bytes.len() / 4;
            let mut f32_samples = Vec::with_capacity(sample_count);
            for chunk in bytes.chunks_exact(4) {
                f32_samples.push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
            }
            mix_f32_channels_to_stereo(&f32_samples, self.audio_channels, &mut self.stereo_scratch);
        } else {
            let sample_count = bytes.len() / 2;
            let mut i16_samples = Vec::with_capacity(sample_count);
            for chunk in bytes.chunks_exact(2) {
                i16_samples.push(i16::from_le_bytes([chunk[0], chunk[1]]));
            }
            mix_i16_channels_to_stereo(&i16_samples, self.audio_channels, &mut self.stereo_scratch);
        }

        if self.stereo_scratch.is_empty() {
            return;
        }

        self.resampled_scratch.clear();
        self.audio_resampler.process_interleaved(
            &self.stereo_scratch,
            2,
            &mut self.resampled_scratch,
        );
        if self.resampled_scratch.is_empty() {
            return;
        }

        if self.pending_audio_offset >= self.pending_audio.len() {
            self.pending_audio.clear();
            self.pending_audio_offset = 0;
        }
        let pushed = if self.pending_audio.is_empty() {
            self.pcm_producer.push_slice(&self.resampled_scratch)
        } else {
            0
        };
        if pushed < self.resampled_scratch.len() {
            self.pending_audio
                .extend_from_slice(&self.resampled_scratch[pushed..]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compute_nv12_uv_offset_handles_tight_and_dxva_aligned_surfaces() {
        // Tight 1920x1080 NV12 -> Y offset is exact 1920 * 1080.
        let w: u32 = 1920;
        let h: u32 = 1080;
        let stride: usize = 1920;
        let tight_len = stride * (h as usize) * 3 / 2;
        assert_eq!(
            compute_nv12_uv_offset(w, h, stride, tight_len),
            stride * (h as usize)
        );

        // DXVA hardware decoder padded 1080 -> 1088 lines.
        let aligned_h: usize = 1088;
        let dxva_len = stride * aligned_h * 3 / 2;
        assert_eq!(
            compute_nv12_uv_offset(w, h, stride, dxva_len),
            stride * aligned_h
        );

        // Truncated buffer safely clamps inside length.
        assert_eq!(compute_nv12_uv_offset(64, 48, 64, 512), 512);
    }

    #[test]
    fn channel_mixing_handles_mono_stereo_surround_and_non_finite() {
        let mut out = Vec::new();
        mix_f32_channels_to_stereo(&[0.25, f32::NAN, -0.5], 1, &mut out);
        assert_eq!(out, vec![0.25, 0.25, 0.0, 0.0, -0.5, -0.5]);

        mix_f32_channels_to_stereo(&[0.4, -0.3, f32::INFINITY, 0.2], 2, &mut out);
        assert_eq!(out, vec![0.4, -0.3, 0.0, 0.2]);

        // 5.1 frame: FL=0.2, FR=0.1, FC=0.5, LFE=0.9 (ignored), BL=0.2, BR=0.4
        mix_f32_channels_to_stereo(&[0.2, 0.1, 0.5, 0.9, 0.2, 0.4], 6, &mut out);
        assert_eq!(out.len(), 2);
        assert!((out[0] - (0.2 + 0.5 * 0.707_106_77 + 0.1)).abs() < 1e-4);
        assert!((out[1] - (0.1 + 0.5 * 0.707_106_77 + 0.2)).abs() < 1e-4);

        mix_i16_channels_to_stereo(&[16384, -16384], 1, &mut out);
        assert_eq!(out.len(), 4);
        assert!((out[0] - 0.5).abs() < 1e-4);
        assert!((out[2] + 0.5).abs() < 1e-4);
    }

    /// Helper generating a 1-second 64x48 30 fps H.264 + 48 kHz 440 Hz stereo AAC `.mp4` natively
    /// via Windows Media Foundation `IMFSinkWriter` (zero external `ffmpeg.exe` required).
    fn generate_test_mp4_via_mf(path: &Path) -> Result<(), String> {
        use std::f32::consts::TAU;
        use windows::Win32::Media::MediaFoundation::{
            MF_MT_AUDIO_AVG_BYTES_PER_SECOND, MF_MT_AUDIO_BITS_PER_SAMPLE,
            MF_MT_AUDIO_BLOCK_ALIGNMENT, MF_MT_AVG_BITRATE, MF_MT_FRAME_RATE, MF_MT_INTERLACE_MODE,
            MF_MT_PIXEL_ASPECT_RATIO, MFAudioFormat_AAC, MFCreateMemoryBuffer, MFCreateSample,
            MFCreateSinkWriterFromURL, MFVideoFormat_H264, MFVideoInterlace_Progressive,
        };

        let _runtime = MfRuntimeGuard::init()?;
        let wide_path = HSTRING::from(path.as_os_str());
        let writer = unsafe { MFCreateSinkWriterFromURL(&wide_path, None, None) }
            .map_err(|e| format!("MFCreateSinkWriterFromURL failed: {e}"))?;

        const W: u32 = 64;
        const H: u32 = 48;
        const FPS: u32 = 30;

        // Output video stream: H.264
        let out_vmt = unsafe { MFCreateMediaType() }.map_err(|e| format!("{e}"))?;
        unsafe {
            out_vmt
                .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                .map_err(|e| format!("{e}"))?;
            out_vmt
                .SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)
                .map_err(|e| format!("{e}"))?;
            out_vmt
                .SetUINT32(&MF_MT_AVG_BITRATE, 250_000)
                .map_err(|e| format!("{e}"))?;
            out_vmt
                .SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)
                .map_err(|e| format!("{e}"))?;
            out_vmt
                .SetUINT64(&MF_MT_FRAME_SIZE, ((W as u64) << 32) | (H as u64))
                .map_err(|e| format!("{e}"))?;
            out_vmt
                .SetUINT64(&MF_MT_FRAME_RATE, ((FPS as u64) << 32) | 1u64)
                .map_err(|e| format!("{e}"))?;
            out_vmt
                .SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1u64 << 32) | 1u64)
                .map_err(|e| format!("{e}"))?;
        }
        let video_stream =
            unsafe { writer.AddStream(&out_vmt) }.map_err(|e| format!("AddStream(video): {e}"))?;

        let in_vmt = unsafe { MFCreateMediaType() }.map_err(|e| format!("{e}"))?;
        unsafe {
            in_vmt
                .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                .map_err(|e| format!("{e}"))?;
            in_vmt
                .SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)
                .map_err(|e| format!("{e}"))?;
            in_vmt
                .SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)
                .map_err(|e| format!("{e}"))?;
            in_vmt
                .SetUINT64(&MF_MT_FRAME_SIZE, ((W as u64) << 32) | (H as u64))
                .map_err(|e| format!("{e}"))?;
            in_vmt
                .SetUINT64(&MF_MT_FRAME_RATE, ((FPS as u64) << 32) | 1u64)
                .map_err(|e| format!("{e}"))?;
            in_vmt
                .SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1u64 << 32) | 1u64)
                .map_err(|e| format!("{e}"))?;
            writer
                .SetInputMediaType(video_stream, &in_vmt, None)
                .map_err(|e| format!("SetInputMediaType(video): {e}"))?;
        }

        // Output audio stream: AAC 48 kHz stereo
        let out_amt = unsafe { MFCreateMediaType() }.map_err(|e| format!("{e}"))?;
        unsafe {
            out_amt
                .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)
                .map_err(|e| format!("{e}"))?;
            out_amt
                .SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_AAC)
                .map_err(|e| format!("{e}"))?;
            out_amt
                .SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, 48_000)
                .map_err(|e| format!("{e}"))?;
            out_amt
                .SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)
                .map_err(|e| format!("{e}"))?;
            out_amt
                .SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)
                .map_err(|e| format!("{e}"))?;
            out_amt
                .SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 16_000)
                .map_err(|e| format!("{e}"))?;
        }
        let audio_stream =
            unsafe { writer.AddStream(&out_amt) }.map_err(|e| format!("AddStream(audio): {e}"))?;

        let in_amt = unsafe { MFCreateMediaType() }.map_err(|e| format!("{e}"))?;
        unsafe {
            in_amt
                .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)
                .map_err(|e| format!("{e}"))?;
            in_amt
                .SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)
                .map_err(|e| format!("{e}"))?;
            in_amt
                .SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, 48_000)
                .map_err(|e| format!("{e}"))?;
            in_amt
                .SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)
                .map_err(|e| format!("{e}"))?;
            in_amt
                .SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)
                .map_err(|e| format!("{e}"))?;
            in_amt
                .SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4)
                .map_err(|e| format!("{e}"))?;
            in_amt
                .SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 48_000 * 4)
                .map_err(|e| format!("{e}"))?;
            writer
                .SetInputMediaType(audio_stream, &in_amt, None)
                .map_err(|e| format!("SetInputMediaType(audio): {e}"))?;
        }

        unsafe { writer.BeginWriting() }.map_err(|e| format!("BeginWriting: {e}"))?;

        // Write 30 video frames (1.0s)
        let frame_dur_100ns = 10_000_000i64 / FPS as i64;
        let nv12_size = (W * H * 3 / 2) as usize;
        for f in 0..30i64 {
            let sample = unsafe { MFCreateSample() }.map_err(|e| format!("{e}"))?;
            let buf =
                unsafe { MFCreateMemoryBuffer(nv12_size as u32) }.map_err(|e| format!("{e}"))?;
            {
                let mut ptr: *mut u8 = std::ptr::null_mut();
                unsafe { buf.Lock(&mut ptr, None, None) }.map_err(|e| format!("{e}"))?;
                let slice = unsafe { std::slice::from_raw_parts_mut(ptr, nv12_size) };
                let y_len = (W * H) as usize;
                let luma = (40 + (f * 5) as u8).min(220);
                slice[..y_len].fill(luma);
                slice[y_len..].fill(128);
                unsafe { buf.Unlock() }.map_err(|e| format!("{e}"))?;
                unsafe { buf.SetCurrentLength(nv12_size as u32) }.map_err(|e| format!("{e}"))?;
            }
            unsafe {
                sample.AddBuffer(&buf).map_err(|e| format!("{e}"))?;
                sample
                    .SetSampleTime(f * frame_dur_100ns)
                    .map_err(|e| format!("{e}"))?;
                sample
                    .SetSampleDuration(frame_dur_100ns)
                    .map_err(|e| format!("{e}"))?;
                writer
                    .WriteSample(video_stream, &sample)
                    .map_err(|e| format!("WriteSample(video): {e}"))?;
            }
        }

        // Write 1.0s of 440 Hz stereo 16-bit PCM (in 1024-frame chunks)
        let mut frame_cursor = 0usize;
        let total_audio_frames = 48_000usize;
        while frame_cursor < total_audio_frames {
            let chunk_frames = (total_audio_frames - frame_cursor).min(1024);
            let byte_len = chunk_frames * 4;
            let sample = unsafe { MFCreateSample() }.map_err(|e| format!("{e}"))?;
            let buf =
                unsafe { MFCreateMemoryBuffer(byte_len as u32) }.map_err(|e| format!("{e}"))?;
            {
                let mut ptr: *mut u8 = std::ptr::null_mut();
                unsafe { buf.Lock(&mut ptr, None, None) }.map_err(|e| format!("{e}"))?;
                let slice = unsafe { std::slice::from_raw_parts_mut(ptr, byte_len) };
                for i in 0..chunk_frames {
                    let t = (frame_cursor + i) as f32 / 48_000.0;
                    let s = ((TAU * 440.0 * t).sin() * 16_000.0) as i16;
                    let le = s.to_le_bytes();
                    slice[i * 4..i * 4 + 2].copy_from_slice(&le);
                    slice[i * 4 + 2..i * 4 + 4].copy_from_slice(&le);
                }
                unsafe { buf.Unlock() }.map_err(|e| format!("{e}"))?;
                unsafe { buf.SetCurrentLength(byte_len as u32) }.map_err(|e| format!("{e}"))?;
            }
            let ts_100ns = (frame_cursor as i64 * 10_000_000) / 48_000;
            let dur_100ns = (chunk_frames as i64 * 10_000_000) / 48_000;
            unsafe {
                sample.AddBuffer(&buf).map_err(|e| format!("{e}"))?;
                sample.SetSampleTime(ts_100ns).map_err(|e| format!("{e}"))?;
                sample
                    .SetSampleDuration(dur_100ns)
                    .map_err(|e| format!("{e}"))?;
                writer
                    .WriteSample(audio_stream, &sample)
                    .map_err(|e| format!("WriteSample(audio): {e}"))?;
            }
            frame_cursor += chunk_frames;
        }

        unsafe { writer.Finalize() }.map_err(|e| format!("Finalize: {e}"))?;
        Ok(())
    }

    #[test]
    fn windows_mf_decodes_mp4_nv12_audio_seeks_reaches_eof_and_releases_file_lock() {
        use crate::audio_output::AudioOutputProcessor;
        use crate::clock::PlaybackState;
        use crate::video_decoder::{
            VideoBackendPreference, VideoDecoderCommand, VideoDecoderWorker,
        };
        use crate::video_frame::{
            AV_SYNC_TOLERANCE_SECS, VIDEO_FRAME_QUEUE_CAPACITY, VideoSyncPop,
        };

        let dir = tempfile::tempdir().expect("tempdir");
        let mp4_path = dir.path().join("mf_synthetic_test.mp4");

        if generate_test_mp4_via_mf(&mp4_path).is_err() {
            // Fallback to CLI generator if running on Windows Server/Container without H264 MFT encoder.
            let status = std::process::Command::new("ffmpeg")
                .args([
                    "-y",
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    "testsrc=duration=1.0:size=64x48:rate=30",
                    "-f",
                    "lavfi",
                    "-i",
                    "sine=frequency=440:sample_rate=48000:duration=1.0",
                    "-pix_fmt",
                    "yuv420p",
                    "-c:v",
                    "libx264",
                    "-preset",
                    "ultrafast",
                    "-c:a",
                    "aac",
                    "-ac",
                    "2",
                ])
                .arg(&mp4_path)
                .status();
            let Ok(st) = status else {
                return;
            };
            if !st.success() || !mp4_path.is_file() {
                return;
            }
        }

        let clock = MediaClock::new(INTERNAL_SAMPLE_RATE);
        let control = Arc::new(AudioCallbackControl::new());
        let video_queue = BoundedVideoFrameQueue::new(VIDEO_FRAME_QUEUE_CAPACITY);

        let (_dummy_prod, dummy_cons) = HeapRb::<f32>::new(64).split();
        let (tap_prod, _tap_cons) = HeapRb::<f32>::new(48_000 * INTERNAL_CHANNELS).split();
        let mut processor =
            AudioOutputProcessor::new(dummy_cons, tap_prod, clock.clone(), Arc::clone(&control));

        let worker = VideoDecoderWorker::spawn_with_backend(
            video_queue.clone(),
            clock.clone(),
            Arc::clone(&control),
            VideoBackendPreference::WindowsMf,
        );

        let gen_id = clock.bump_generation();
        worker.send(VideoDecoderCommand::Load {
            path: mp4_path.clone(),
            autoplay: true,
            generation: gen_id,
        });

        let mut audio_out = vec![0.0_f32; 1024 * INTERNAL_CHANNELS];
        let mut received_video_frames = 0usize;
        let mut max_audio_peak = 0.0_f32;

        for _ in 0..150 {
            processor.render_stereo_48k(&mut audio_out);
            for &s in &audio_out {
                max_audio_peak = max_audio_peak.max(s.abs());
            }

            let pts = clock.position_secs();
            if let VideoSyncPop::Present { frame, .. } = video_queue.pop_for_pts(pts, gen_id) {
                assert_eq!(frame.width, 64);
                assert_eq!(frame.height, 48);
                assert_eq!(frame.y_plane.len(), 64 * 48);
                assert_eq!(frame.uv_plane.len(), 64 * 24);
                received_video_frames += 1;
            }

            if received_video_frames >= 5 && max_audio_peak > 0.05 {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }

        assert!(
            received_video_frames >= 5,
            "expected decoded NV12 frames via Windows Media Foundation; got {received_video_frames}, err={:?}",
            worker.take_last_error()
        );
        assert!(
            max_audio_peak > 0.05,
            "expected audible 440 Hz stereo PCM via MF; peak={max_audio_peak}"
        );
        assert!(
            clock.position_secs() > 0.05,
            "MediaClock should advance during MF playback; pos={}",
            clock.position_secs()
        );
        assert_eq!(
            worker.active_backend_name().as_deref(),
            Some("Windows Media Foundation")
        );

        // Seek to 0.50s and verify prompt recovery within AV_SYNC_TOLERANCE_SECS window.
        let seek_gen = clock.bump_generation();
        video_queue.flush();
        worker.send(VideoDecoderCommand::Seek {
            target_secs: 0.50,
            generation: seek_gen,
        });
        let mut got_seeked_frame = false;
        for _ in 0..120 {
            processor.render_stereo_48k(&mut audio_out);
            let pts = clock.position_secs();
            if let VideoSyncPop::Present { frame, .. } = video_queue.pop_for_pts(pts, seek_gen) {
                assert!(
                    frame.pts_secs >= 0.45 - AV_SYNC_TOLERANCE_SECS,
                    "seeked frame PTS should be >= ~0.45s, got {}",
                    frame.pts_secs
                );
                got_seeked_frame = true;
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        assert!(got_seeked_frame, "expected seeked NV12 frame after MF seek");

        // Advance to natural EOF.
        let mut reached_ended = false;
        for _ in 0..120 {
            processor.render_stereo_48k(&mut audio_out);
            if clock.state() == PlaybackState::Ended {
                reached_ended = true;
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert!(
            reached_ended,
            "expected MF playback to reach PlaybackState::Ended cleanly at EOF"
        );

        // Verify Stop immediately drops IMFSourceReader so Windows file lock is released.
        let stop_gen = clock.bump_generation();
        worker.send(VideoDecoderCommand::Stop {
            generation: stop_gen,
        });
        let mut removed = false;
        for _ in 0..40 {
            if std::fs::remove_file(&mp4_path).is_ok() {
                removed = true;
                break;
            }
            thread::sleep(Duration::from_millis(15));
        }
        assert!(
            removed,
            "expected Windows file lock on MP4 to be released promptly after Stop"
        );
    }

    #[test]
    fn windows_mf_invalid_file_reports_clear_error_without_panicking() {
        use crate::clock::PlaybackState;
        use crate::video_decoder::{
            VideoBackendPreference, VideoDecoderCommand, VideoDecoderWorker,
        };
        use crate::video_frame::VIDEO_FRAME_QUEUE_CAPACITY;

        let dir = tempfile::tempdir().expect("tempdir");
        let bad_path = dir.path().join("not_a_real_video.mp4");
        std::fs::write(&bad_path, b"corrupt-non-mp4-bytes").expect("write");

        let clock = MediaClock::new(INTERNAL_SAMPLE_RATE);
        let control = Arc::new(AudioCallbackControl::new());
        let video_queue = BoundedVideoFrameQueue::new(VIDEO_FRAME_QUEUE_CAPACITY);

        let worker = VideoDecoderWorker::spawn_with_backend(
            video_queue,
            clock.clone(),
            control,
            VideoBackendPreference::WindowsMf,
        );

        let gen_id = clock.bump_generation();
        worker.send(VideoDecoderCommand::Load {
            path: bad_path,
            autoplay: true,
            generation: gen_id,
        });

        let mut err = None;
        for _ in 0..100 {
            if let Some(msg) = worker.take_last_error() {
                err = Some(msg);
                break;
            }
            thread::sleep(Duration::from_millis(15));
        }
        let msg = err.expect("expected MF load failure message");
        assert!(
            msg.contains("Windows Media Foundation"),
            "expected actionable MF error, got: {msg}"
        );
        assert_eq!(clock.state(), PlaybackState::Error);
    }
}
