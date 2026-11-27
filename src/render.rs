use std::io::{self, Write};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use flate2::Compression;
use flate2::write::ZlibEncoder;

use crate::diff::{crop, dirty_rect};
use crate::frame::{Frame, Shared, Slot};
use crate::kitty::{self, Anchor, Rect};
use crate::layout::{Pane, Placement, place};
use crate::scale::Scaler;
use crate::terminal;

const IMAGE_IDS: (u32, u32) = (1, 2);

pub type OnScreen = Arc<Mutex<Option<Placement>>>;

struct Shown {
    source: Arc<Frame>,
    pixels: Vec<u8>,
    pane: Pane,
    placement: Placement,
    image_id: u32,
}

pub struct Renderer<W: Write> {
    out: W,
    status: String,
    partial: bool,
    scaler: Scaler,
    shown: Option<Shown>,
}

fn zlib(data: &[u8]) -> Vec<u8> {
    let mut encoder = ZlibEncoder::new(Vec::with_capacity(data.len() / 4), Compression::fast());
    let _ = encoder.write_all(data);
    encoder.finish().unwrap_or_default()
}

fn status_line(text: &str, pane: Pane) -> Vec<u8> {
    let visible: String = text.chars().take(pane.cols.saturating_sub(1) as usize).collect();
    format!("\x1b[{};1H\x1b[2K\x1b[2m{visible}\x1b[0m", pane.rows).into_bytes()
}

fn small_enough(rect: Rect, placement: Placement) -> bool {
    u64::from(rect.width) * u64::from(rect.height) * 2 <= u64::from(placement.width) * u64::from(placement.height)
}

impl<W: Write> Renderer<W> {
    pub fn new(out: W, status: String, partial: bool) -> Self {
        Self { out, status, partial, scaler: Scaler::default(), shown: None }
    }

    pub fn draw(&mut self, frame: &Arc<Frame>, pane: Pane) -> io::Result<Placement> {
        let placement = place((frame.width, frame.height), pane);
        let unchanged_canvas = self.shown.as_ref().is_some_and(|shown| shown.pane == pane && shown.placement == placement);
        if unchanged_canvas && self.shown.as_ref().is_some_and(|shown| Arc::ptr_eq(&shown.source, frame)) {
            return Ok(placement);
        }
        let pixels = self.scaler.scale(frame, placement.width, placement.height);
        let rect = match &self.shown {
            Some(shown) if unchanged_canvas => dirty_rect(&shown.pixels, &pixels, placement.width, placement.height),
            _ => Some(Rect { x: 0, y: 0, width: placement.width, height: placement.height }),
        };
        let current = self.shown.as_ref().map(|shown| shown.image_id);
        let image_id = match (rect, current) {
            (None, Some(id)) => id,
            (Some(rect), Some(id)) if unchanged_canvas && self.partial && small_enough(rect, placement) => {
                self.patch(id, rect, placement.width, &pixels)?;
                id
            }
            _ => self.replace(&pixels, pane, placement)?,
        };
        self.shown = Some(Shown { source: Arc::clone(frame), pixels, pane, placement, image_id });
        Ok(placement)
    }

    fn patch(&mut self, image_id: u32, rect: Rect, width: u32, pixels: &[u8]) -> io::Result<()> {
        self.out.write_all(&kitty::patch(image_id, rect, &zlib(&crop(pixels, width, rect))))?;
        self.out.flush()
    }

    fn replace(&mut self, pixels: &[u8], pane: Pane, placement: Placement) -> io::Result<u32> {
        let previous = self.shown.as_ref().map(|shown| (shown.image_id, shown.pane));
        let image_id = if previous.map(|(id, _)| id) == Some(IMAGE_IDS.0) { IMAGE_IDS.1 } else { IMAGE_IDS.0 };
        let clear: &[u8] = if previous.map(|(_, old)| old) == Some(pane) { b"" } else { b"\x1b[2J" };
        let anchor = Anchor { image_id, col: placement.left / pane.cell_width, x_offset: placement.left % pane.cell_width };
        let retire = previous.map(|(id, _)| kitty::delete(id)).unwrap_or_default();
        let bytes = [
            clear.to_vec(),
            kitty::transmit(&anchor, (placement.width, placement.height), &zlib(pixels)),
            retire,
            status_line(&self.status, pane),
        ]
        .concat();
        self.out.write_all(&bytes)?;
        self.out.flush()?;
        Ok(image_id)
    }
}

struct Stdout;

impl Write for Stdout {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        terminal::write(bytes)?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub fn spawn(slot: Arc<Slot>, shared: Arc<Shared>, on_screen: OnScreen, cell: (u32, u32), status: String, partial: bool) -> io::Result<JoinHandle<()>> {
    thread::Builder::new().name("render".into()).spawn(move || {
        let mut renderer = Renderer::new(Stdout, status, partial);
        let mut seen = 0;
        while let Some((version, frame)) = slot.wait(seen) {
            seen = version;
            match renderer.draw(&frame, terminal::pane(cell)) {
                Ok(placement) => *on_screen.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(placement),
                Err(error) => {
                    shared.fail(format!("could not draw to the terminal: {error}"));
                    return;
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const PANE: Pane = Pane { cols: 10, rows: 11, cell_width: 4, cell_height: 4 };

    fn frame(painted: &[(u32, u32)]) -> Arc<Frame> {
        let (width, height) = (20, 40);
        let mut rgb = vec![0u8; (width * height * 3) as usize];
        for &(x, y) in painted {
            rgb[((y * width + x) * 3) as usize] = 255;
        }
        Arc::new(Frame { width, height, rgb })
    }

    fn draw(renderer: &mut Renderer<Vec<u8>>, frame: &Arc<Frame>, pane: Pane) -> String {
        renderer.out.clear();
        renderer.draw(frame, pane).unwrap();
        String::from_utf8_lossy(&renderer.out).into_owned()
    }

    fn new_renderer(partial: bool) -> Renderer<Vec<u8>> {
        Renderer::new(Vec::new(), "status".into(), partial)
    }

    #[test]
    fn first_frame_clears_and_places_the_whole_image_at_native_size() {
        let mut renderer = new_renderer(true);
        let output = draw(&mut renderer, &frame(&[]), PANE);
        assert!(output.starts_with("\x1b[2J"));
        assert!(output.contains("\x1b[1;3H"));
        assert!(output.contains("a=T,f=24,o=z,t=d,s=20,v=40,i=1,p=1,X=2"));
        assert!(output.contains("status"));
    }

    #[test]
    fn same_frame_again_writes_nothing() {
        let mut renderer = new_renderer(true);
        let first = frame(&[]);
        draw(&mut renderer, &first, PANE);
        assert_eq!(draw(&mut renderer, &first, PANE), "");
        assert_eq!(draw(&mut renderer, &frame(&[]), PANE), "");
    }

    #[test]
    fn small_change_is_patched_into_the_shown_image() {
        let mut renderer = new_renderer(true);
        draw(&mut renderer, &frame(&[]), PANE);
        let output = draw(&mut renderer, &frame(&[(3, 4)]), PANE);
        assert!(output.contains("a=f,f=24,o=z,t=d,i=1,r=1,x=3,y=4,s=1,v=1"));
        assert!(!output.contains("a=T"));
    }

    #[test]
    fn large_change_or_partial_off_replaces_and_retires_the_old_image() {
        let mut renderer = new_renderer(true);
        draw(&mut renderer, &frame(&[]), PANE);
        let output = draw(&mut renderer, &frame(&[(0, 0), (19, 39)]), PANE);
        assert!(output.contains("i=2"));
        assert!(output.contains("a=d,d=I,i=1"));
        assert!(!output.starts_with("\x1b[2J"));
        let mut whole = new_renderer(false);
        draw(&mut whole, &frame(&[]), PANE);
        assert!(draw(&mut whole, &frame(&[(3, 4)]), PANE).contains("a=T"));
    }

    #[test]
    fn resized_pane_clears_and_rescales() {
        let mut renderer = new_renderer(true);
        draw(&mut renderer, &frame(&[]), PANE);
        let bigger = Pane { rows: 21, ..PANE };
        let output = draw(&mut renderer, &frame(&[]), bigger);
        assert!(output.starts_with("\x1b[2J"));
        assert!(output.contains("s=40,v=80"));
    }

    #[test]
    fn placement_is_reported_for_pointer_mapping() {
        let mut renderer = new_renderer(true);
        let placement = renderer.draw(&frame(&[]), PANE).unwrap();
        assert_eq!(placement, Placement { left: 10, width: 20, height: 40 });
    }
}
