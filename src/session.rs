use std::sync::Arc;
use std::thread;
use std::time::Duration;

use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM, SIGWINCH};
use signal_hook::iterator::Signals;

use crate::android::{self, Settings};
use crate::controller::Controller;
use crate::error::{Error, Result};
use crate::frame::{Shared, Slot};
use crate::options::Options;
use crate::phone::Phone;
use crate::render::{self, OnScreen};
use crate::sync::lock;
use crate::terminal::{self, RawMode};

const IDLE_WAIT: Duration = Duration::from_millis(250);
const ESCAPE_WAIT: Duration = Duration::from_millis(50);
const HELP: &str = "esc back · ^E home · ^R recents · ^Q quit";

fn watch_signals(slot: Arc<Slot>, shared: Arc<Shared>) -> Result<signal_hook::iterator::Handle> {
    let mut signals =
        Signals::new([SIGWINCH, SIGHUP, SIGTERM, SIGINT]).map_err(Error::context("could not watch signals"))?;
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

fn pump_input(
    phone: &mut dyn Phone,
    controller: &mut Controller,
    shared: &Shared,
    on_screen: &OnScreen,
    cell: (u32, u32),
) -> Result<()> {
    while !shared.stopped() {
        let wait = if controller.waiting_for_more() { ESCAPE_WAIT } else { IDLE_WAIT };
        let bytes = terminal::read_input(wait).map_err(Error::context("terminal input failed"))?;
        if bytes.is_empty() && !controller.waiting_for_more() {
            continue;
        }
        let placement = *lock(on_screen);
        let input = controller.feed(&bytes, &terminal::pane(cell), placement.as_ref());
        phone.send(&input.actions)?;
        if input.quit {
            return Ok(());
        }
    }
    Ok(())
}

fn forward_input(
    phone: &mut dyn Phone,
    shared: &Shared,
    on_screen: &OnScreen,
    cell: (u32, u32),
    pixel_mouse: bool,
) -> Result<()> {
    let mut controller = Controller::new(pixel_mouse);
    let outcome = pump_input(phone, &mut controller, shared, on_screen, cell);
    if let Some(lift) = controller.release() {
        let _ = phone.send(&[lift]);
    }
    outcome
}

pub fn run(options: &Options) -> Result<Option<String>> {
    let raw = RawMode::enter().map_err(Error::context("panecpy needs an interactive terminal"))?;
    let capabilities = terminal::probe().map_err(Error::context("could not query the terminal"))?;
    let settings = Settings { max_size: options.max_size, max_fps: options.fps, bit_rate: options.bit_rate };
    let _ = terminal::write(b"\x1b[1;1H\x1b[2mconnecting to the phone\xe2\x80\xa6\x1b[0m");
    let slot = Arc::new(Slot::default());
    let shared = Arc::new(Shared::default());
    let on_screen = OnScreen::default();
    let signals = watch_signals(Arc::clone(&slot), Arc::clone(&shared))?;
    let mut phone = android::connect(options.serial.as_deref(), &settings, Arc::clone(&slot), Arc::clone(&shared))?;
    let status = format!("{} · {HELP}", phone.label());
    let renderer = render::spawn(
        Arc::clone(&slot),
        Arc::clone(&shared),
        Arc::clone(&on_screen),
        capabilities.cell,
        status,
        options.partial,
    )
    .map_err(Error::context("could not start the renderer"))?;
    let outcome = forward_input(phone.as_mut(), &shared, &on_screen, capabilities.cell, capabilities.pixel_mouse);
    shared.stop();
    slot.close();
    let _ = renderer.join();
    phone.close();
    drop(raw);
    signals.close();
    outcome?;
    Ok(shared.error())
}
