#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

const STATUS_ROWS: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pane {
    pub cols: u32,
    pub rows: u32,
    pub cell_width: u32,
    pub cell_height: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub cols: u32,
    pub rows: u32,
    pub col_offset: u32,
    pub cell_width: u32,
    pub cell_height: u32,
}

impl Layout {
    pub fn pixel_width(&self) -> u32 {
        self.cols * self.cell_width
    }

    pub fn pixel_height(&self) -> u32 {
        self.rows * self.cell_height
    }

    pub fn pixel_left(&self) -> u32 {
        self.col_offset * self.cell_width
    }
}

pub fn fit(video: (u32, u32), pane: Pane) -> Layout {
    let (video_width, video_height) = (video.0.max(1) as f64, video.1.max(1) as f64);
    let rows_available = pane.rows.saturating_sub(STATUS_ROWS).max(1);
    let scale = f64::min(
        f64::from(pane.cols * pane.cell_width) / video_width,
        f64::from(rows_available * pane.cell_height) / video_height,
    );
    let cells = |length: f64, cell: u32| (length * scale / f64::from(cell) + 1e-9) as u32;
    let cols = cells(video_width, pane.cell_width).clamp(1, pane.cols.max(1));
    let rows = cells(video_height, pane.cell_height).clamp(1, rows_available);
    Layout {
        cols,
        rows,
        col_offset: (pane.cols.saturating_sub(cols)) / 2,
        cell_width: pane.cell_width,
        cell_height: pane.cell_height,
    }
}

fn scale(offset: u32, span: u32, target: u32) -> i32 {
    let value = ((f64::from(offset) + 0.5) * f64::from(target) / f64::from(span)) as i64;
    value.clamp(0, i64::from(target.max(1)) - 1) as i32
}

pub fn to_device(layout: &Layout, video: (u32, u32), x: i64, y: i64) -> Option<Point> {
    let offset_x = x - i64::from(layout.pixel_left());
    let inside = (0..i64::from(layout.pixel_width())).contains(&offset_x)
        && (0..i64::from(layout.pixel_height())).contains(&y);
    inside.then(|| Point {
        x: scale(offset_x as u32, layout.pixel_width(), video.0),
        y: scale(y as u32, layout.pixel_height(), video.1),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const PANE: Pane = Pane { cols: 60, rows: 50, cell_width: 8, cell_height: 16 };
    const VIDEO: (u32, u32) = (540, 1212);

    #[test]
    fn portrait_video_is_limited_by_height_and_centred() {
        let layout = fit(VIDEO, PANE);
        assert_eq!((layout.cols, layout.rows, layout.col_offset), (43, 49, 8));
    }

    #[test]
    fn landscape_video_is_limited_by_width() {
        let layout = fit((1212, 540), PANE);
        assert_eq!((layout.cols, layout.col_offset), (60, 0));
        assert!(layout.rows <= 49);
    }

    #[test]
    fn tiny_pane_still_gets_one_cell() {
        let layout = fit(VIDEO, Pane { cols: 1, rows: 2, cell_width: 8, cell_height: 16 });
        assert_eq!((layout.cols, layout.rows), (1, 1));
    }

    #[test]
    fn image_corners_map_to_device_corners() {
        let layout = fit(VIDEO, PANE);
        let left = i64::from(layout.pixel_left());
        assert_eq!(to_device(&layout, VIDEO, left, 0), Some(Point { x: 0, y: 0 }));
        let right = left + i64::from(layout.pixel_width()) - 1;
        let bottom = i64::from(layout.pixel_height()) - 1;
        assert_eq!(to_device(&layout, VIDEO, right, bottom), Some(Point { x: 539, y: 1211 }));
    }

    #[test]
    fn points_outside_image_are_ignored() {
        let layout = fit(VIDEO, PANE);
        assert_eq!(to_device(&layout, VIDEO, 0, 0), None);
        assert_eq!(to_device(&layout, VIDEO, 100, i64::from(layout.pixel_height()) + 1), None);
        assert_eq!(to_device(&layout, VIDEO, 100, -1), None);
    }
}
