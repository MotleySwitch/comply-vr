use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use bevy::ecs::resource::Resource;

/// Bounded capacity of the decoder -> render NV12 frame queue (keeps memory tight even at 4K).
pub const VIDEO_FRAME_QUEUE_CAPACITY: usize = 3;

/// Maximum target A/V sync drift tolerance in seconds (`20ms`).
pub const AV_SYNC_TOLERANCE_SECS: f64 = 0.020;

/// Lookahead window (seconds) allowing presentation up to half a 60 fps frame early.
const PRESENT_LEAD_SECS: f64 = 0.008;

/// YUV signal range for BT.709 GPU conversion (`yuv_video.wgsl`).
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Default)]
pub enum VideoColorRange {
    /// Standard studio/TV swing (`Y: 16..=235`, `UV: 16..=240`) used by most MP4/MKV/WebM videos.
    #[default]
    LimitedBt709,
    /// Full-range 0..=255 BT.709 encoding.
    FullBt709,
}

impl VideoColorRange {
    pub const fn as_shader_flag(self) -> f32 {
        match self {
            Self::LimitedBt709 => 0.0,
            Self::FullBt709 => 1.0,
        }
    }
}

/// Decoded video frame stored as tightly packed NV12 planes ready for direct GPU upload:
/// - `y_plane`: `width * height` bytes (`TextureFormat::R8Unorm`)
/// - `uv_plane`: `(width / 2) * (height / 2) * 2` bytes (`TextureFormat::Rg8Unorm`, interleaved U/V)
#[derive(Debug, Clone)]
pub struct Nv12Frame {
    pub width: u32,
    pub height: u32,
    pub pts_secs: f64,
    pub generation: u64,
    pub color_range: VideoColorRange,
    pub y_plane: Vec<u8>,
    pub uv_plane: Vec<u8>,
}

impl Nv12Frame {
    /// Packs a strided NV12 frame (as emitted by FFmpeg `swscale`) into tight GPU-uploadable buffers.
    #[allow(clippy::too_many_arguments)]
    pub fn from_nv12_strided(
        width: u32,
        height: u32,
        y_data: &[u8],
        y_stride: usize,
        uv_data: &[u8],
        uv_stride: usize,
        pts_secs: f64,
        generation: u64,
        color_range: VideoColorRange,
    ) -> Self {
        let w = (width & !1).max(2) as usize;
        let h = (height & !1).max(2) as usize;
        let uv_h = h / 2;

        let mut y_plane = vec![16u8; w * h];
        for row in 0..h {
            let src_start = row * y_stride;
            let src_end = (src_start + w).min(y_data.len());
            if src_start < src_end {
                let copy_len = src_end - src_start;
                y_plane[row * w..row * w + copy_len].copy_from_slice(&y_data[src_start..src_end]);
            }
        }

        let mut uv_plane = vec![128u8; w * uv_h];
        for row in 0..uv_h {
            let src_start = row * uv_stride;
            let src_end = (src_start + w).min(uv_data.len());
            if src_start < src_end {
                let copy_len = src_end - src_start;
                uv_plane[row * w..row * w + copy_len]
                    .copy_from_slice(&uv_data[src_start..src_end]);
            }
        }

        Self {
            width: w as u32,
            height: h as u32,
            pts_secs,
            generation,
            color_range,
            y_plane,
            uv_plane,
        }
    }

    /// Converts a planar `YUV420P` frame (separate Y, U, V planes) directly into packed `NV12`.
    #[allow(clippy::too_many_arguments)]
    pub fn from_yuv420p_strided(
        width: u32,
        height: u32,
        y_data: &[u8],
        y_stride: usize,
        u_data: &[u8],
        u_stride: usize,
        v_data: &[u8],
        v_stride: usize,
        pts_secs: f64,
        generation: u64,
        color_range: VideoColorRange,
    ) -> Self {
        let w = (width & !1).max(2) as usize;
        let h = (height & !1).max(2) as usize;
        let uv_w = w / 2;
        let uv_h = h / 2;

        let mut y_plane = vec![16u8; w * h];
        for row in 0..h {
            let src_start = row * y_stride;
            let src_end = (src_start + w).min(y_data.len());
            if src_start < src_end {
                let copy_len = src_end - src_start;
                y_plane[row * w..row * w + copy_len].copy_from_slice(&y_data[src_start..src_end]);
            }
        }

        let mut uv_plane = vec![128u8; w * uv_h];
        for row in 0..uv_h {
            let u_row = row * u_stride;
            let v_row = row * v_stride;
            let dst_row = row * w;
            for col in 0..uv_w {
                let u = u_data.get(u_row + col).copied().unwrap_or(128);
                let v = v_data.get(v_row + col).copied().unwrap_or(128);
                uv_plane[dst_row + col * 2] = u;
                uv_plane[dst_row + col * 2 + 1] = v;
            }
        }

        Self {
            width: w as u32,
            height: h as u32,
            pts_secs,
            generation,
            color_range,
            y_plane,
            uv_plane,
        }
    }

    /// Generates a solid-color BT.709 NV12 test frame from an 8-bit RGB triplet.
    pub fn solid_rgb_bt709(
        width: u32,
        height: u32,
        rgb: [u8; 3],
        color_range: VideoColorRange,
        pts_secs: f64,
        generation: u64,
    ) -> Self {
        let w = (width & !1).max(2) as usize;
        let h = (height & !1).max(2) as usize;
        let r = rgb[0] as f32 / 255.0;
        let g = rgb[1] as f32 / 255.0;
        let b = rgb[2] as f32 / 255.0;

        // ITU-R BT.709 luma & chroma equations (Kr = 0.2126, Kb = 0.0722).
        let y_f = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        let cb_f = (b - y_f) / 1.8556; // -0.5..=0.5
        let cr_f = (r - y_f) / 1.5748; // -0.5..=0.5

        let (y_u8, u_u8, v_u8) = match color_range {
            VideoColorRange::LimitedBt709 => (
                (16.0 + 219.0 * y_f).round().clamp(16.0, 235.0) as u8,
                (128.0 + 224.0 * cb_f).round().clamp(16.0, 240.0) as u8,
                (128.0 + 224.0 * cr_f).round().clamp(16.0, 240.0) as u8,
            ),
            VideoColorRange::FullBt709 => (
                (255.0 * y_f).round().clamp(0.0, 255.0) as u8,
                (128.0 + 255.0 * cb_f).round().clamp(0.0, 255.0) as u8,
                (128.0 + 255.0 * cr_f).round().clamp(0.0, 255.0) as u8,
            ),
        };

        let y_plane = vec![y_u8; w * h];
        let uv_pairs = (w / 2) * (h / 2);
        let mut uv_plane = Vec::with_capacity(uv_pairs * 2);
        for _ in 0..uv_pairs {
            uv_plane.push(u_u8);
            uv_plane.push(v_u8);
        }

        Self {
            width: w as u32,
            height: h as u32,
            pts_secs,
            generation,
            color_range,
            y_plane,
            uv_plane,
        }
    }
}

/// Outcome of polling [`BoundedVideoFrameQueue`] against `MediaClock` PTS.
#[derive(Debug)]
pub enum VideoSyncPop {
    /// Ready to upload and display on this frame (with number of older stale frames dropped).
    Present {
        frame: Nv12Frame,
        dropped_frames: u32,
    },
    /// Next queued frame's PTS is still ahead of `MediaClock`; keep displaying current frame.
    WaitForPts,
    /// Queue is currently empty.
    Empty,
}

struct QueueInner {
    capacity: usize,
    frames: Mutex<VecDeque<Nv12Frame>>,
    not_full: Condvar,
    total_dropped: AtomicU64,
}

/// Thread-safe bounded NV12 frame queue (default capacity = 3) with PTS-driven frame-drop catchup
/// and instant generation-based seek/load flushing.
#[derive(Clone)]
pub struct BoundedVideoFrameQueue {
    inner: Arc<QueueInner>,
}

impl Default for BoundedVideoFrameQueue {
    fn default() -> Self {
        Self::new(VIDEO_FRAME_QUEUE_CAPACITY)
    }
}

impl BoundedVideoFrameQueue {
    pub fn new(capacity: usize) -> Self {
        let cap = capacity.max(1);
        Self {
            inner: Arc::new(QueueInner {
                capacity: cap,
                frames: Mutex::new(VecDeque::with_capacity(cap)),
                not_full: Condvar::new(),
                total_dropped: AtomicU64::new(0),
            }),
        }
    }

    pub fn capacity(&self) -> usize {
        self.inner.capacity
    }

    pub fn len(&self) -> usize {
        self.inner
            .frames
            .lock()
            .map(|q| q.len())
            .unwrap_or(0)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn total_dropped_frames(&self) -> u64 {
        self.inner.total_dropped.load(Ordering::Acquire)
    }

    /// Non-blocking push (returns `false` when full).
    pub fn try_push(&self, frame: Nv12Frame) -> bool {
        let Ok(mut q) = self.inner.frames.lock() else {
            return false;
        };
        if q.len() >= self.inner.capacity {
            return false;
        }
        q.push_back(frame);
        true
    }

    /// Blocking push for the background decoder thread. Aborts cleanly if `shutdown` triggers
    /// or the stream `generation` changes mid-wait (seek/load/stop).
    pub fn push_blocking(
        &self,
        frame: Nv12Frame,
        current_generation: &dyn Fn() -> u64,
        shutdown: &AtomicBool,
    ) -> bool {
        let Ok(mut q) = self.inner.frames.lock() else {
            return false;
        };

        while q.len() >= self.inner.capacity {
            if shutdown.load(Ordering::Acquire) || current_generation() != frame.generation {
                return false;
            }
            let (guard, _) = match self
                .inner
                .not_full
                .wait_timeout(q, Duration::from_millis(2))
            {
                Ok(res) => res,
                Err(_) => return false,
            };
            q = guard;
        }

        if shutdown.load(Ordering::Acquire) || current_generation() != frame.generation {
            return false;
        }

        q.push_back(frame);
        true
    }

    /// Immediately clears all queued frames (called on Seek, Load, Stop, or Emergency Eject).
    pub fn flush(&self) {
        if let Ok(mut q) = self.inner.frames.lock() {
            q.clear();
            self.inner.not_full.notify_all();
        }
    }

    /// Non-blocking PTS-synchronized frame selection for Bevy's `ComplySet::MediaSync` system.
    ///
    /// - Purges stale frames from prior seek/load generations immediately.
    /// - Drops behind-schedule frames automatically when a newer frame is already due (`<= clock_pts_secs`).
    /// - Holds early frames until `MediaClock` reaches `frame.pts_secs - PRESENT_LEAD_SECS`.
    pub fn pop_for_pts(&self, clock_pts_secs: f64, expected_generation: u64) -> VideoSyncPop {
        let Ok(mut q) = self.inner.frames.lock() else {
            return VideoSyncPop::Empty;
        };

        // 1. Purge any stale frames from prior generation.
        let mut popped_any = false;
        while let Some(front) = q.front() {
            if front.generation != expected_generation {
                q.pop_front();
                popped_any = true;
            } else {
                break;
            }
        }

        if q.is_empty() {
            if popped_any {
                self.inner.not_full.notify_all();
            }
            return VideoSyncPop::Empty;
        }

        // 2. Drop outdated frames if a newer queued frame is already due at `clock_pts_secs`.
        let mut dropped: u32 = 0;
        while q.len() >= 2 {
            let next_due = q
                .get(1)
                .is_some_and(|next| next.generation == expected_generation && next.pts_secs <= clock_pts_secs);
            if next_due {
                q.pop_front();
                dropped += 1;
                popped_any = true;
            } else {
                break;
            }
        }

        if dropped > 0 {
            self.inner
                .total_dropped
                .fetch_add(dropped as u64, Ordering::AcqRel);
        }

        // 3. Present front frame if due (within half-frame lead), otherwise wait for MediaClock.
        let ready = q
            .front()
            .is_some_and(|f| f.pts_secs <= clock_pts_secs + PRESENT_LEAD_SECS);
        if ready {
            let frame = q.pop_front().expect("checked non-empty");
            self.inner.not_full.notify_all();
            VideoSyncPop::Present {
                frame,
                dropped_frames: dropped,
            }
        } else {
            if popped_any {
                self.inner.not_full.notify_all();
            }
            VideoSyncPop::WaitForPts
        }
    }
}

/// Bevy resource exposing the bounded NV12 video frame queue to `comply_visuals`.
#[derive(Resource, Clone, Default)]
pub struct VideoFrameChannel {
    pub queue: BoundedVideoFrameQueue,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::{INTERNAL_SAMPLE_RATE, MediaClock};

    #[test]
    fn maintains_sub_20ms_av_sync_across_15_minutes_at_60fps_with_stall_catchup() {
        let clock = MediaClock::new(INTERNAL_SAMPLE_RATE);
        let queue = BoundedVideoFrameQueue::new(VIDEO_FRAME_QUEUE_CAPACITY);
        let generation = clock.bump_generation();

        // 15 minutes = 900s = 54,000 frames at 60 fps (800 audio frames per 1/60s video frame at 48 kHz).
        let total_frames: u64 = 54_000;
        let audio_frames_per_tick: u64 = 800; // exact 1/60s at 48_000 Hz
        let mut next_decode_idx: u64 = 0;
        let mut max_steady_drift_ms = 0.0_f64;
        let mut presented_count: u64 = 0;

        for tick in 0..total_frames {
            // Simulate a 4-frame (66.7ms) render stall every 3,000 frames (~50s).
            let stalled = tick > 0 && (tick % 3_000) < 4;

            // Decoder fills bounded queue up to capacity 3.
            while queue.len() < queue.capacity() && next_decode_idx < total_frames {
                let pts = next_decode_idx as f64 / 60.0;
                assert!(queue.try_push(Nv12Frame {
                    width: 4,
                    height: 4,
                    pts_secs: pts,
                    generation,
                    color_range: VideoColorRange::LimitedBt709,
                    y_plane: vec![128; 16],
                    uv_plane: vec![128; 8],
                }));
                next_decode_idx += 1;
            }

            if !stalled {
                let clock_pts = clock.position_secs();
                if let VideoSyncPop::Present { frame, .. } = queue.pop_for_pts(clock_pts, generation)
                {
                    let drift_ms = (clock_pts - frame.pts_secs).abs() * 1000.0;
                    // Ignore the first recovery frame immediately after a 66ms stall; steady-state must be < 20ms.
                    let right_after_stall = tick > 0 && (tick % 3_000) == 4;
                    if !right_after_stall {
                        max_steady_drift_ms = max_steady_drift_ms.max(drift_ms);
                    }
                    presented_count += 1;
                }
            }

            clock.advance_frames(audio_frames_per_tick);
        }

        assert!(presented_count > 50_000);
        assert!(
            queue.total_dropped_frames() > 0,
            "expected automatic frame-drop catchup during simulated stalls"
        );
        assert!(
            max_steady_drift_ms < AV_SYNC_TOLERANCE_SECS * 1000.0,
            "expected steady A/V drift < 20ms across 15 minutes, got {max_steady_drift_ms:.3}ms"
        );
    }

    #[test]
    fn seek_generation_bump_and_flush_never_present_stale_frames() {
        let queue = BoundedVideoFrameQueue::new(3);
        let old_gen = 1;
        let new_gen = 2;

        // Fill queue with frames from old position.
        for i in 0..3 {
            assert!(queue.try_push(Nv12Frame::solid_rgb_bt709(
                4,
                4,
                [255, 0, 0],
                VideoColorRange::LimitedBt709,
                10.0 + i as f64 * 0.016,
                old_gen,
            )));
        }

        // Seeking bumps generation -> polling with new_gen purges all old frames cleanly.
        assert!(matches!(queue.pop_for_pts(10.0, new_gen), VideoSyncPop::Empty));
        assert!(queue.is_empty());

        // New seek destination frame presents cleanly at new PTS.
        assert!(queue.try_push(Nv12Frame::solid_rgb_bt709(
            4,
            4,
            [0, 255, 0],
            VideoColorRange::LimitedBt709,
            120.0,
            new_gen,
        )));

        match queue.pop_for_pts(120.0, new_gen) {
            VideoSyncPop::Present { frame, .. } => {
                assert_eq!(frame.generation, new_gen);
                assert!((frame.pts_secs - 120.0).abs() < 1e-6);
            }
            other => panic!("expected Present for post-seek frame, got {other:?}"),
        }
    }

    #[test]
    fn yuv420p_to_nv12_interleaves_chroma_planes_accurately() {
        let y = vec![100u8; 4 * 4];
        let u = vec![42u8, 43, 44, 45];
        let v = vec![200u8, 201, 202, 203];
        let frame = Nv12Frame::from_yuv420p_strided(
            4,
            4,
            &y,
            4,
            &u,
            2,
            &v,
            2,
            1.25,
            7,
            VideoColorRange::LimitedBt709,
        );
        assert_eq!(frame.y_plane, y);
        assert_eq!(frame.uv_plane, vec![42, 200, 43, 201, 44, 202, 45, 203]);
    }
}
