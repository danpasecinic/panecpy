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

fn read_exact<const N: usize>(stream: &mut TcpStream) -> Result<[u8; N]> {
    let mut buffer = [0u8; N];
    stream.read_exact(&mut buffer).map_err(Error::context("video stream closed"))?;
    Ok(buffer)
}

fn stream_error(error: stream::StreamError) -> Error {
    Error::new(error.0)
}

fn pump_video(mut video: TcpStream, slot: &Slot, size: &VideoSize) -> Result<()> {
    parse_codec(read_exact::<4>(&mut video)?).map_err(stream_error)?;
    let mut decoder = H264::new()?;
    let mut payload = Vec::new();
    loop {
        match parse_header(read_exact::<HEADER_SIZE>(&mut video)?).map_err(stream_error)? {
            Header::Session { width, height } => {
                let clamp = |value: u32| value.min(u32::from(u16::MAX)) as u16;
                *size.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(Size { width: clamp(width), height: clamp(height) });
                decoder.reset()?;
            }
            Header::Media { size: length, config } => {
                payload.resize(length, 0);
                video.read_exact(&mut payload).map_err(Error::context("video stream closed"))?;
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

fn spawn(name: &str, shared: &Arc<Shared>, log: ServerLog, work: impl FnOnce() -> Result<()> + Send + 'static) -> Result<JoinHandle<()>> {
    let shared = Arc::clone(shared);
    thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            let message = match work() {
                Ok(()) => "the phone stream ended".to_owned(),
                Err(error) => error.0,
            };
            let tail = log.tail();
            shared.fail(if tail.is_empty() { message } else { format!("{message}\nserver: {tail}") });
        })
        .map_err(Error::context("could not start a worker thread"))
}

pub fn connect(serial: Option<&str>, settings: &Settings, slot: Arc<Slot>, shared: Arc<Shared>) -> Result<Box<dyn Phone>> {
    let device = Device::open(serial)?;
    let label = device.model();
    let connection = device.connect(settings)?;
    let clone = |stream: &TcpStream| stream.try_clone().map_err(Error::context("could not share a socket"));
    let video_stream = clone(&connection.video)?;
    let control_reader = clone(&connection.control)?;
    let control = clone(&connection.control)?;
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
        let Some(size) = *self.video.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) else {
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
