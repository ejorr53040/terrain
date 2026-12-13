//! Webcam capture: frames decoded to RGBA on their own thread. Linux reads
//! V4L2 (`v4l2`); Windows and macOS read Media Foundation and AVFoundation
//! through nokhwa (`native`).

use std::{
    fmt, io,
    sync::{Arc, Condvar, Mutex},
    thread,
    time::{Duration, Instant},
};

use zune_jpeg::{
    JpegDecoder,
    zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions},
};

use crate::RgbaImage;

#[cfg(not(target_os = "linux"))]
mod native;
#[cfg(target_os = "linux")]
mod v4l2;
#[cfg(not(target_os = "linux"))]
use native as backend;
#[cfg(target_os = "linux")]
use v4l2 as backend;
#[cfg(target_os = "linux")]
pub use v4l2::watch_if_asked;

/// The webcam used when none is named: a device path on Linux, a camera
/// number elsewhere.
pub const DEFAULT_DEVICE: &str = if cfg!(target_os = "linux") {
    "/dev/video0"
} else {
    "0"
};
/// Width of the capture mode asked of the camera, in pixels.
pub const WIDTH: u32 = 1280;
/// Height of the capture mode asked of the camera, in pixels.
pub const HEIGHT: u32 = 720;
/// Frame rate asked of the camera.
pub const FPS: u32 = 30;

/// One decoded webcam image, as the camera saw it: not mirrored. The
/// tracker works on this; mirroring is for display and landmarks only.
pub struct CameraFrame {
    /// When the camera driver stamped the frame, or failing that, when it
    /// was taken off the device (before decoding).
    pub captured: Instant,
    /// Counts frames delivered by the camera, including any dropped here.
    pub sequence: u64,
    pub width: u32,
    pub height: u32,
    /// Row-major RGBA, 8 bits per channel.
    pub rgba: Vec<u8>,
}

/// Why a camera couldn't be started.
#[derive(Debug)]
pub enum CameraError {
    /// The device couldn't be opened or configured.
    Open { device: String, source: io::Error },
    /// The device won't stream at the capture mode.
    Unsupported { device: String, got: String },
}

impl fmt::Display for CameraError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Open { device, source } => write!(f, "can't open camera {device}: {source}"),
            Self::Unsupported { device, got } => write!(
                f,
                "camera {device} won't stream {WIDTH}x{HEIGHT}; it offered {got}"
            ),
        }
    }
}

impl CameraFrame {
    /// Decodes an MJPEG frame; `None` if it's corrupt, as a webcam's now and
    /// then is.
    fn from_mjpeg(jpeg: &[u8], captured: Instant, sequence: u64) -> Option<Self> {
        let options = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGBA);
        let mut decoder = JpegDecoder::new_with_options(ZCursor::new(jpeg), options);
        let (Ok(rgba), Some(info)) = (decoder.decode(), decoder.info()) else {
            return None;
        };
        Some(Self {
            captured,
            sequence,
            width: info.width.into(),
            height: info.height.into(),
            rgba,
        })
    }

    /// The frame's pixels, borrowed.
    pub fn image(&self) -> RgbaImage<'_> {
        RgbaImage {
            width: self.width,
            height: self.height,
            pixels: &self.rgba,
        }
    }
}

impl std::error::Error for CameraError {}

/// What the capture thread hands over.
#[derive(Default)]
struct Shared {
    latest: Option<CameraFrame>,
    /// Set if capture stopped; the thread has exited.
    failed: Option<String>,
}

/// The hand-over slot, and a signal for whoever waits on it.
#[derive(Default)]
struct Slot {
    shared: Mutex<Shared>,
    changed: Condvar,
}

/// A webcam streaming on a background thread. Dropping it stops capture.
pub struct Camera {
    slot: Arc<Slot>,
    _backend: backend::Running,
}

impl Camera {
    /// Opens `device` (e.g. `/dev/video0`) and starts capturing. Fails
    /// straight away if the device is missing or can't stream MJPEG.
    pub fn open(device: &str) -> Result<Self, CameraError> {
        backend::open(device)
    }

    /// Runs `next_frame` on the capture thread, handing each frame it reads
    /// to `wait_next` (a `None` is skipped), until the camera is dropped or
    /// `next_frame` fails.
    fn start(
        backend: backend::Running,
        mut next_frame: impl FnMut() -> Result<Option<CameraFrame>, String> + Send + 'static,
    ) -> io::Result<Self> {
        let slot = Arc::new(Slot::default());
        let weak = Arc::downgrade(&slot);
        thread::Builder::new()
            .name("camera".into())
            .spawn(move || {
                loop {
                    let next = next_frame();
                    let Some(slot) = weak.upgrade() else {
                        return;
                    };
                    let mut shared = slot.shared.lock().unwrap();
                    match next {
                        Ok(Some(frame)) => shared.latest = Some(frame),
                        Ok(None) => continue,
                        Err(e) => {
                            shared.failed = Some(e);
                            slot.changed.notify_all();
                            return;
                        }
                    }
                    slot.changed.notify_all();
                }
            })?;
        Ok(Self {
            slot,
            _backend: backend,
        })
    }

    /// The next new frame, waiting up to `timeout` for one. `None` on
    /// timeout or once capture has stopped.
    pub fn wait_next(&self, timeout: Duration) -> Option<CameraFrame> {
        let shared = self.slot.shared.lock().unwrap();
        let (mut shared, _) = self
            .slot
            .changed
            .wait_timeout_while(shared, timeout, |s| {
                s.latest.is_none() && s.failed.is_none()
            })
            .unwrap();
        shared.latest.take()
    }

    /// Why capture stopped, if it has.
    pub fn failure(&self) -> Option<String> {
        self.slot.shared.lock().unwrap().failed.clone()
    }
}

/// Only Linux's backend runs a watchdog.
#[cfg(not(target_os = "linux"))]
pub fn watch_if_asked() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_mjpeg_frame_decodes_to_rgba_and_a_corrupt_one_is_skipped() {
        let jpeg = include_bytes!("../../tests/fixtures/hands/burger.jpg");
        let at = Instant::now();
        let frame = CameraFrame::from_mjpeg(jpeg, at, 7).expect("decodes");
        assert_eq!((frame.width, frame.height), (480, 325));
        assert_eq!(frame.rgba.len(), 480 * 325 * 4);
        assert_eq!((frame.captured, frame.sequence), (at, 7));
        assert!(CameraFrame::from_mjpeg(b"not a jpeg", at, 8).is_none());
    }
}
