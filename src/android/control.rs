use crate::controller::{Action, Button, Phase};
use crate::layout::{Position, to_pixels};

const TYPE_INJECT_KEYCODE: u8 = 0;
const TYPE_INJECT_TEXT: u8 = 1;
const TYPE_INJECT_TOUCH_EVENT: u8 = 2;
const TYPE_INJECT_SCROLL_EVENT: u8 = 3;
const TYPE_BACK_OR_SCREEN_ON: u8 = 4;

const POINTER_ID_GENERIC_FINGER: i64 = -2;
const MAX_TEXT_BYTES: usize = 300;

const ACTION_DOWN: u8 = 0;
const ACTION_UP: u8 = 1;
const ACTION_MOVE: u8 = 2;

const KEYCODE_HOME: i32 = 3;
const KEYCODE_DPAD_UP: i32 = 19;
const KEYCODE_DPAD_DOWN: i32 = 20;
const KEYCODE_DPAD_LEFT: i32 = 21;
const KEYCODE_DPAD_RIGHT: i32 = 22;
const KEYCODE_TAB: i32 = 61;
const KEYCODE_ENTER: i32 = 66;
const KEYCODE_DEL: i32 = 67;
const KEYCODE_FORWARD_DEL: i32 = 112;
const KEYCODE_APP_SWITCH: i32 = 187;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Point {
    x: i32,
    y: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size {
    pub width: u16,
    pub height: u16,
}

fn position(point: Point, size: Size) -> Vec<u8> {
    [
        &point.x.to_be_bytes()[..],
        &point.y.to_be_bytes(),
        &size.width.to_be_bytes(),
        &size.height.to_be_bytes(),
    ]
    .concat()
}

fn touch(action: u8, point: Point, size: Size) -> Vec<u8> {
    let pressure: u16 = if action == ACTION_UP { 0 } else { 0xFFFF };
    [
        &[TYPE_INJECT_TOUCH_EVENT, action][..],
        &POINTER_ID_GENERIC_FINGER.to_be_bytes(),
        &position(point, size),
        &pressure.to_be_bytes(),
        &0i32.to_be_bytes(),
        &0i32.to_be_bytes(),
    ]
    .concat()
}

fn fixed_i16(value: f32) -> i16 {
    (value * 32768.0).round().clamp(-32768.0, 32767.0) as i16
}

fn scroll(point: Point, size: Size, vertical: f32) -> Vec<u8> {
    [
        &[TYPE_INJECT_SCROLL_EVENT][..],
        &position(point, size),
        &0i16.to_be_bytes(),
        &fixed_i16(vertical / 16.0).to_be_bytes(),
        &0i32.to_be_bytes(),
    ]
    .concat()
}

fn keycode(action: u8, code: i32) -> Vec<u8> {
    [
        &[TYPE_INJECT_KEYCODE, action][..],
        &code.to_be_bytes(),
        &0i32.to_be_bytes(),
        &0i32.to_be_bytes(),
    ]
    .concat()
}

fn key_press(code: i32) -> Vec<u8> {
    [keycode(ACTION_DOWN, code), keycode(ACTION_UP, code)].concat()
}

fn utf8_chunks(value: &str) -> Vec<&str> {
    let mut chunks = Vec::new();
    let mut start = 0;
    for (index, ch) in value.char_indices() {
        if index + ch.len_utf8() - start > MAX_TEXT_BYTES {
            chunks.push(&value[start..index]);
            start = index;
        }
    }
    if start < value.len() {
        chunks.push(&value[start..]);
    }
    chunks
}

fn text(value: &str) -> Vec<u8> {
    utf8_chunks(value)
        .into_iter()
        .flat_map(|chunk| {
            [
                &[TYPE_INJECT_TEXT][..],
                &(chunk.len() as u32).to_be_bytes(),
                chunk.as_bytes(),
            ]
            .concat()
        })
        .collect()
}

fn android_keycode(button: Button) -> i32 {
    match button {
        Button::Enter => KEYCODE_ENTER,
        Button::Backspace => KEYCODE_DEL,
        Button::Delete => KEYCODE_FORWARD_DEL,
        Button::Tab => KEYCODE_TAB,
        Button::Up => KEYCODE_DPAD_UP,
        Button::Down => KEYCODE_DPAD_DOWN,
        Button::Left => KEYCODE_DPAD_LEFT,
        Button::Right => KEYCODE_DPAD_RIGHT,
        Button::Home => KEYCODE_HOME,
        Button::Recents => KEYCODE_APP_SWITCH,
    }
}

fn point(position: Position, size: Size) -> Point {
    let (x, y) = to_pixels(position, (u32::from(size.width), u32::from(size.height)));
    Point { x, y }
}

pub fn encode(action: &Action, size: Size) -> Vec<u8> {
    match action {
        Action::Touch(Phase::Down, position) => touch(ACTION_DOWN, point(*position, size), size),
        Action::Touch(Phase::Move, position) => touch(ACTION_MOVE, point(*position, size), size),
        Action::Touch(Phase::Up, position) => touch(ACTION_UP, point(*position, size), size),
        Action::Scroll(position, amount) => scroll(point(*position, size), size, *amount),
        Action::Press(button) => key_press(android_keycode(*button)),
        Action::Text(value) => text(value),
        Action::Back => back_or_screen_on(),
    }
}

fn back_or_screen_on() -> Vec<u8> {
    vec![TYPE_BACK_OR_SCREEN_ON, ACTION_DOWN, TYPE_BACK_OR_SCREEN_ON, ACTION_UP]
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: Size = Size { width: 540, height: 1212 };

    fn be_i32(bytes: &[u8]) -> i32 {
        i32::from_be_bytes(bytes.try_into().unwrap())
    }

    fn be_u16(bytes: &[u8]) -> u16 {
        u16::from_be_bytes(bytes.try_into().unwrap())
    }

    #[test]
    fn touch_down_encodes_finger_pointer_and_full_pressure() {
        let message = touch(ACTION_DOWN, Point { x: 10, y: 20 }, SIZE);
        assert_eq!(message.len(), 32);
        assert_eq!(&message[..2], &[2, ACTION_DOWN]);
        assert_eq!(i64::from_be_bytes(message[2..10].try_into().unwrap()), -2);
        assert_eq!((be_i32(&message[10..14]), be_i32(&message[14..18])), (10, 20));
        assert_eq!((be_u16(&message[18..20]), be_u16(&message[20..22])), (540, 1212));
        assert_eq!(be_u16(&message[22..24]), 0xFFFF);
        assert_eq!(&message[24..], &[0; 8]);
    }

    #[test]
    fn touch_up_releases_pressure() {
        let message = touch(ACTION_UP, Point { x: 1, y: 2 }, SIZE);
        assert_eq!(be_u16(&message[22..24]), 0);
    }

    #[test]
    fn scroll_one_notch_down_is_negative_sixteenth_of_range() {
        let message = scroll(Point { x: 5, y: 6 }, SIZE, -1.0);
        assert_eq!(message.len(), 21);
        assert_eq!(message[0], 3);
        assert_eq!(i16::from_be_bytes(message[13..15].try_into().unwrap()), 0);
        assert_eq!(i16::from_be_bytes(message[15..17].try_into().unwrap()), -2048);
    }

    #[test]
    fn scroll_is_clamped_to_protocol_range() {
        let message = scroll(Point { x: 0, y: 0 }, SIZE, 40.0);
        assert_eq!(i16::from_be_bytes(message[15..17].try_into().unwrap()), 0x7FFF);
    }

    #[test]
    fn key_press_sends_down_then_up() {
        let message = key_press(KEYCODE_HOME);
        assert_eq!(message.len(), 28);
        assert_eq!(&message[..2], &[0, ACTION_DOWN]);
        assert_eq!(be_i32(&message[2..6]), KEYCODE_HOME);
        assert_eq!(&message[14..16], &[0, ACTION_UP]);
    }

    #[test]
    fn text_is_length_prefixed_utf8() {
        let message = text("hé");
        assert_eq!(message[0], 1);
        assert_eq!(u32::from_be_bytes(message[1..5].try_into().unwrap()), 3);
        assert_eq!(&message[5..], "hé".as_bytes());
    }

    #[test]
    fn long_text_is_split_into_protocol_sized_messages() {
        let message = text(&"a".repeat(650));
        let mut lengths = Vec::new();
        let mut offset = 0;
        while offset < message.len() {
            let size = u32::from_be_bytes(message[offset + 1..offset + 5].try_into().unwrap()) as usize;
            lengths.push(size);
            offset += 5 + size;
        }
        assert_eq!(lengths, vec![300, 300, 50]);
    }

    #[test]
    fn split_never_breaks_a_multibyte_character() {
        let message = text(&"é".repeat(200));
        let size = u32::from_be_bytes(message[1..5].try_into().unwrap()) as usize;
        assert!(std::str::from_utf8(&message[5..5 + size]).is_ok());
    }

    #[test]
    fn actions_encode_to_matching_messages() {
        let centre = Position { x: 0.5, y: 0.5 };
        assert_eq!(encode(&Action::Touch(Phase::Move, centre), SIZE), touch(ACTION_MOVE, Point { x: 270, y: 606 }, SIZE));
        assert_eq!(encode(&Action::Press(Button::Recents), SIZE), key_press(KEYCODE_APP_SWITCH));
        assert_eq!(encode(&Action::Back, SIZE), back_or_screen_on());
        assert_eq!(encode(&Action::Text("x".into()), SIZE), text("x"));
    }

    #[test]
    fn back_or_screen_on_sends_down_then_up() {
        assert_eq!(back_or_screen_on(), vec![4, 0, 4, 1]);
    }
}
