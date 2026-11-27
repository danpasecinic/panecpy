use std::io;
use std::time::{Duration, Instant};

use crate::layout::Pane;

const DEFAULT_CELL: (u32, u32) = (8, 16);
const ENTER: &[u8] = b"\x1b[?1049h\x1b[?25l\x1b[?1002h\x1b[?1006h\x1b[?2004h\x1b[2J";
const PIXEL_MOUSE_ON: &[u8] = b"\x1b[?1016h";
const LEAVE: &[u8] = b"\x1b_Ga=d,d=A,q=2\x1b\\\x1b[?2004l\x1b[?1016l\x1b[?1006l\x1b[?1002l\x1b[?25h\x1b[?1049l";

pub struct Capabilities {
    pub cell: (u32, u32),
    pub pixel_mouse: bool,
}

pub struct RawMode {
    saved: libc::termios,
}

pub fn write(bytes: &[u8]) -> io::Result<()> {
    let mut rest = bytes;
    while !rest.is_empty() {
        let written = unsafe { libc::write(libc::STDOUT_FILENO, rest.as_ptr().cast(), rest.len()) };
        if written < 0 {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted || error.kind() == io::ErrorKind::WouldBlock {
                poll(libc::STDOUT_FILENO, libc::POLLOUT, 100);
                continue;
            }
            return Err(error);
        }
        rest = &rest[written as usize..];
    }
    Ok(())
}

fn poll(fd: i32, events: i16, timeout_ms: i32) -> bool {
    let mut descriptor = libc::pollfd { fd, events, revents: 0 };
    unsafe { libc::poll(&mut descriptor, 1, timeout_ms) > 0 }
}

impl RawMode {
    pub fn enter() -> io::Result<Self> {
        let mut saved: libc::termios = unsafe { std::mem::zeroed() };
        if unsafe { libc::tcgetattr(libc::STDIN_FILENO, &mut saved) } != 0 {
            return Err(io::Error::last_os_error());
        }
        let mut raw = saved;
        unsafe { libc::cfmakeraw(&mut raw) };
        if unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSADRAIN, &raw) } != 0 {
            return Err(io::Error::last_os_error());
        }
        write(ENTER)?;
        Ok(Self { saved })
    }
}

impl Drop for RawMode {
    fn drop(&mut self) {
        let _ = write(LEAVE);
        unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSADRAIN, &self.saved) };
    }
}

pub fn read_input(timeout: Duration) -> io::Result<Vec<u8>> {
    if !poll(libc::STDIN_FILENO, libc::POLLIN, timeout.as_millis() as i32) {
        return Ok(Vec::new());
    }
    let mut buffer = vec![0u8; 65536];
    let read = unsafe { libc::read(libc::STDIN_FILENO, buffer.as_mut_ptr().cast(), buffer.len()) };
    match read {
        0 => Err(io::Error::new(io::ErrorKind::UnexpectedEof, "terminal closed")),
        n if n < 0 => {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted { Ok(Vec::new()) } else { Err(error) }
        }
        n => {
            buffer.truncate(n as usize);
            Ok(buffer)
        }
    }
}

fn find_reply<'a>(data: &'a [u8], prefix: &[u8], terminator: u8) -> Option<&'a [u8]> {
    let start = data.windows(prefix.len()).position(|window| window == prefix)? + prefix.len();
    let length = data[start..].iter().position(|&byte| byte == terminator)?;
    Some(&data[start..start + length])
}

pub fn parse_probe(replies: &[u8]) -> Capabilities {
    let cell = find_reply(replies, b"\x1b[6;", b't')
        .and_then(|body| std::str::from_utf8(body).ok())
        .and_then(|body| body.split_once(';'))
        .and_then(|(height, width)| Some((width.parse().ok()?, height.parse().ok()?)))
        .filter(|&(width, height): &(u32, u32)| width > 0 && height > 0)
        .unwrap_or(DEFAULT_CELL);
    let pixel_mouse = find_reply(replies, b"\x1b[?1016;", b'$').is_some_and(|state| matches!(state, b"1" | b"2" | b"3"));
    Capabilities { cell, pixel_mouse }
}

pub fn probe() -> io::Result<Capabilities> {
    write(b"\x1b[16t\x1b[?1016$p\x1b[c")?;
    let deadline = Instant::now() + Duration::from_secs(1);
    let mut replies = Vec::new();
    while find_reply(&replies, b"\x1b[?", b'c').is_none() {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        let chunk = read_input(remaining)?;
        if chunk.is_empty() {
            break;
        }
        replies.extend(chunk);
    }
    let capabilities = parse_probe(&replies);
    if capabilities.pixel_mouse {
        write(PIXEL_MOUSE_ON)?;
    }
    Ok(capabilities)
}

pub fn pane(fallback_cell: (u32, u32)) -> Pane {
    let mut size: libc::winsize = unsafe { std::mem::zeroed() };
    unsafe { libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut size) };
    let (cols, rows) = (u32::from(size.ws_col).max(1), u32::from(size.ws_row).max(1));
    let cell = |pixels: u16, count: u32, fallback: u32| if pixels > 0 { (u32::from(pixels) / count).max(1) } else { fallback };
    Pane {
        cols,
        rows,
        cell_width: cell(size.ws_xpixel, cols, fallback_cell.0),
        cell_height: cell(size.ws_ypixel, rows, fallback_cell.1),
    }
}

pub fn status_line(text: &str, row: u32, cols: u32) -> Vec<u8> {
    let visible: String = text.chars().take(cols.saturating_sub(1) as usize).collect();
    format!("\x1b[{row};1H\x1b[2K\x1b[2m{visible}\x1b[0m").into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_replies_give_cell_size_and_pixel_mouse() {
        let capabilities = parse_probe(b"\x1b[6;16;8t\x1b[?1016;2$y\x1b[?62;22c");
        assert_eq!(capabilities.cell, (8, 16));
        assert!(capabilities.pixel_mouse);
    }

    #[test]
    fn missing_replies_fall_back_to_defaults() {
        let capabilities = parse_probe(b"\x1b[?62;22c");
        assert_eq!(capabilities.cell, DEFAULT_CELL);
        assert!(!capabilities.pixel_mouse);
    }

    #[test]
    fn unsupported_pixel_mouse_is_not_enabled() {
        assert!(!parse_probe(b"\x1b[?1016;0$y").pixel_mouse);
    }

    #[test]
    fn status_line_is_truncated_to_the_pane() {
        let line = String::from_utf8(status_line("abcdef", 3, 4)).unwrap();
        assert!(line.starts_with("\x1b[3;1H"));
        assert!(line.contains("abc\x1b[0m"));
        assert!(!line.contains("abcd"));
    }
}
