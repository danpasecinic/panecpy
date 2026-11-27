use crate::input::{Event, MouseKind, parse};
use crate::layout::{Pane, Placement, Position};

const BUTTON_LEFT: i32 = 0;
const BUTTON_MIDDLE: i32 = 1;
const BUTTON_RIGHT: i32 = 2;
const MAX_PENDING_INPUT: usize = 1 << 20;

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
    Touch(Phase, Position),
    Scroll(Position, f32),
    Press(Button),
    Text(String),
    Back,
}

#[derive(Debug, Default, PartialEq)]
pub struct Input {
    pub actions: Vec<Action>,
    pub quit: bool,
}

pub struct Controller {
    pending: Vec<u8>,
    touching: Option<Position>,
    pixel_mouse: bool,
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

impl Controller {
    pub fn new(pixel_mouse: bool) -> Self {
        Self { pending: Vec::new(), touching: None, pixel_mouse }
    }

    pub fn waiting_for_more(&self) -> bool {
        !self.pending.is_empty()
    }

    pub fn feed(&mut self, bytes: &[u8], pane: &Pane, placement: Option<&Placement>) -> Input {
        let flush = bytes.is_empty() && !self.pending.is_empty();
        self.pending.extend_from_slice(bytes);
        let (events, consumed) = parse(&self.pending, flush);
        self.pending.drain(..consumed);
        if self.pending.len() > MAX_PENDING_INPUT {
            self.pending.clear();
        }
        let mut input = Input::default();
        for event in &events {
            if *event == Event::Key("quit") {
                input.quit = true;
                break;
            }
            input.actions.extend(self.translate(event, pane, placement));
        }
        input
    }

    pub fn release(&mut self) -> Option<Action> {
        self.touching.take().map(|last| Action::Touch(Phase::Up, last))
    }

    fn translate(&mut self, event: &Event, pane: &Pane, placement: Option<&Placement>) -> Vec<Action> {
        match event {
            Event::Mouse { kind, button, x, y } => {
                let (pixel_x, pixel_y) = if self.pixel_mouse { (x - 1, y - 1) } else { pane.pointer_pixel(*x, *y) };
                let position = placement.and_then(|placement| placement.position(pixel_x, pixel_y));
                self.mouse(kind, *button, position)
            }
            Event::Text(value) => vec![Action::Text(value.clone())],
            Event::Key("back") => vec![Action::Back],
            Event::Key(name) => button(name).map(Action::Press).into_iter().collect(),
        }
    }

    fn mouse(&mut self, kind: &MouseKind, code: i32, position: Option<Position>) -> Vec<Action> {
        match (kind, code) {
            (MouseKind::Wheel, direction) => {
                position.map(|target| Action::Scroll(target, -direction as f32)).into_iter().collect()
            }
            (MouseKind::Press, BUTTON_RIGHT) => vec![Action::Back],
            (MouseKind::Press, BUTTON_MIDDLE) => vec![Action::Press(Button::Home)],
            (_, code) if code != BUTTON_LEFT => vec![],
            (MouseKind::Press, _) => {
                self.touching = position;
                position.map(|target| Action::Touch(Phase::Down, target)).into_iter().collect()
            }
            (MouseKind::Drag, _) => {
                self.touching = self.touching.map(|last| position.unwrap_or(last));
                self.touching.map(|target| Action::Touch(Phase::Move, target)).into_iter().collect()
            }
            (MouseKind::Release, _) => {
                let lifted = self.touching.take().map(|last| position.unwrap_or(last));
                lifted.map(|target| Action::Touch(Phase::Up, target)).into_iter().collect()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PANE: Pane = Pane { cols: 60, rows: 50, cell_width: 10, cell_height: 20 };
    const PLACEMENT: Placement = Placement { left: 100, width: 400, height: 900 };

    fn feed(controller: &mut Controller, bytes: &[u8]) -> Input {
        controller.feed(bytes, &PANE, Some(&PLACEMENT))
    }

    fn mouse(code: u32, col: u32, row: u32, final_byte: char) -> Vec<u8> {
        format!("\x1b[<{code};{col};{row}{final_byte}").into_bytes()
    }

    fn phases(input: &Input) -> Vec<Phase> {
        input
            .actions
            .iter()
            .filter_map(|action| match action {
                Action::Touch(phase, _) => Some(*phase),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn press_drag_release_is_one_touch_gesture() {
        let mut controller = Controller::new(false);
        let bytes = [mouse(0, 20, 5, 'M'), mouse(32, 21, 6, 'M'), mouse(0, 21, 6, 'm')].concat();
        assert_eq!(phases(&feed(&mut controller, &bytes)), vec![Phase::Down, Phase::Move, Phase::Up]);
        assert_eq!(controller.release(), None);
    }

    #[test]
    fn press_outside_the_image_starts_nothing() {
        let mut controller = Controller::new(false);
        let bytes = [mouse(0, 1, 1, 'M'), mouse(32, 20, 5, 'M'), mouse(0, 20, 5, 'm')].concat();
        assert_eq!(feed(&mut controller, &bytes).actions, vec![]);
    }

    #[test]
    fn release_outside_the_image_lifts_at_the_last_position() {
        let mut controller = Controller::new(false);
        let down = feed(&mut controller, &mouse(0, 20, 5, 'M'));
        let Action::Touch(_, start) = down.actions[0] else { panic!("expected touch") };
        let up = feed(&mut controller, &mouse(0, 1, 1, 'm'));
        assert_eq!(up.actions, vec![Action::Touch(Phase::Up, start)]);
    }

    #[test]
    fn quitting_mid_drag_releases_the_finger() {
        let mut controller = Controller::new(false);
        let input = feed(&mut controller, &[mouse(0, 20, 5, 'M'), b"\x11".to_vec()].concat());
        assert!(input.quit);
        assert!(matches!(controller.release(), Some(Action::Touch(Phase::Up, _))));
    }

    #[test]
    fn mouse_is_ignored_until_an_image_is_on_screen() {
        let mut controller = Controller::new(false);
        let input = controller.feed(&mouse(0, 20, 5, 'M'), &PANE, None);
        assert_eq!(input.actions, vec![]);
        assert_eq!(controller.feed(b"\x05", &PANE, None).actions, vec![Action::Press(Button::Home)]);
    }

    #[test]
    fn wheel_right_and_middle_buttons() {
        let mut controller = Controller::new(false);
        let input =
            feed(&mut controller, &[mouse(65, 20, 5, 'M'), mouse(2, 20, 5, 'M'), mouse(1, 20, 5, 'M')].concat());
        assert!(matches!(input.actions[0], Action::Scroll(_, amount) if amount < 0.0));
        assert_eq!(input.actions[1..], [Action::Back, Action::Press(Button::Home)]);
    }

    #[test]
    fn pixel_reports_match_cell_centres() {
        let mut by_cell = Controller::new(false);
        let mut by_pixel = Controller::new(true);
        let (x, y) = PANE.pointer_pixel(20, 5);
        assert_eq!(
            feed(&mut by_cell, &mouse(0, 20, 5, 'M')),
            feed(&mut by_pixel, &mouse(0, (x + 1) as u32, (y + 1) as u32, 'M'))
        );
    }

    #[test]
    fn lone_escape_waits_for_a_flush_then_goes_back() {
        let mut controller = Controller::new(false);
        assert_eq!(feed(&mut controller, b"\x1b").actions, vec![]);
        assert!(controller.waiting_for_more());
        assert_eq!(feed(&mut controller, b"").actions, vec![Action::Back]);
        assert!(!controller.waiting_for_more());
    }

    #[test]
    fn split_escape_sequence_is_joined_across_reads() {
        let mut controller = Controller::new(false);
        assert_eq!(feed(&mut controller, b"\x1b[").actions, vec![]);
        assert_eq!(feed(&mut controller, b"A").actions, vec![Action::Press(Button::Up)]);
    }

    #[test]
    fn keys_and_text() {
        let mut controller = Controller::new(false);
        assert_eq!(
            feed(&mut controller, b"hi\r\x12").actions,
            vec![Action::Text("hi".into()), Action::Press(Button::Enter), Action::Press(Button::Recents)]
        );
    }
}
