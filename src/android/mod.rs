mod control;
mod decode;
mod device;
mod stream;

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use crate::controller::Action;
use crate::error::{Error, Result};
use crate::frame::{Shared, Slot};
use crate::phone::Phone;
use crate::sync::lock;
use control::Size;
use decode::H264;
use device::{Connection, Device, ServerLog};
use stream::{HEADER_SIZE, Header, parse_codec, parse_header};

pub use device::Settings;

type VideoSize = Arc<Mutex<Option<Size>>>;

struct Android {
    connection: Connection,
    label: String,
    control: TcpStream,
    video: VideoSize,
    threads: Vec<JoinHandle<()>>,
}

fn read_video(stream: &mut TcpStream, buffer: &mut [u8]) -> Result<()> {
    stream.read_exact(buffer).map_err(Error::context("video stream closed"))
}

fn read_array<const N: usize>(stream: &mut TcpStream) -> Result<[u8; N]> {
    let mut buffer = [0u8; N];
    read_video(stream, &mut buffer)?;
    Ok(buffer)
}

fn saturating_u16(value: u32) -> u16 {
    u16::try_from(value).unwrap_or(u16::MAX)
}

fn pump_video(mut video: TcpStream, slot: &Slot, size: &VideoSize) -> Result<()> {
    parse_codec(read_array::<4>(&mut video)?)?;
    let mut decoder = H264::new()?;
    let mut payload = Vec::new();
    loop {
        match parse_header(read_array::<HEADER_SIZE>(&mut video)?)? {
            Header::Session { width, height } => {
                *lock(size) = Some(Size { width: saturating_u16(width), height: saturating_u16(height) });
                decoder.reset()?;
            }
            Header::Media { size: length, config } => {
                payload.resize(length, 0);
                read_video(&mut video, &mut payload)?;
                if let Some(frame) = decoder.decode(&payload, config)? {
                    slot.publish(frame);
                }
            }
        }
    }
}

fn drain(mut control: TcpStream) {
    let mut buffer = [0u8; 4096];
    while matches!(control.read(&mut buffer), Ok(read) if read > 0) {}
}

fn spawn(
    name: &str,
    shared: &Arc<Shared>,
    log: ServerLog,
    work: impl FnOnce() -> Result<()> + Send + 'static,
) -> Result<JoinHandle<()>> {
    let shared = Arc::clone(shared);
    thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            let message = match work() {
                Ok(()) => "the phone stream ended".to_owned(),
                Err(error) => error.0,
            };
            let tail = log.tail();
            let report = if tail.is_empty() { message } else { format!("{message}\nserver: {tail}") };
            shared.fail(report);
        })
        .map_err(Error::context("could not start a worker thread"))
}

pub fn connect(
    serial: Option<&str>,
    settings: &Settings,
    slot: Arc<Slot>,
    shared: Arc<Shared>,
) -> Result<Box<dyn Phone>> {
    let device = Device::open(serial)?;
    let label = device.model();
    let connection = device.connect(settings)?;
    let share = |stream: &TcpStream| stream.try_clone().map_err(Error::context("could not share a socket"));
    let video_stream = share(&connection.video)?;
    let control_reader = share(&connection.control)?;
    let control = share(&connection.control)?;
    let video: VideoSize = Arc::default();
    let pump_size = Arc::clone(&video);
    let log = connection.server_log();
    let threads = vec![
        spawn("video", &shared, log.clone(), move || pump_video(video_stream, &slot, &pump_size))?,
        spawn("control", &shared, log, move || {
            drain(control_reader);
            Ok(())
        })?,
    ];
    Ok(Box::new(Android { connection, label, control, video, threads }))
}

impl Phone for Android {
    fn label(&self) -> &str {
        &self.label
    }

    fn send(&mut self, actions: &[Action]) -> Result<()> {
        let Some(size) = *lock(&self.video) else {
            return Ok(());
        };
        let bytes: Vec<u8> = actions.iter().flat_map(|action| control::encode(action, size)).collect();
        self.control.write_all(&bytes).map_err(Error::context("could not send input to the phone"))
    }

    fn close(self: Box<Self>) {
        self.connection.shutdown_sockets();
        for thread in self.threads {
            let _ = thread.join();
        }
    }
}
