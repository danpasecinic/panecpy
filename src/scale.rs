use fast_image_resize::images::{Image, ImageRef};
use fast_image_resize::{PixelType, ResizeOptions, Resizer};

use crate::frame::Frame;

#[derive(Default)]
pub struct Scaler {
    resizer: Resizer,
}

impl Scaler {
    pub fn scale(&mut self, frame: &Frame, width: u32, height: u32) -> Vec<u8> {
        if (frame.width, frame.height) == (width, height) {
            return frame.rgb.clone();
        }
        let Ok(source) = ImageRef::new(frame.width, frame.height, &frame.rgb, PixelType::U8x3) else {
            return black(width, height);
        };
        let mut target = Image::new(width, height, PixelType::U8x3);
        match self.resizer.resize(&source, &mut target, &ResizeOptions::new()) {
            Ok(()) => target.into_vec(),
            Err(_) => black(width, height),
        }
    }
}

fn black(width: u32, height: u32) -> Vec<u8> {
    vec![0; (width * height * 3) as usize]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(width: u32, height: u32, rgb: [u8; 3]) -> Frame {
        Frame { width, height, rgb: rgb.repeat((width * height) as usize) }
    }

    #[test]
    fn same_size_is_copied_unchanged() {
        let frame = solid(4, 2, [1, 2, 3]);
        assert_eq!(Scaler::default().scale(&frame, 4, 2), frame.rgb);
    }

    #[test]
    fn scaled_frame_has_the_requested_size_and_keeps_flat_colour() {
        let frame = solid(40, 80, [200, 100, 50]);
        let scaled = Scaler::default().scale(&frame, 15, 30);
        assert_eq!(scaled.len(), 15 * 30 * 3);
        assert!(scaled.chunks(3).all(|pixel| pixel == [200, 100, 50]));
    }

    #[test]
    fn short_buffers_scale_to_black_instead_of_panicking() {
        let broken = Frame { width: 10, height: 10, rgb: vec![0; 3] };
        assert_eq!(Scaler::default().scale(&broken, 5, 5), vec![0; 75]);
    }
}
