//! the picture side of a screen share: grab a screen, shrink it, turn it into the
//! colour space the encoder wants, and encode one frame of h264.
//!
//! behind the `video` feature, because it binds a capture library and a codec. the
//! colour conversion and the shrinking are written here rather than taken from a
//! dependency, because they are the part that decides whether a share looks like the
//! screen or like noise, and they are testable without a screen at all.

use crate::error::Error;

/// one frame ready to encode: the three planes h264 wants, at the size we send
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    /// the brightness plane, width by height
    pub y: Vec<u8>,
    /// the colour planes, half size each
    pub u: Vec<u8>,
    pub v: Vec<u8>,
}

impl Frame {
    pub fn empty(width: u32, height: u32) -> Self {
        let c = (width.div_ceil(2) * height.div_ceil(2)) as usize;
        Self { width, height, y: vec![0; (width * height) as usize], u: vec![0; c], v: vec![0; c] }
    }
}

/// turn a screen's pixels into one frame at the size we send, by sampling rather than
/// averaging: a share is a preview, and a cheap honest picture beats a slow perfect one
pub fn frame_from_rgba(
    rgba: &[u8],
    width: u32,
    height: u32,
    target_width: u32,
) -> Result<Frame, Error> {
    if width == 0 || height == 0 {
        return Err(Error::Protocol("video: a screen with no size cannot be shared".into()));
    }
    let expected = (width as usize) * (height as usize) * 4;
    if rgba.len() < expected {
        return Err(Error::Protocol(format!(
            "video: the screen handed over {} bytes and {width}x{height} needs {expected}",
            rgba.len()
        )));
    }

    // keep the aspect ratio, and never go below a size that is worth sending. even
    // numbers only, because the colour planes are half size
    // never wider than the screen itself, and always even, because the colour planes
    // are half size in both directions
    let target_width = target_width.min(width).max(2) & !1;
    let target_height = (((height as u64 * target_width as u64) / width as u64) as u32).max(2) & !1;

    let mut frame = Frame::empty(target_width, target_height);
    let step_x = width as f32 / target_width as f32;
    let step_y = height as f32 / target_height as f32;

    for ty in 0..target_height {
        let sy = (ty as f32 * step_y) as u32;
        for tx in 0..target_width {
            let sx = (tx as f32 * step_x) as u32;
            let at = ((sy * width + sx) * 4) as usize;
            let (r, g, b) = (rgba[at] as f32, rgba[at + 1] as f32, rgba[at + 2] as f32);
            // bt.601 limited range, which is what h264 expects by default
            let luma = 16.0 + (0.257 * r + 0.504 * g + 0.098 * b);
            frame.y[(ty * target_width + tx) as usize] = luma.clamp(0.0, 255.0) as u8;
        }
    }

    // the colour planes are half size in both directions, taken from the top left of
    // each two by two block
    let cw = target_width.div_ceil(2);
    for cy in 0..target_height.div_ceil(2) {
        for cx in 0..cw {
            let sy = ((cy * 2) as f32 * step_y) as u32;
            let sx = ((cx * 2) as f32 * step_x) as u32;
            let at = ((sy.min(height - 1) * width) + sx.min(width - 1)) as usize * 4;
            let (r, g, b) = (rgba[at] as f32, rgba[at + 1] as f32, rgba[at + 2] as f32);
            let u = 128.0 - 0.148 * r - 0.291 * g + 0.439 * b;
            let v = 128.0 + 0.439 * r - 0.368 * g - 0.071 * b;
            let index = (cy * cw + cx) as usize;
            frame.u[index] = u.clamp(0.0, 255.0) as u8;
            frame.v[index] = v.clamp(0.0, 255.0) as u8;
        }
    }

    Ok(frame)
}

/// grab a screen and turn it into a frame. the index is which monitor, and the first
/// one is the primary on every platform that matters here.
pub fn grab(index: usize, target_width: u32) -> Result<Frame, Error> {
    let monitors = xcap::Monitor::all().map_err(|e| {
        Error::Protocol(format!("video: this machine would not list its screens: {e}"))
    })?;
    let monitor = monitors
        .get(index)
        .ok_or_else(|| Error::Protocol(format!("video: there is no screen number {index}")))?;
    let image = monitor
        .capture_image()
        .map_err(|e| Error::Protocol(format!("video: the screen would not give a picture: {e}")))?;
    let (width, height) = (image.width(), image.height());
    frame_from_rgba(image.as_raw(), width, height, target_width)
}

/// the encoder, set up for a share: h264, screen content, with a keyframe now and then
/// so someone joining late sees something
pub struct Encoder {
    inner: openh264::encoder::Encoder,
    frames: u64,
}

impl Encoder {
    pub fn new() -> Result<Self, Error> {
        // a share is a screen, not a camera, and it has to keep up on a cpu while the
        // call is running. screen content at the lowest complexity is what that costs:
        // less detail per frame, and a frame that arrives on time instead of a sharper
        // one that arrives late.
        let config = openh264::encoder::EncoderConfig::new()
            .usage_type(openh264::encoder::UsageType::ScreenContentRealTime)
            .complexity(openh264::encoder::Complexity::Low);
        let inner = openh264::encoder::Encoder::with_api_config(
            openh264::OpenH264API::from_source(),
            config,
        )
        .map_err(|e| Error::Protocol(format!("video: the encoder would not start: {e}")))?;
        Ok(Self { inner, frames: 0 })
    }

    /// encode one frame into annex b bytes, with a keyframe every two seconds so a
    /// viewer who joins late does not stare at grey
    pub fn encode(&mut self, frame: &Frame) -> Result<Vec<u8>, Error> {
        self.frames += 1;
        if self.frames == 1 || self.frames % 24 == 0 {
            self.inner.force_intra_frame();
        }
        // the encoder wants one buffer with the brightness plane first and the two
        // colour planes after it, which is the order they are built in
        let mut planes = Vec::with_capacity(frame.y.len() + frame.u.len() + frame.v.len());
        planes.extend_from_slice(&frame.y);
        planes.extend_from_slice(&frame.u);
        planes.extend_from_slice(&frame.v);
        let yuv = openh264::formats::YUVBuffer::from_vec(
            planes,
            frame.width as usize,
            frame.height as usize,
        );
        let bitstream = self
            .inner
            .encode(&yuv)
            .map_err(|e| Error::Protocol(format!("video: the encoder refused a frame: {e}")))?;
        Ok(bitstream.to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(width: u32, height: u32, pixel: [u8; 4]) -> Vec<u8> {
        let mut out = Vec::with_capacity((width * height * 4) as usize);
        for _ in 0..(width * height) {
            out.extend_from_slice(&pixel);
        }
        out
    }

    #[test]
    fn a_frame_has_the_size_it_was_asked_for_and_the_planes_are_the_right_length() {
        let rgba = screen(1920, 1080, [10, 20, 30, 255]);
        let frame = frame_from_rgba(&rgba, 1920, 1080, 640).expect("a frame");
        assert_eq!(frame.width, 640);
        assert_eq!(frame.height, 360);
        assert_eq!(frame.y.len(), 640 * 360);
        assert_eq!(frame.u.len(), 320 * 180);
        assert_eq!(frame.v.len(), 320 * 180);
    }

    #[test]
    fn black_lands_where_black_belongs_in_limited_range() {
        let rgba = screen(64, 64, [0, 0, 0, 255]);
        let frame = frame_from_rgba(&rgba, 64, 64, 64).expect("a frame");
        assert!(frame.y.iter().all(|value| *value == 16), "black is 16 in limited range");
        assert!(frame.u.iter().all(|value| *value == 128));
        assert!(frame.v.iter().all(|value| *value == 128));
    }

    #[test]
    fn white_lands_where_white_belongs() {
        let rgba = screen(64, 64, [255, 255, 255, 255]);
        let frame = frame_from_rgba(&rgba, 64, 64, 64).expect("a frame");
        assert!(frame.y.iter().all(|value| *value >= 235), "white is 235 in limited range");
    }

    #[test]
    fn a_short_picture_is_refused_in_words() {
        let err = frame_from_rgba(&[0, 0, 0, 255], 100, 100, 64).unwrap_err().to_string();
        assert!(err.contains("needs"), "{err}");
    }

    #[test]
    fn a_screen_with_no_size_is_refused_in_words() {
        let err = frame_from_rgba(&[], 0, 0, 64).unwrap_err().to_string();
        assert!(err.contains("no size"), "{err}");
    }

    #[test]
    fn the_encoder_makes_annex_b_bytes_with_a_keyframe_first() {
        let rgba = screen(320, 180, [40, 90, 160, 255]);
        let frame = frame_from_rgba(&rgba, 320, 180, 320).expect("a frame");
        let mut encoder = Encoder::new().expect("an encoder");
        let bytes = encoder.encode(&frame).expect("an encoded frame");
        assert!(!bytes.is_empty());
        assert_eq!(&bytes[0..4], &[0, 0, 0, 1]);
    }


    #[test]
    #[ignore = "reads the real screen, so it is run by hand on the machine that has one"]
    fn a_real_screen_becomes_a_frame_that_encodes() {
        let frame = grab(0, 640).expect("a screen");
        assert!(frame.width >= 160);
        assert!(frame.height >= 90);
        let mut encoder = Encoder::new().expect("an encoder");
        let bytes = encoder.encode(&frame).expect("an encoded frame");
        println!("screen {}x{} encoded to {} bytes", frame.width, frame.height, bytes.len());
        assert!(!bytes.is_empty());
    }

    #[test]
    fn a_second_frame_encodes_too() {
        let rgba = screen(320, 180, [10, 10, 10, 255]);
        let frame = frame_from_rgba(&rgba, 320, 180, 320).expect("a frame");
        let mut encoder = Encoder::new().expect("an encoder");
        let first = encoder.encode(&frame).expect("first");
        let second = encoder.encode(&frame).expect("second");
        assert!(!first.is_empty());
        assert!(!second.is_empty());
    }
}
