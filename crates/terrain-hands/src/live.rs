//! Live hand tracking: its own thread takes each new camera frame through
//! the `HandTracker`, so slow inference never holds up capture or
//! rendering. It feeds the app two ways: the latest frame with its hands
//! (for the preview), and a `HandSource` of mirrored `HandFrame`s (for
//! interaction).

use std::{
    io,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use crate::{
    HandFrame, HandSource, HandTracker, LANDMARK_MODEL, PALM_MODEL, TrackedHand,
    capture::{Camera, CameraFrame},
};

/// `built_in`'s model from a `models` folder beside the program, as a
/// release ships them, or else `built_in` itself, where a build from source
/// finds it.
fn model_beside(exe_dir: &Path, built_in: &str) -> PathBuf {
    let built_in = Path::new(built_in);
    let shipped = exe_dir
        .join("models")
        .join(built_in.file_name().unwrap_or_default());
    if shipped.is_file() {
        shipped
    } else {
        built_in.to_path_buf()
    }
}

/// How long the tracker waits for a frame before checking it's still wanted.
const POLL: Duration = Duration::from_millis(250);

/// A camera frame and the hands tracked in it.
pub struct TrackedFrame {
    pub frame: CameraFrame,
    /// In `frame`'s (unmirrored) conventions.
    pub hands: Vec<TrackedHand>,
    /// How long tracking took.
    pub track_time: Duration,
}

#[derive(Default)]
/// What the tracking thread hands over. Each slot holds only the newest
/// value: a reader that falls behind skips stale frames rather than queuing.
struct Shared {
    /// For the preview.
    latest: Option<TrackedFrame>,
    /// For the `HandSource`, mirrored.
    hands: Option<HandFrame>,
    /// Why tracking stopped, once it has.
    failed: Option<String>,
}

/// Tracks hands in a camera's frames on a background thread. Dropping it
/// stops tracking and the camera.
pub struct LiveTracker {
    shared: Arc<Mutex<Shared>>,
    running: Arc<AtomicBool>,
}

impl LiveTracker {
    /// Opens the webcam at `device`, loads the bundled hand models and
    /// starts tracking; the error says which step failed.
    pub fn start(device: &str) -> Result<Self, String> {
        let camera = Camera::open(device).map_err(|e| e.to_string())?;
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(Path::to_path_buf))
            .unwrap_or_default();
        let (palm, landmark) = (
            model_beside(&exe_dir, PALM_MODEL),
            model_beside(&exe_dir, LANDMARK_MODEL),
        );
        let tracker = HandTracker::new(&palm, &landmark).map_err(|e| {
            format!(
                "can't load hand models from {}, {}: {e}",
                palm.display(),
                landmark.display()
            )
        })?;
        Self::spawn(camera, tracker).map_err(|e| format!("can't start hand tracking: {e}"))
    }

    /// Starts tracking `camera`'s frames with `tracker`. Fails only if the
    /// thread can't be started.
    fn spawn(camera: Camera, mut tracker: HandTracker) -> io::Result<Self> {
        let shared = Arc::new(Mutex::new(Shared::default()));
        let running = Arc::new(AtomicBool::new(true));
        let (out, keep_going) = (shared.clone(), running.clone());
        let started = Instant::now();
        thread::Builder::new()
            .name("hand-tracker".into())
            .spawn(move || {
                while keep_going.load(Ordering::Relaxed) {
                    if let Some(failure) = camera.failure() {
                        out.lock().unwrap().failed = Some(failure);
                        return;
                    }
                    let Some(frame) = camera.wait_next(POLL) else {
                        continue;
                    };
                    let start = Instant::now();
                    let hands = match tracker.track(frame.image()) {
                        Ok(hands) => hands,
                        Err(e) => {
                            out.lock().unwrap().failed = Some(format!("hand tracking failed: {e}"));
                            return;
                        }
                    };
                    let hand_frame = HandFrame {
                        t_ms: frame
                            .captured
                            .saturating_duration_since(started)
                            .as_millis() as u64,
                        hands: hands.iter().map(|t| t.hand.mirrored()).collect(),
                    };
                    let mut out = out.lock().unwrap();
                    out.hands = Some(hand_frame);
                    out.latest = Some(TrackedFrame {
                        hands,
                        track_time: start.elapsed(),
                        frame,
                    });
                }
            })?;
        Ok(Self { shared, running })
    }

    /// The newest tracked frame since the last call, if any. Never blocks.
    pub fn latest(&self) -> Option<TrackedFrame> {
        self.shared.lock().unwrap().latest.take()
    }

    /// Why tracking stopped, if it has.
    pub fn failure(&self) -> Option<String> {
        self.shared.lock().unwrap().failed.clone()
    }

    /// The tracked hands as a `HandSource`, in the mirrored (selfie) view.
    /// It goes quiet once this tracker is dropped.
    pub fn hand_source(&self) -> LiveHands {
        LiveHands {
            shared: self.shared.clone(),
        }
    }
}

impl Drop for LiveTracker {
    fn drop(&mut self) {
        self.running.store(false, Ordering::Relaxed);
    }
}

/// Live tracked hands, mirrored, as a `HandSource`.
pub struct LiveHands {
    shared: Arc<Mutex<Shared>>,
}

impl HandSource for LiveHands {
    fn next_frame(&mut self, _now: Duration) -> Option<HandFrame> {
        self.shared.lock().unwrap().hands.take()
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, path::Path};

    use super::model_beside;

    #[test]
    fn a_model_beside_the_program_wins_over_the_built_in_path() {
        let exe_dir = std::env::temp_dir().join(format!("terrain-models-{}", std::process::id()));
        let built_in = "/build/models/palm_detection_full.onnx";
        assert_eq!(model_beside(&exe_dir, built_in), Path::new(built_in));
        fs::create_dir_all(exe_dir.join("models")).unwrap();
        fs::write(exe_dir.join("models/palm_detection_full.onnx"), b"").unwrap();
        assert_eq!(
            model_beside(&exe_dir, built_in),
            exe_dir.join("models/palm_detection_full.onnx")
        );
        fs::remove_dir_all(exe_dir).unwrap();
    }
}
