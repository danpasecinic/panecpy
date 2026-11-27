use std::sync::Arc;
use std::thread;
use std::time::Duration;

use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM, SIGWINCH};
use signal_hook::iterator::Signals;

use crate::android::{Phone, Settings};
use crate::bindings::{self, Action, Gesture, Phase};
use crate::error::{Error, Result};
use crate::frame::{Shared, Slot};
use crate::input::{Event, parse};
use crate::layout::fit;
use crate::options::Options;
use crate::render;
use crate::terminal::{self, RawMode};

const IDLE_WAIT: Duration = Duration::from_millis(250);
const ESCAPE_WAIT: Duration = Duration::from_millis(50);
const MAX_PENDING_INPUT: usize = 1 << 20;
const HELP: &str = "esc back · ^E home · ^R recents · ^Q quit";

fn watch_signals(slot: Arc<Slot>, shared: Arc<Shared>) -> Result<signal_hook::iterator::Handle> {
    let mut signals = Signals::new([SIGWINCH, SIGHUP, SIGTERM, SIGINT]).map_err(Error::context("could not watch signals"))?;
    let handle = signals.handle();
    thread::Builder::new()
        .name("signals".into())
        .spawn(move || {
            for signal in signals.forever() {
                if signal == SIGWINCH {
                    slot.redraw();
                } else {
                    shared.stop();
                }
            }
        })
        .map_err(Error::context("could not start the signal thread"))?;
    Ok(handle)
}

fn input_loop(phone: &mut Phone, shared: &Shared, cell: (u32, u32), pixel_mouse: bool) -> Result<()> {
    let mut pending: Vec<u8> = Vec::new();
    let mut gesture = Gesture::default();
    let outcome = loop {
        if shared.stopped() {
            break Ok(());
        }
        let wait = if pending.is_empty() { IDLE_WAIT } else { ESCAPE_WAIT };
        let data = match terminal::read_input(wait) {
            Ok(data) => data,
            Err(error) => break Err(Error::new(format!("terminal input failed: {error}"))),
        };
        let flush = data.is_empty() && !pending.is_empty();
        pending.extend(data);
        let (events, consumed) = parse(&pending, flush);
        pending.drain(..consumed);
        if pending.len() > MAX_PENDING_INPUT {
            pending.clear();
        }
        if events.contains(&Event::Key("quit")) {
            break Ok(());
        }
        let Some(video) = shared.video() else { continue };
        let pane = terminal::pane(cell);
        let layout = fit(video, pane);
        let frame = bindings::Frame { layout: &layout, video, pane: &pane, pixel_mouse };
        let mut actions: Vec<Action> = Vec::new();
        for event in &events {
            let (more, next) = bindings::translate(event, gesture, &frame);
            actions.extend(more);
            gesture = next;
        }
        if !actions.is_empty() {
            if let Err(error) = phone.send(&actions, video) {
                break Err(error);
            }
        }
    };
    if let (true, Some(last), Some(video)) = (gesture.touching, gesture.last, shared.video()) {
        let _ = phone.send(&[Action::Touch(Phase::Up, last)], video);
    }
    outcome
}

pub fn run(options: &Options) -> Result<Option<String>> {
    let raw = RawMode::enter().map_err(Error::context("panecpy needs an interactive terminal"))?;
    let capabilities = terminal::probe().map_err(Error::context("could not query the terminal"))?;
    let pane = terminal::pane(capabilities.cell);
    let settings = Settings {
        max_size: options.max_size,
        max_fps: options.fps,
        bit_rate: options.bit_rate,
    };
    let _ = terminal::write(&terminal::status_line("connecting to the phone…", 1, pane.cols));
    let slot = Arc::new(Slot::default());
    let shared = Arc::new(Shared::default());
    let signals = watch_signals(Arc::clone(&slot), Arc::clone(&shared))?;
    let mut phone = Phone::connect(options.serial.as_deref(), &settings, Arc::clone(&slot), Arc::clone(&shared))?;
    let status = format!("{} · {HELP}", phone.label());
    let renderer = render::spawn(Arc::clone(&slot), Arc::clone(&shared), capabilities.cell, status, options.partial)
        .map_err(Error::context("could not start the renderer"))?;
    let outcome = input_loop(&mut phone, &shared, capabilities.cell, capabilities.pixel_mouse);
    shared.stop();
    slot.close();
    let _ = renderer.join();
    let server_log = phone.server_log();
    phone.close();
    drop(raw);
    signals.close();
    outcome?;
    Ok(shared.error().map(|error| if server_log.is_empty() { error } else { format!("{error}\nserver: {server_log}") }))
}
