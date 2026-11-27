use crate::input::{Event, MouseKind};
use crate::layout::{Layout, Pane, Point, to_device};

const BUTTON_LEFT: i32 = 0;
const BUTTON_MIDDLE: i32 = 1;
const BUTTON_RIGHT: i32 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Down,
    Move,
    Up,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Enter,
    Backspace,
    Delete,
    Tab,
    Up,
    Down,
    Left,
    Right,
    Home,
    Recents,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Touch(Phase, Point),
    Scroll(Point, f32),
    Press(Button),
    Text(String),
    Back,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Gesture {
    pub touching: bool,
    pub last: Option<Point>,
}

pub struct Frame<'a> {
    pub layout: &'a Layout,
    pub video: (u32, u32),
    pub pane: &'a Pane,
    pub pixel_mouse: bool,
}

fn button(name: &str) -> Option<Button> {
    Some(match name {
        "enter" => Button::Enter,
        "backspace" => Button::Backspace,
        "delete" => Button::Delete,
        "tab" => Button::Tab,
        "up" => Button::Up,
        "down" => Button::Down,
        "left" => Button::Left,
        "right" => Button::Right,
        "home" => Button::Home,
        "recents" => Button::Recents,
        _ => return None,
    })
}

fn pixel(value: i64, cell: u32, pixels: bool) -> i64 {
    if pixels { value - 1 } else { (value - 1) * i64::from(cell) + i64::from(cell / 2) }
}

fn mouse(kind: &MouseKind, code: i32, point: Option<Point>, gesture: Gesture) -> (Vec<Action>, Gesture) {
    match (kind, code) {
        (MouseKind::Wheel, direction) => (point.map(|p| Action::Scroll(p, -direction as f32)).into_iter().collect(), gesture),
        (MouseKind::Press, BUTTON_RIGHT) => (vec![Action::Back], gesture),
        (MouseKind::Press, BUTTON_MIDDLE) => (vec![Action::Press(Button::Home)], gesture),
        (_, code) if code != BUTTON_LEFT => (vec![], gesture),
        (MouseKind::Press, _) => match point {
            Some(p) => (vec![Action::Touch(Phase::Down, p)], Gesture { touching: true, last: Some(p) }),
            None => (vec![], gesture),
        },
        _ if !gesture.touching => (vec![], gesture),
        (kind, _) => {
            let Some(target) = point.or(gesture.last) else { return (vec![], gesture) };
            let (phase, touching) = if *kind == MouseKind::Drag { (Phase::Move, true) } else { (Phase::Up, false) };
            (vec![Action::Touch(phase, target)], Gesture { touching, last: Some(target) })
        }
    }
}

pub fn translate(event: &Event, gesture: Gesture, frame: &Frame) -> (Vec<Action>, Gesture) {
    match event {
        Event::Mouse { kind, button, x, y } => {
            let px = pixel(*x, frame.pane.cell_width, frame.pixel_mouse);
            let py = pixel(*y, frame.pane.cell_height, frame.pixel_mouse);
            let point = to_device(frame.layout, frame.video, px, py);
            mouse(kind, *button, point, gesture)
        }
        Event::Text(value) => (vec![Action::Text(value.clone())], gesture),
        Event::Key("back") => (vec![Action::Back], gesture),
        Event::Key(name) => (button(name).map(Action::Press).into_iter().collect(), gesture),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::fit;

    const VIDEO: (u32, u32) = (540, 1212);
    const PANE: Pane = Pane { cols: 60, rows: 50, cell_width: 8, cell_height: 16 };

    fn run(event: Event, gesture: Gesture, pixel_mouse: bool) -> (Vec<Action>, Gesture) {
        let layout = fit(VIDEO, PANE);
        translate(&event, gesture, &Frame { layout: &layout, video: VIDEO, pane: &PANE, pixel_mouse })
    }

    fn inside() -> (i64, i64) {
        (i64::from(fit(VIDEO, PANE).col_offset) + 10, 10)
    }

    fn press(kind: MouseKind, button: i32, (x, y): (i64, i64)) -> Event {
        Event::Mouse { kind, button, x, y }
    }

    fn phase(actions: &[Action]) -> Phase {
        match actions {
            [Action::Touch(phase, _)] => *phase,
            other => panic!("expected one touch, got {other:?}"),
        }
    }

    #[test]
    fn press_drag_release_is_a_touch_gesture() {
        let (x, y) = inside();
        let (actions, gesture) = run(press(MouseKind::Press, 0, (x, y)), Gesture::default(), false);
        assert_eq!(phase(&actions), Phase::Down);
        assert!(gesture.touching);
        let (actions, gesture) = run(press(MouseKind::Drag, 0, (x, y + 1)), gesture, false);
        assert_eq!(phase(&actions), Phase::Move);
        let (actions, gesture) = run(press(MouseKind::Release, 0, (x, y + 1)), gesture, false);
        assert_eq!(phase(&actions), Phase::Up);
        assert!(!gesture.touching);
    }

    #[test]
    fn release_outside_image_lifts_at_last_point() {
        let (_, gesture) = run(press(MouseKind::Press, 0, inside()), Gesture::default(), false);
        let (actions, _) = run(press(MouseKind::Release, 0, (1, 1)), gesture, false);
        assert_eq!(actions, vec![Action::Touch(Phase::Up, gesture.last.unwrap())]);
    }

    #[test]
    fn press_outside_image_and_stray_drag_do_nothing() {
        assert_eq!(run(press(MouseKind::Press, 0, (1, 1)), Gesture::default(), false).0, vec![]);
        assert_eq!(run(press(MouseKind::Drag, 0, inside()), Gesture::default(), false).0, vec![]);
    }

    #[test]
    fn wheel_right_and_middle_buttons() {
        let wheel = run(press(MouseKind::Wheel, 1, inside()), Gesture::default(), false).0;
        assert!(matches!(wheel[..], [Action::Scroll(_, amount)] if amount < 0.0));
        assert_eq!(run(press(MouseKind::Press, 2, inside()), Gesture::default(), false).0, vec![Action::Back]);
        assert_eq!(
            run(press(MouseKind::Press, 1, inside()), Gesture::default(), false).0,
            vec![Action::Press(Button::Home)]
        );
    }

    #[test]
    fn pixel_coordinates_match_cell_centres() {
        let (col, row) = inside();
        let x = (col - 1) * 8 + 4 + 1;
        let y = (row - 1) * 16 + 8 + 1;
        let by_cell = run(press(MouseKind::Press, 0, (col, row)), Gesture::default(), false).0;
        let by_pixel = run(press(MouseKind::Press, 0, (x, y)), Gesture::default(), true).0;
        assert_eq!(by_cell, by_pixel);
    }

    #[test]
    fn keys_text_and_quit() {
        assert_eq!(run(Event::Key("enter"), Gesture::default(), false).0, vec![Action::Press(Button::Enter)]);
        assert_eq!(run(Event::Key("back"), Gesture::default(), false).0, vec![Action::Back]);
        assert_eq!(run(Event::Text("hi".into()), Gesture::default(), false).0, vec![Action::Text("hi".into())]);
        assert_eq!(run(Event::Key("quit"), Gesture::default(), false).0, vec![]);
    }
}
