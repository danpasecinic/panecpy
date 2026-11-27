const STATUS_ROWS: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pane {
    pub cols: u32,
    pub rows: u32,
    pub cell_width: u32,
    pub cell_height: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Position {
    pub x: f32,
    pub y: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placement {
    pub left: u32,
    pub width: u32,
    pub height: u32,
}

impl Pane {
    pub fn image_area(&self) -> (u32, u32) {
        (self.cols * self.cell_width, self.rows.saturating_sub(STATUS_ROWS).max(1) * self.cell_height)
    }

    pub fn pointer_pixel(&self, col: i64, row: i64) -> (i64, i64) {
        (
            (col - 1) * i64::from(self.cell_width) + i64::from(self.cell_width / 2),
            (row - 1) * i64::from(self.cell_height) + i64::from(self.cell_height / 2),
        )
    }
}

pub fn place(video: (u32, u32), pane: Pane) -> Placement {
    let (area_width, area_height) = pane.image_area();
    let (video_width, video_height) = (f64::from(video.0.max(1)), f64::from(video.1.max(1)));
    let scale = f64::min(f64::from(area_width) / video_width, f64::from(area_height) / video_height);
    let width = ((video_width * scale + 1e-9) as u32).clamp(1, area_width.max(1));
    let height = ((video_height * scale + 1e-9) as u32).clamp(1, area_height.max(1));
    Placement { left: area_width.saturating_sub(width) / 2, width, height }
}

impl Placement {
    pub fn position(&self, x: i64, y: i64) -> Option<Position> {
        let offset = x - i64::from(self.left);
        let inside = (0..i64::from(self.width)).contains(&offset) && (0..i64::from(self.height)).contains(&y);
        inside.then(|| Position {
            x: ((offset as f64 + 0.5) / f64::from(self.width)) as f32,
            y: ((y as f64 + 0.5) / f64::from(self.height)) as f32,
        })
    }
}

fn to_pixel(fraction: f32, length: u32) -> i32 {
    let last = i64::from(length.max(1)) - 1;
    ((fraction * length as f32) as i64).clamp(0, last) as i32
}

pub fn to_pixels(position: Position, size: (u32, u32)) -> (i32, i32) {
    (to_pixel(position.x, size.0), to_pixel(position.y, size.1))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PANE: Pane = Pane { cols: 60, rows: 51, cell_width: 14, cell_height: 27 };

    #[test]
    fn portrait_video_fills_the_height_and_is_centred() {
        let placement = place((540, 1212), PANE);
        assert_eq!((placement.width, placement.height), (601, 1350));
        assert_eq!(placement.left, (840 - 601) / 2);
    }

    #[test]
    fn landscape_video_fills_the_width() {
        let placement = place((1212, 540), PANE);
        assert_eq!((placement.left, placement.width), (0, 840));
        assert!(placement.height <= 1350);
    }

    #[test]
    fn tiny_pane_still_gets_one_pixel() {
        let placement = place((540, 1212), Pane { cols: 1, rows: 1, cell_width: 1, cell_height: 1 });
        assert_eq!((placement.width, placement.height), (1, 1));
    }

    #[test]
    fn positions_are_relative_to_the_image() {
        let placement = Placement { left: 100, width: 200, height: 400 };
        let top_left = placement.position(100, 0).unwrap();
        assert!(top_left.x < 0.01 && top_left.y < 0.01);
        let bottom_right = placement.position(299, 399).unwrap();
        assert!(bottom_right.x > 0.99 && bottom_right.y > 0.99);
        assert_eq!(placement.position(99, 10), None);
        assert_eq!(placement.position(300, 10), None);
        assert_eq!(placement.position(150, 400), None);
    }

    #[test]
    fn positions_scale_to_device_pixels_within_bounds() {
        assert_eq!(to_pixels(Position { x: 0.0, y: 0.0 }, (540, 1212)), (0, 0));
        assert_eq!(to_pixels(Position { x: 1.0, y: 1.0 }, (540, 1212)), (539, 1211));
        assert_eq!(to_pixels(Position { x: 0.5, y: 0.25 }, (540, 1212)), (270, 303));
    }

    #[test]
    fn pointer_cells_map_to_cell_centres() {
        assert_eq!(PANE.pointer_pixel(1, 1), (7, 13));
        assert_eq!(PANE.pointer_pixel(3, 2), (35, 40));
    }
}
