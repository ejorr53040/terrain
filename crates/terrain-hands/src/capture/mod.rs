//! Webcam capture: frames decoded to RGBA on their own thread. Linux reads
//! V4L2 (`v4l2`); other OSes aren't supported yet (#101).

use std::{
    fmt, io,
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant},
};

use crate::RgbaImage;

#[cfg(target_os = "linux")]
mod v4l2;
#[cfg(target_os = "linux")]
use v4l2 as backend;
#[cfg(target_os = "linux")]
pub use v4l2::watch_if_asked;

/// The webcam used when none is named.
pub const DEFAULT_DEVICE: &str = "/dev/video0";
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
    /// The device won't stream MJPEG at the capture mode.
    Unsupported { device: String, got: String },
}

impl fmt::Display for CameraError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Open { device, source } => write!(f, "can't open camera {device}: {source}"),
            Self::Unsupported { device, got } => write!(
                f,
                "camera {device} won't stream MJPEG {WIDTH}x{HEIGHT}; it offered {got}"
            ),
        }
    }
}

impl CameraFrame {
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

/// Stands in for a capture backend on OSes without one yet.
#[cfg(not(target_os = "linux"))]
mod backend {
    use super::{Camera, CameraError};
    use std::io;

    pub type Running = ();

    pub fn open(device: &str) -> Result<Camera, CameraError> {
        Err(CameraError::Open {
            device: device.to_string(),
            source: io::Error::new(
                io::ErrorKind::Unsupported,
                "camera capture isn't supported on this OS yet",
            ),
        })
    }
}

/// Only Linux's backend runs a watchdog.
#[cfg(not(target_os = "linux"))]
pub fn watch_if_asked() {}
