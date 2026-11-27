#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MouseKind {
    Press,
    Release,
    Drag,
    Wheel,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Mouse { kind: MouseKind, button: i32, x: i64, y: i64 },
    Key(&'static str),
    Text(String),
}

type Parsed = (Vec<Event>, usize);

const PASTE_START: &[u8] = b"\x1b[200~";
const PASTE_END: &[u8] = b"\x1b[201~";
const SGR_MOUSE_START: &[u8] = b"\x1b[<";
const MAX_PENDING_SEQUENCE: usize = 64;
const MAX_PASTE: usize = 64 * 1024;
const MOUSE_MOTION_FLAG: i64 = 32;
const MOUSE_WHEEL_FLAG: i64 = 64;
const MOUSE_NO_BUTTON: i32 = 3;

fn control_key(byte: u8) -> Option<&'static str> {
    match byte {
        b'\r' | b'\n' => Some("enter"),
        0x7F | 0x08 => Some("backspace"),
        b'\t' => Some("tab"),
        0x05 => Some("home"),
        0x12 => Some("recents"),
        0x11 | 0x03 => Some("quit"),
        _ => None,
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|window| window == needle)
}

fn lossy(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn sgr_mouse(buffer: &[u8], flush: bool) -> Option<Option<Parsed>> {
    if !buffer.starts_with(SGR_MOUSE_START) {
        return None;
    }
    let body_start = SGR_MOUSE_START.len();
    let Some(end) = buffer.iter().position(|&byte| byte == b'M' || byte == b'm') else {
        let plausible = buffer[body_start..].iter().all(|&byte| byte.is_ascii_digit() || byte == b';');
        return match (plausible, flush) {
            (false, _) => None,
            (true, false) => Some(None),
            (true, true) => Some(Some((vec![], buffer.len()))),
        };
    };
    let fields: Vec<i64> = std::str::from_utf8(&buffer[body_start..end])
        .ok()?
        .split(';')
        .map(|field| field.parse().ok())
        .collect::<Option<_>>()?;
    let [code, x, y] = fields[..] else { return None };
    let button = (code & 3) as i32;
    let event = |kind, button| vec![Event::Mouse { kind, button, x, y }];
    let events = if code & MOUSE_WHEEL_FLAG != 0 {
        match button {
            0 => event(MouseKind::Wheel, -1),
            1 => event(MouseKind::Wheel, 1),
            _ => vec![],
        }
    } else if code & MOUSE_MOTION_FLAG != 0 {
        if button == MOUSE_NO_BUTTON { vec![] } else { event(MouseKind::Drag, button) }
    } else if buffer[end] == b'M' {
        event(MouseKind::Press, button)
    } else {
        event(MouseKind::Release, button)
    };
    Some(Some((events, end + 1)))
}

fn csi_length(buffer: &[u8]) -> Option<usize> {
    let mut index = 2;
    while index < buffer.len() && (0x30..=0x3F).contains(&buffer[index]) {
        index += 1;
    }
    while index < buffer.len() && (0x20..=0x2F).contains(&buffer[index]) {
        index += 1;
    }
    (index < buffer.len() && (0x40..=0x7E).contains(&buffer[index])).then_some(index + 1)
}

fn named_sequence(sequence: &[u8]) -> Option<&'static str> {
    match sequence {
        b"\x1b[A" | b"\x1bOA" => Some("up"),
        b"\x1b[B" | b"\x1bOB" => Some("down"),
        b"\x1b[C" | b"\x1bOC" => Some("right"),
        b"\x1b[D" | b"\x1bOD" => Some("left"),
        b"\x1b[3~" => Some("delete"),
        _ => None,
    }
}

fn paste(buffer: &[u8], flush: bool) -> Option<Parsed> {
    let body = &buffer[PASTE_START.len()..];
    match find(body, PASTE_END) {
        Some(end) => Some((vec![Event::Text(lossy(&body[..end]))], PASTE_START.len() + end + PASTE_END.len())),
        None if flush || body.len() > MAX_PASTE => {
            let take = body.len().min(MAX_PASTE);
            Some((vec![Event::Text(lossy(&body[..take]))], PASTE_START.len() + take))
        }
        None => None,
    }
}

fn sequence(buffer: &[u8], flush: bool) -> Option<Parsed> {
    let length = if buffer[1] == b'[' { csi_length(buffer) } else { (buffer.len() >= 3).then_some(3) };
    match length {
        Some(length) => {
            let events = named_sequence(&buffer[..length]).map(Event::Key).into_iter().collect();
            Some((events, length))
        }
        None if !flush && buffer.len() < MAX_PENDING_SEQUENCE => None,
        None => Some((vec![], buffer.len())),
    }
}

fn escape(buffer: &[u8], flush: bool) -> Option<Parsed> {
    if buffer.starts_with(PASTE_START) {
        return paste(buffer, flush);
    }
    if let Some(mouse) = sgr_mouse(buffer, flush) {
        return mouse;
    }
    match buffer.get(1) {
        None if !flush => None,
        Some(b'[' | b'O') => sequence(buffer, flush),
        _ => Some((vec![Event::Key("back")], 1)),
    }
}

fn text_run(buffer: &[u8], flush: bool) -> (String, usize) {
    let end = buffer.iter().position(|&byte| byte < 0x20 || byte == 0x7F).unwrap_or(buffer.len());
    match std::str::from_utf8(&buffer[..end]) {
        Ok(text) => (text.to_owned(), end),
        Err(error) if error.error_len().is_none() && end == buffer.len() && !flush => {
            let valid = error.valid_up_to();
            (lossy(&buffer[..valid]), valid)
        }
        Err(_) => (lossy(&buffer[..end]), end),
    }
}

pub fn parse(buffer: &[u8], flush: bool) -> (Vec<Event>, usize) {
    let mut events = Vec::new();
    let mut position = 0;
    while position < buffer.len() {
        let rest = &buffer[position..];
        let first = rest[0];
        if first == 0x1B {
            let Some((parsed, consumed)) = escape(rest, flush) else {
                break;
            };
            events.extend(parsed);
            position += consumed;
        } else if let Some(name) = control_key(first) {
            events.push(Event::Key(name));
            position += 1;
        } else if first < 0x20 {
            position += 1;
        } else {
            let (value, consumed) = text_run(rest, flush);
            if consumed == 0 {
                break;
            }
            match events.last_mut() {
                Some(Event::Text(previous)) => previous.push_str(&value),
                _ => events.push(Event::Text(value)),
            }
            position += consumed;
        }
    }
    (events, position)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mouse(kind: MouseKind, button: i32, x: i64, y: i64) -> Event {
        Event::Mouse { kind, button, x, y }
    }

    fn all(buffer: &[u8]) -> Vec<Event> {
        let (events, consumed) = parse(buffer, false);
        assert_eq!(consumed, buffer.len());
        events
    }

    #[test]
    fn left_press_and_release() {
        assert_eq!(
            all(b"\x1b[<0;12;34M\x1b[<0;12;34m"),
            vec![mouse(MouseKind::Press, 0, 12, 34), mouse(MouseKind::Release, 0, 12, 34)]
        );
    }

    #[test]
    fn drag_wheel_and_other_buttons() {
        assert_eq!(all(b"\x1b[<32;5;6M"), vec![mouse(MouseKind::Drag, 0, 5, 6)]);
        assert_eq!(
            all(b"\x1b[<64;1;2M\x1b[<65;1;2M"),
            vec![mouse(MouseKind::Wheel, -1, 1, 2), mouse(MouseKind::Wheel, 1, 1, 2)]
        );
        assert_eq!(
            all(b"\x1b[<2;1;1M\x1b[<1;1;1M"),
            vec![mouse(MouseKind::Press, 2, 1, 1), mouse(MouseKind::Press, 1, 1, 1)]
        );
    }

    #[test]
    fn motion_without_button_is_ignored() {
        assert_eq!(all(b"\x1b[<35;1;1M"), vec![]);
    }

    #[test]
    fn incomplete_mouse_sequence_is_kept() {
        assert_eq!(parse(b"\x1b[<0;12", false), (vec![], 0));
    }

    #[test]
    fn named_keys_and_arrows() {
        assert_eq!(
            all(b"\r\x7f\t\x05\x12\x11"),
            ["enter", "backspace", "tab", "home", "recents", "quit"].map(Event::Key).to_vec()
        );
        assert_eq!(all(b"\x1b[A\x1b[B\x1b[C\x1b[D"), ["up", "down", "right", "left"].map(Event::Key).to_vec());
    }

    #[test]
    fn lone_escape_waits_then_becomes_back() {
        assert_eq!(parse(b"\x1b", false), (vec![], 0));
        assert_eq!(parse(b"\x1b", true), (vec![Event::Key("back")], 1));
    }

    #[test]
    fn unknown_sequences_are_dropped() {
        assert_eq!(all(b"\x1b[6;16;8tA"), vec![Event::Text("A".into())]);
        assert_eq!(all(b"\x1b[?1016;2$y"), vec![]);
    }

    #[test]
    fn flushed_partial_sequences_are_dropped_not_typed() {
        assert_eq!(parse(b"\x1b[<0;12", true), (vec![], 7));
    }

    #[test]
    fn horizontal_wheel_is_ignored() {
        assert_eq!(all(b"\x1b[<66;1;1M\x1b[<67;1;1M"), vec![]);
    }

    #[test]
    fn unterminated_paste_is_capped_and_flushed() {
        let (events, consumed) = parse(b"\x1b[200~abc", true);
        assert_eq!((events, consumed), (vec![Event::Text("abc".into())], 9));
        let huge = [PASTE_START, &vec![b'x'; MAX_PASTE + 10]].concat();
        let (events, consumed) = parse(&huge, false);
        assert_eq!(consumed, huge.len());
        assert!(matches!(&events[..], [Event::Text(text)] if text.len() == MAX_PASTE + 10));
    }

    #[test]
    fn stray_utf8_lead_byte_does_not_stall_parsing() {
        let (events, consumed) = parse(b"\xc3\x1b[A", false);
        assert_eq!(consumed, 4);
        assert_eq!(events.last(), Some(&Event::Key("up")));
    }

    #[test]
    fn printable_runs_become_one_text_event() {
        assert_eq!(all("héllo wörld".as_bytes()), vec![Event::Text("héllo wörld".into())]);
    }

    #[test]
    fn incomplete_utf8_is_kept() {
        let bytes = "é".as_bytes();
        let buffer = [b"a", &bytes[..1]].concat();
        assert_eq!(parse(&buffer, false), (vec![Event::Text("a".into())], 1));
    }

    #[test]
    fn bracketed_paste_is_text() {
        assert_eq!(all(b"\x1b[200~pasted\ntext\x1b[201~"), vec![Event::Text("pasted\ntext".into())]);
    }
}
