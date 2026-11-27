use std::ffi::OsString;

use lexopt::prelude::*;

const DEFAULT_MAX_SIZE: u32 = 1920;
const DEFAULT_FPS: u32 = 60;
const DEFAULT_BIT_RATE: u32 = 8_000_000;

const VERSION: &str = concat!("panecpy ", env!("CARGO_PKG_VERSION"));

pub const USAGE: &str = "\
Usage: panecpy [options]

Mirror and control an Android phone inside a terminal pane that supports the
kitty graphics protocol (Rex, Ghostty, kitty, WezTerm).

Options:
  -s, --serial <SERIAL>   adb serial of the phone (default: the only one connected)
  -m, --max-size <PIXELS> longest video side in pixels (default: 1920)
      --fps <N>           maximum frames per second (default: 60)
      --bit-rate <BPS>    video bit rate (default: 8000000)
      --no-partial        always redraw whole frames instead of changed areas
  -h, --help              show this help
  -V, --version           show the version

Keys: Esc or right-click = Back, Ctrl+E = Home, Ctrl+R = Recents, Ctrl+Q = quit";

#[derive(Debug, PartialEq, Eq)]
pub struct Options {
    pub serial: Option<String>,
    pub max_size: u32,
    pub fps: u32,
    pub bit_rate: u32,
    pub partial: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    Run(Options),
    Exit(String),
}

fn number(parser: &mut lexopt::Parser, low: u32, high: u32) -> Result<u32, lexopt::Error> {
    let value: u32 = parser.value()?.parse()?;
    if !(low..=high).contains(&value) {
        return Err(format!("{value} is outside {low}..={high}").into());
    }
    Ok(value)
}

pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Command, lexopt::Error> {
    let mut parser = lexopt::Parser::from_args(args);
    let mut options = Options {
        serial: None,
        max_size: DEFAULT_MAX_SIZE,
        fps: DEFAULT_FPS,
        bit_rate: DEFAULT_BIT_RATE,
        partial: true,
    };
    while let Some(argument) = parser.next()? {
        match argument {
            Short('s') | Long("serial") => options.serial = Some(parser.value()?.string()?),
            Short('m') | Long("max-size") => options.max_size = number(&mut parser, 128, 8192)?,
            Long("fps") => options.fps = number(&mut parser, 1, 240)?,
            Long("bit-rate") => options.bit_rate = number(&mut parser, 100_000, 200_000_000)?,
            Long("no-partial") => options.partial = false,
            Short('h') | Long("help") => return Ok(Command::Exit(USAGE.into())),
            Short('V') | Long("version") => return Ok(Command::Exit(VERSION.into())),
            _ => return Err(argument.unexpected()),
        }
    }
    Ok(Command::Run(options))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(args: &[&str]) -> Result<Command, lexopt::Error> {
        parse(args.iter().map(OsString::from))
    }

    #[test]
    fn defaults() {
        assert_eq!(
            run(&[]).unwrap(),
            Command::Run(Options { serial: None, max_size: 1920, fps: 60, bit_rate: 8_000_000, partial: true })
        );
    }

    #[test]
    fn all_options() {
        let Command::Run(options) =
            run(&["-s", "ABC", "--max-size", "1600", "--fps", "30", "--bit-rate", "4000000", "--no-partial"]).unwrap()
        else {
            panic!("expected run");
        };
        assert_eq!(
            options,
            Options { serial: Some("ABC".into()), max_size: 1600, fps: 30, bit_rate: 4_000_000, partial: false }
        );
    }

    #[test]
    fn out_of_range_and_unknown_options_are_rejected() {
        assert!(run(&["--max-size", "10"]).is_err());
        assert!(run(&["--fps", "0"]).is_err());
        assert!(run(&["--bogus"]).is_err());
    }

    #[test]
    fn help_and_version_exit() {
        assert!(matches!(run(&["--help"]).unwrap(), Command::Exit(text) if text.contains("Usage")));
        assert!(matches!(run(&["-V"]).unwrap(), Command::Exit(text) if text.starts_with("panecpy ")));
    }
}
