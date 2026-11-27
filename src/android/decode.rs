use openh264::decoder::Decoder;
use openh264::formats::YUVSource;

use crate::error::{Error, Result};
use crate::frame::Frame;

pub struct H264 {
    decoder: Decoder,
    config: Option<Vec<u8>>,
}

fn new_decoder() -> Result<Decoder> {
    Decoder::new().map_err(|error| Error::new(format!("could not create the H.264 decoder: {error}")))
}

impl H264 {
    pub fn new() -> Result<Self> {
        Ok(Self { decoder: new_decoder()?, config: None })
    }

    pub fn reset(&mut self) -> Result<()> {
        self.decoder = new_decoder()?;
        self.config = None;
        Ok(())
    }

    fn recover(&mut self) -> Result<()> {
        self.decoder = new_decoder()?;
        if let Some(config) = &self.config {
            let _ = self.decoder.decode(config);
        }
        Ok(())
    }

    pub fn decode(&mut self, packet: &[u8], config: bool) -> Result<Option<Frame>> {
        if config {
            self.config = Some(packet.to_vec());
        }
        match self.decoder.decode(packet) {
            Ok(Some(yuv)) => {
                let (width, height) = yuv.dimensions();
                let mut rgb = vec![0u8; width * height * 3];
                yuv.write_rgb8(&mut rgb);
                Ok(Some(Frame { width: width as u32, height: height as u32, rgb }))
            }
            Ok(None) => Ok(None),
            Err(_) => self.recover().map(|()| None),
        }
    }
}
