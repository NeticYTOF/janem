//! the camera as a picture source for a share.
//!
//! the share path does not care where a picture came from. it takes frames in the
//! shape `capture` produces, encodes them and sends them, so this module is only the
//! other way of filling that shape: a webcam instead of a screen, which is what turns
//! a screen share into a call with faces in it.
//!
//! the shrinking and the colour conversion are the same ones a screen grab goes
//! through, because two ways of turning pixels into a frame is one way too many. what
//! is written here is the part a camera adds: three bytes a pixel instead of four, and
//! a device that has to be opened, asked for a size and kept running.

use crate::error::Error;

use super::capture::{frame_from_rgba, Frame};

/// the width a camera picture is shrunk to before it is sent
///
/// the same width a share uses: a face does not need more, and the call's picture is
/// a preview rather than a recording
pub const WIDTH: u32 = 640;

/// turn a camera's pixels into a frame
///
/// a camera hands over three bytes a pixel and the frame builder wants four, so the
/// alpha byte is added here; everything after that is the conversion a screen grab
/// already gets, including keeping the aspect ratio and the even sizes the colour
/// planes need
pub fn frame_from_rgb(rgb: &[u8], width: u32, height: u32) -> Result<Frame, Error> {
    if width == 0 || height == 0 {
        return Err(Error::Protocol("camera: a picture with no size is not a picture".into()));
    }
    let expected = (width as usize) * (height as usize) * 3;
    if rgb.len() < expected {
        return Err(Error::Protocol(format!(
            "camera: the camera handed over {} bytes and {width}x{height} needs {expected}",
            rgb.len()
        )));
    }
    let mut rgba = Vec::with_capacity((width as usize) * (height as usize) * 4);
    for pixel in rgb[..expected].chunks_exact(3) {
        rgba.extend_from_slice(&[pixel[0], pixel[1], pixel[2], 255]);
    }
    frame_from_rgba(&rgba, width, height, WIDTH)
}

/// the cameras this machine has, by name
///
/// an empty list is a real answer: a machine with no camera is not an error, it just
/// has nothing to send
pub fn cameras() -> Result<Vec<String>, Error> {
    use nokhwa::utils::ApiBackend;
    let found = nokhwa::query(ApiBackend::Auto).map_err(|e| {
        Error::Protocol(format!("camera: this machine would not list its cameras: {e}"))
    })?;
    Ok(found
        .into_iter()
        .map(|info| info.human_name())
        .collect())
}

/// a camera running on a thread of its own, handing out the newest picture it has
///
/// the camera handle is not safe to move between threads, so it is opened and kept on
/// a thread of its own and only the pictures travel. that also means a camera that
/// stalls costs a thread and nothing else, and the call keeps sending the last picture
/// it was given rather than waiting on the device
pub struct Frames {
    frames: std::sync::mpsc::Receiver<Frame>,
    /// the device as it names itself, for the panel and the log
    line: String,
}

impl Frames {
    /// open a camera by position in the list and start it on its own thread
    pub fn open(index: usize) -> Result<Self, Error> {
        let (pictures, frames) = std::sync::mpsc::channel();
        let (ready, opened) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut camera = match Camera::open(index) {
                Ok(camera) => {
                    let _ = ready.send(Ok(camera.line()));
                    camera
                }
                Err(error) => {
                    let _ = ready.send(Err(error));
                    return;
                }
            };
            loop {
                match camera.grab() {
                    // a closed channel means the share stopped, so the thread does too
                    Ok(frame) => {
                        if pictures.send(frame).is_err() {
                            return;
                        }
                    }
                    // a camera that fails mid call stops rather than spinning on the
                    // same error, and the share says so
                    Err(_) => return,
                }
            }
        });
        match opened.recv() {
            Ok(Ok(line)) => Ok(Self { frames, line }),
            Ok(Err(error)) => Err(error),
            Err(_) => Err(Error::Protocol("camera: it stopped before it started".into())),
        }
    }

    /// the device as it names itself
    pub fn line(&self) -> String {
        self.line.clone()
    }

    /// the newest picture waiting, with anything older thrown away
    ///
    /// a call wants the present: a queue of the last second of pictures would play a
    /// face that has already moved
    pub fn latest(&self) -> Option<Frame> {
        let mut newest = None;
        loop {
            match self.frames.try_recv() {
                Ok(frame) => newest = Some(frame),
                Err(_) => return newest,
            }
        }
    }
}

/// a camera that hands out frames ready to encode
struct Camera {
    inner: nokhwa::Camera,
    /// the device as it names itself, for the panel and the log
    line: String,
}

impl Camera {
    /// open a camera by position in the list, at the fastest size it will give
    ///
    /// the size is asked for rather than assumed: a camera that opens at 1080p and
    /// stays there costs four times the work of one that opens small, and the picture
    /// is shrunk to 640 anyway
    pub fn open(index: usize) -> Result<Self, Error> {
        use nokhwa::pixel_format::RgbFormat;
        use nokhwa::utils::{CameraIndex, RequestedFormat, RequestedFormatType};
        let format = RequestedFormat::new::<RgbFormat>(RequestedFormatType::AbsoluteHighestFrameRate);
        let mut inner = nokhwa::Camera::new(CameraIndex::Index(index as u32), format)
            .map_err(|e| Error::Protocol(format!("camera: no camera at {index}: {e}")))?;
        inner
            .open_stream()
            .map_err(|e| Error::Protocol(format!("camera: it would not start: {e}")))?;
        let line = inner.info().human_name();
        Ok(Self { inner, line })
    }

    /// the device as it names itself
    pub fn line(&self) -> String {
        self.line.clone()
    }

    /// one picture, shrunk and converted. a camera that fails mid call is an error the
    /// caller can report once rather than a loop that keeps asking
    pub fn grab(&mut self) -> Result<Frame, Error> {
        use nokhwa::pixel_format::RgbFormat;
        let buffer = self
            .inner
            .frame()
            .map_err(|e| Error::Protocol(format!("camera: no picture: {e}")))?;
        let image = buffer
            .decode_image::<RgbFormat>()
            .map_err(|e| Error::Protocol(format!("camera: the picture would not decode: {e}")))?;
        let (width, height) = (image.width(), image.height());
        frame_from_rgb(&image.into_raw(), width, height)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// a picture of one colour
    fn flat(width: u32, height: u32, rgb: [u8; 3]) -> Vec<u8> {
        (0..width * height).flat_map(|_| rgb).collect()
    }

    #[test]
    fn a_small_picture_keeps_its_own_size() {
        // a picture narrower than the width we send stays at its own size rather than
        // being stretched up to it
        let frame = frame_from_rgb(&flat(8, 4, [200, 200, 200]), 8, 4).expect("a frame");
        assert_eq!((frame.width, frame.height), (8, 4));
        assert_eq!(frame.y.len(), 32);
    }

    #[test]
    fn a_big_picture_is_shrunk_to_the_width_we_send_and_keeps_its_shape() {
        let frame = frame_from_rgb(&flat(1280, 720, [120, 120, 120]), 1280, 720).expect("a frame");
        assert_eq!(frame.width, WIDTH);
        // 640 by 360, so a face is not squashed
        assert_eq!(frame.height, 360);
    }

    #[test]
    fn a_bright_picture_comes_out_bright_and_a_dark_one_dark() {
        let bright = frame_from_rgb(&flat(4, 4, [235, 235, 235]), 4, 4).expect("a frame");
        let dark = frame_from_rgb(&flat(4, 4, [16, 16, 16]), 4, 4).expect("a frame");
        let mean = |frame: &Frame| frame.y.iter().map(|v| u32::from(*v)).sum::<u32>() / frame.y.len() as u32;
        assert!(mean(&bright) > 200, "a bright picture should stay bright: {}", mean(&bright));
        assert!(mean(&dark) < 40, "a dark picture should stay dark: {}", mean(&dark));
    }

    #[test]
    fn a_short_picture_and_an_empty_one_are_refused_in_words() {
        let short = frame_from_rgb(&[0, 0, 0], 8, 4).expect_err("too few bytes");
        assert!(short.message().contains("8x4"), "{}", short.message());
        let empty = frame_from_rgb(&[], 0, 0).expect_err("no size");
        assert!(empty.message().contains("no size"), "{}", empty.message());
    }
}
