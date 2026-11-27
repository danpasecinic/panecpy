use openh264::decoder::Decoder;
use openh264::formats::YUVSource;

use crate::error::{Error, Result};
use crate::frame::Frame;

pub struct H264 {
    decoder: Decoder,
    config: Option<Vec<u8>>,
}

fn fresh() -> Result<Decoder> {
    Decoder::new().map_err(|error| Error::new(format!("could not create the H.264 decoder: {error}")))
}

impl H264 {
    pub fn new() -> Result<Self> {
        Ok(Self { decoder: fresh()?, config: None })
    }

    pub fn reset(&mut self) -> Result<()> {
        self.decoder = fresh()?;
        self.config = None;
        Ok(())
    }

    fn recover(&mut self) -> Result<()> {
        self.decoder = fresh()?;
        if let Some(config) = &self.config {
            let _ = self.decoder.decode(config);
        }
        Ok(())
    }

    pub fn decode(&mut self, packet: &[u8], config: bool) -> Result<Option<Frame>> {
        if config {
            self.config = Some(packet.to_vec());
        }
        let decoded = match self.decoder.decode(packet) {
            Ok(Some(yuv)) => {
                let (width, height) = yuv.dimensions();
                let mut rgb = vec![0u8; width * height * 3];
                yuv.write_rgb8(&mut rgb);
                Some(Frame { width: width as u32, height: height as u32, rgb })
            }
            Ok(None) => None,
            Err(_) => {
                self.recover()?;
                None
            }
        };
        Ok(decoded)
    }
}
