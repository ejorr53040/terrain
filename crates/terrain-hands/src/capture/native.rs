//! The Windows and macOS backend: Media Foundation or AVFoundation through
//! nokhwa. Cameras are named by number (`0` is the first).

use std::{io, time::Instant};

use nokhwa::{
    Buffer, FormatDecoder,
    pixel_format::RgbAFormat,
    utils::{
        CameraFormat, CameraIndex, FrameFormat, RequestedFormat, RequestedFormatType, Resolution,
    },
};

use super::{Camera, CameraError, CameraFrame, FPS, HEIGHT, WIDTH};

/// The nokhwa camera lives on the capture thread; nothing else is kept.
pub(super) type Running = ();

/// Opens camera number `device` and starts capturing on a background thread.
pub(super) fn open(device: &str) -> Result<Camera, CameraError> {
    let open_err = |source| CameraError::Open {
        device: device.to_string(),
        source,
    };
    let index = device.parse().map_err(|_| {
        open_err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "name a camera by its number, like 0",
        ))
    })?;
    #[cfg(target_os = "macos")]
    if !camera_permission() {
        return Err(open_err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "camera access was refused; allow it in System Settings > Privacy & Security > Camera",
        )));
    }
    // nokhwa's Closest only matches the one pixel format asked for, so try
    // each one RGBA decodes from, MJPEG first: Macs' and many Windows
    // laptops' cameras send YUYV or NV12, not MJPEG.
    let resolution = Resolution::new(WIDTH, HEIGHT);
    let mut opened = Err(nokhwa::NokhwaError::GeneralError(
        "no pixel format to try".into(),
    ));
    for &format in RgbAFormat::FORMATS {
        let mode = CameraFormat::new(resolution, format, FPS);
        let request = RequestedFormat::new::<RgbAFormat>(RequestedFormatType::Closest(mode));
        opened = nokhwa::Camera::new(CameraIndex::Index(index), request);
        if opened.is_ok() {
            break;
        }
    }
    let mut camera = opened.map_err(|e| open_err(io::Error::other(e)))?;
    let got = camera.camera_format();
    if got.resolution() != resolution {
        return Err(CameraError::Unsupported {
            device: device.to_string(),
            got: got.to_string(),
        });
    }
    camera
        .open_stream()
        .map_err(|e| open_err(io::Error::other(e)))?;
    let mut sequence = 0;
    // ponytail: frame() blocks, so a camera that stalls without an error is
    // never reported as failed (V4L2's is, after 2 s); add a timeout if a
    // real camera is seen to do it.
    Camera::start((), move || {
        let buffer = camera.frame().map_err(|e| format!("capture failed: {e}"))?;
        sequence += 1;
        Ok(decode(&buffer, Instant::now(), sequence))
    })
    .map_err(open_err)
}

/// `buffer` as RGBA, whatever the camera sent; `None` if it's corrupt.
fn decode(buffer: &Buffer, captured: Instant, sequence: u64) -> Option<CameraFrame> {
    let format = buffer.source_frame_format();
    if format == FrameFormat::MJPEG {
        return CameraFrame::from_mjpeg(buffer.buffer(), captured, sequence);
    }
    let size = buffer.resolution();
    let rgba = RgbAFormat::write_output(format, size, buffer.buffer()).ok()?;
    Some(CameraFrame {
        captured,
        sequence,
        width: size.width(),
        height: size.height(),
        rgba,
    })
}

/// Whether terrain may use the camera, asking the user the first time.
#[cfg(target_os = "macos")]
fn camera_permission() -> bool {
    let (answer, answered) = std::sync::mpsc::channel();
    nokhwa::nokhwa_initialize(move |granted| {
        let _ = answer.send(granted);
    });
    answered.recv().unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_camera_is_named_by_number() {
        let Err(CameraError::Open { source, .. }) = Camera::open("/dev/video0") else {
            panic!("a device path isn't a camera number");
        };
        assert_eq!(source.kind(), io::ErrorKind::InvalidInput);
    }

    #[test]
    fn a_yuyv_frame_decodes_to_rgba() {
        // Two pixels, white then black: Y0 U Y1 V, with neutral colour.
        let yuyv = Buffer::new(
            Resolution::new(2, 1),
            &[235, 128, 16, 128],
            FrameFormat::YUYV,
        );
        let frame = decode(&yuyv, Instant::now(), 1).expect("decodes");
        assert_eq!((frame.width, frame.height), (2, 1));
        let (white, black) = frame.rgba.split_at(4);
        assert!(white.iter().all(|&c| c >= 250), "white: {white:?}");
        assert!(black[..3].iter().all(|&c| c <= 5), "black: {black:?}");
        assert_eq!(black[3], 255, "opaque");
    }
}
