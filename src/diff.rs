use crate::kitty::Rect;

const BYTES_PER_PIXEL: usize = 3;

fn row(frame: &[u8], stride: usize, y: usize) -> &[u8] {
    &frame[y * stride..(y + 1) * stride]
}

fn pixel(frame: &[u8], stride: usize, x: usize, y: usize) -> &[u8] {
    let start = y * stride + x * BYTES_PER_PIXEL;
    &frame[start..start + BYTES_PER_PIXEL]
}

pub fn dirty_rect(previous: &[u8], next: &[u8], width: u32, height: u32) -> Option<Rect> {
    let stride = width as usize * BYTES_PER_PIXEL;
    let rows = height as usize;
    let row_differs = |y: usize| row(previous, stride, y) != row(next, stride, y);
    let top = (0..rows).find(|&y| row_differs(y))?;
    let bottom = (top..rows).rev().find(|&y| row_differs(y))?;
    let column_differs = |x: usize| (top..=bottom).any(|y| pixel(previous, stride, x, y) != pixel(next, stride, x, y));
    let columns = width as usize;
    let left = (0..columns).find(|&x| column_differs(x))?;
    let right = (left..columns).rev().find(|&x| column_differs(x))?;
    Some(Rect {
        x: left as u32,
        y: top as u32,
        width: (right - left + 1) as u32,
        height: (bottom - top + 1) as u32,
    })
}

pub fn crop(frame: &[u8], width: u32, rect: Rect) -> Vec<u8> {
    let stride = width as usize * BYTES_PER_PIXEL;
    let start_x = rect.x as usize * BYTES_PER_PIXEL;
    let span = rect.width as usize * BYTES_PER_PIXEL;
    (rect.y as usize..(rect.y + rect.height) as usize)
        .flat_map(|y| frame[y * stride + start_x..y * stride + start_x + span].iter().copied())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(width: u32, height: u32, painted: &[(u32, u32)]) -> Vec<u8> {
        let mut data = vec![0u8; (width * height) as usize * BYTES_PER_PIXEL];
        for &(x, y) in painted {
            let index = ((y * width + x) as usize) * BYTES_PER_PIXEL;
            data[index] = 255;
        }
        data
    }

    #[test]
    fn identical_frames_have_no_dirty_rect() {
        let a = frame(4, 4, &[]);
        assert_eq!(dirty_rect(&a, &a, 4, 4), None);
    }

    #[test]
    fn dirty_rect_bounds_every_changed_pixel() {
        let before = frame(10, 8, &[]);
        let after = frame(10, 8, &[(2, 3), (6, 5)]);
        assert_eq!(dirty_rect(&before, &after, 10, 8), Some(Rect { x: 2, y: 3, width: 5, height: 3 }));
    }

    #[test]
    fn single_changed_pixel_is_one_by_one() {
        let before = frame(5, 5, &[]);
        let after = frame(5, 5, &[(4, 0)]);
        assert_eq!(dirty_rect(&before, &after, 5, 5), Some(Rect { x: 4, y: 0, width: 1, height: 1 }));
    }

    #[test]
    fn crop_copies_the_rect_rows() {
        let source: Vec<u8> = (0..(4 * 3 * 3)).map(|value| value as u8).collect();
        let cropped = crop(&source, 4, Rect { x: 1, y: 1, width: 2, height: 2 });
        assert_eq!(cropped, vec![15, 16, 17, 18, 19, 20, 27, 28, 29, 30, 31, 32]);
    }
}
