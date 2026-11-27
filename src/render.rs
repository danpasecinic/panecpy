use std::io::Write;
use std::sync::Arc;
use std::thread::{self, JoinHandle};

use flate2::Compression;
use flate2::write::ZlibEncoder;

use crate::diff::{crop, dirty_rect};
use crate::frame::{Frame, Shared, Slot};
use crate::kitty::{self, Placement, Rect};
use crate::layout::{Pane, fit};
use crate::terminal;

const IMAGE_IDS: (u32, u32) = (1, 2);

struct Shown {
    frame: Arc<Frame>,
    pane: Pane,
    image_id: u32,
}

#[derive(Debug, PartialEq, Eq)]
enum Plan {
    Skip,
    Patch(Rect),
    Full,
}

fn plan(shown: Option<&Shown>, frame: &Frame, pane: Pane, partial: bool) -> Plan {
    let Some(shown) = shown else { return Plan::Full };
    let same_canvas = shown.pane == pane && shown.frame.width == frame.width && shown.frame.height == frame.height;
    if !same_canvas {
        return Plan::Full;
    }
    if std::ptr::eq(shown.frame.as_ref(), frame) {
        return Plan::Skip;
    }
    match dirty_rect(&shown.frame.rgb, &frame.rgb, frame.width, frame.height) {
        None => Plan::Skip,
        Some(rect) if partial && u64::from(rect.width) * u64::from(rect.height) * 2 <= u64::from(frame.width) * u64::from(frame.height) => {
            Plan::Patch(rect)
        }
        Some(_) => Plan::Full,
    }
}

fn zlib(data: &[u8]) -> Vec<u8> {
    let mut encoder = ZlibEncoder::new(Vec::with_capacity(data.len() / 4), Compression::fast());
    let _ = encoder.write_all(data);
    encoder.finish().unwrap_or_default()
}

fn full(frame: &Frame, pane: Pane, previous: Option<&Shown>, status: &str) -> (Vec<u8>, u32) {
    let layout = fit((frame.width, frame.height), pane);
    let image_id = if previous.map(|shown| shown.image_id) == Some(IMAGE_IDS.0) { IMAGE_IDS.1 } else { IMAGE_IDS.0 };
    let clear: &[u8] = if previous.map(|shown| shown.pane) == Some(pane) { b"" } else { b"\x1b[2J" };
    let placement = Placement { image_id, cols: layout.cols, rows: layout.rows, col: layout.col_offset };
    let retire = previous.map(|shown| kitty::delete(shown.image_id)).unwrap_or_default();
    let bytes = [
        clear.to_vec(),
        kitty::transmit(&placement, (frame.width, frame.height), &zlib(&frame.rgb)),
        retire,
        terminal::status_line(status, pane.rows, pane.cols),
    ]
    .concat();
    (bytes, image_id)
}

fn render(slot: &Slot, cell: (u32, u32), status: &str, partial: bool) -> std::io::Result<()> {
    let mut seen = 0;
    let mut shown: Option<Shown> = None;
    while let Some((version, frame)) = slot.wait(seen) {
        seen = version;
        let pane = terminal::pane(cell);
        match plan(shown.as_ref(), &frame, pane, partial) {
            Plan::Skip => {}
            Plan::Patch(rect) => {
                let image_id = shown.as_ref().map_or(IMAGE_IDS.0, |current| current.image_id);
                terminal::write(&kitty::patch(image_id, rect, &zlib(&crop(&frame.rgb, frame.width, rect))))?;
                shown = Some(Shown { frame, pane, image_id });
            }
            Plan::Full => {
                let (bytes, image_id) = full(&frame, pane, shown.as_ref(), status);
                terminal::write(&bytes)?;
                shown = Some(Shown { frame, pane, image_id });
            }
        }
    }
    Ok(())
}

pub fn spawn(slot: Arc<Slot>, shared: Arc<Shared>, cell: (u32, u32), status: String, partial: bool) -> std::io::Result<JoinHandle<()>> {
    thread::Builder::new().name("render".into()).spawn(move || {
        if let Err(error) = render(&slot, cell, &status, partial) {
            shared.fail(format!("could not draw to the terminal: {error}"));
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const PANE: Pane = Pane { cols: 40, rows: 30, cell_width: 8, cell_height: 16 };

    fn frame(width: u32, height: u32, painted: &[(u32, u32)]) -> Arc<Frame> {
        let mut rgb = vec![0u8; (width * height * 3) as usize];
        for &(x, y) in painted {
            rgb[((y * width + x) * 3) as usize] = 255;
        }
        Arc::new(Frame { width, height, rgb })
    }

    fn shown(frame: Arc<Frame>) -> Shown {
        Shown { frame, pane: PANE, image_id: 1 }
    }

    #[test]
    fn first_frame_is_sent_whole() {
        assert_eq!(plan(None, &frame(4, 4, &[]), PANE, true), Plan::Full);
    }

    #[test]
    fn unchanged_frame_is_skipped() {
        let current = shown(frame(4, 4, &[]));
        assert_eq!(plan(Some(&current), &frame(4, 4, &[]), PANE, true), Plan::Skip);
        assert_eq!(plan(Some(&current), &current.frame.clone(), PANE, true), Plan::Skip);
    }

    #[test]
    fn small_change_is_patched() {
        let current = shown(frame(10, 10, &[]));
        assert_eq!(
            plan(Some(&current), &frame(10, 10, &[(3, 4)]), PANE, true),
            Plan::Patch(Rect { x: 3, y: 4, width: 1, height: 1 })
        );
    }

    #[test]
    fn large_change_or_disabled_partial_is_sent_whole() {
        let current = shown(frame(10, 10, &[]));
        assert_eq!(plan(Some(&current), &frame(10, 10, &[(0, 0), (9, 9)]), PANE, true), Plan::Full);
        assert_eq!(plan(Some(&current), &frame(10, 10, &[(3, 4)]), PANE, false), Plan::Full);
    }

    #[test]
    fn resized_pane_or_video_is_sent_whole() {
        let current = shown(frame(10, 10, &[]));
        assert_eq!(plan(Some(&current), &frame(10, 12, &[]), PANE, true), Plan::Full);
        let wider = Pane { cols: 50, ..PANE };
        assert_eq!(plan(Some(&current), &frame(10, 10, &[]), wider, true), Plan::Full);
    }

    #[test]
    fn full_frames_alternate_image_ids_and_retire_the_old_one() {
        let current = shown(frame(4, 4, &[]));
        let (bytes, image_id) = full(&frame(4, 4, &[(1, 1)]), PANE, Some(&current), "status");
        assert_eq!(image_id, 2);
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.contains("a=d,d=I,i=1"));
        assert!(!text.starts_with("\x1b[2J"));
    }
}
