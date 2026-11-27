mod control;
mod decode;
mod device;
mod stream;

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::thread::{self, JoinHandle};

use crate::bindings::Action;
use crate::error::{Error, Result};
use crate::frame::{Shared, Slot};
use control::Size;
use decode::H264;
use device::{Connection, Device};
use stream::{HEADER_SIZE, Header, parse_codec, parse_header};

pub use device::Settings;

pub struct Phone {
    connection: Connection,
    label: String,
    control: TcpStream,
    threads: Vec<JoinHandle<()>>,
}

fn read_exact<const N: usize>(stream: &mut TcpStream) -> Result<[u8; N]> {
    let mut buffer = [0u8; N];
    stream.read_exact(&mut buffer).map_err(Error::context("video stream closed"))?;
    Ok(buffer)
}

fn pump_video(mut video: TcpStream, slot: &Slot, shared: &Shared) -> Result<()> {
    parse_codec(read_exact::<4>(&mut video)?).map_err(|error| Error::new(error.0))?;
    let mut decoder = H264::new()?;
    let mut payload = Vec::new();
    loop {
        match parse_header(read_exact::<HEADER_SIZE>(&mut video)?).map_err(|error| Error::new(error.0))? {
            Header::Session { width, height } => {
                shared.set_video((width, height));
                decoder.reset()?;
            }
            Header::Media { size, config } => {
                payload.resize(size, 0);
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

fn spawn(name: &str, shared: &Arc<Shared>, work: impl FnOnce() -> Result<()> + Send + 'static) -> Result<JoinHandle<()>> {
    let shared = Arc::clone(shared);
    thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            let outcome = work();
            shared.fail(match outcome {
                Ok(()) => "the phone stream ended".into(),
                Err(error) => error.0,
            });
        })
        .map_err(Error::context("could not start a worker thread"))
}

impl Phone {
    pub fn connect(serial: Option<&str>, settings: &Settings, slot: Arc<Slot>, shared: Arc<Shared>) -> Result<Self> {
        let device = Device::open(serial)?;
        let label = device.model();
        let connection = device.connect(settings)?;
        let clone = |stream: &TcpStream| stream.try_clone().map_err(Error::context("could not share a socket"));
        let video = clone(&connection.video)?;
        let control_reader = clone(&connection.control)?;
        let control = clone(&connection.control)?;
        let video_shared = Arc::clone(&shared);
        let threads = vec![
            spawn("video", &shared, move || pump_video(video, &slot, &video_shared))?,
            spawn("control", &shared, move || {
                drain(control_reader);
                Ok(())
            })?,
        ];
        Ok(Self { connection, label, control, threads })
    }

    pub fn label(&self) -> &str {
        &self.label
    }

    pub fn send(&mut self, actions: &[Action], video: (u32, u32)) -> Result<()> {
        let size = Size { width: video.0.min(u32::from(u16::MAX)) as u16, height: video.1.min(u32::from(u16::MAX)) as u16 };
        let bytes: Vec<u8> = actions.iter().flat_map(|action| control::encode(action, size)).collect();
        self.control.write_all(&bytes).map_err(Error::context("could not send input to the phone"))
    }

    pub fn server_log(&self) -> String {
        self.connection.server_log()
    }

    pub fn close(self) {
        self.connection.shutdown_sockets();
        for thread in self.threads {
            let _ = thread.join();
        }
    }
}
