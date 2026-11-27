use std::fmt;

pub const CODEC_H264: u32 = 0x6832_3634;
pub const HEADER_SIZE: usize = 12;
const MAX_PACKET_SIZE: u32 = 16 * 1024 * 1024;
const MAX_DIMENSION: u32 = 8192;
const SESSION_FLAG: u32 = 0x8000_0000;
const CONFIG_FLAG: u32 = 0x4000_0000;

#[derive(Debug, PartialEq, Eq)]
pub struct StreamError(pub String);

impl fmt::Display for StreamError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Header {
    Session { width: u32, height: u32 },
    Media { size: usize, config: bool },
}

pub fn parse_codec(data: [u8; 4]) -> Result<u32, StreamError> {
    match u32::from_be_bytes(data) {
        0 => Err(StreamError("the device disabled the video stream".into())),
        1 => Err(StreamError("the scrcpy server reported a configuration error".into())),
        CODEC_H264 => Ok(CODEC_H264),
        other => Err(StreamError(format!("unsupported video codec 0x{other:08x}"))),
    }
}

pub fn parse_header(data: [u8; HEADER_SIZE]) -> Result<Header, StreamError> {
    let word = |index: usize| u32::from_be_bytes(data[index..index + 4].try_into().unwrap());
    if word(0) & SESSION_FLAG != 0 {
        let (width, height) = (word(4), word(8));
        if !(1..=MAX_DIMENSION).contains(&width) || !(1..=MAX_DIMENSION).contains(&height) {
            return Err(StreamError(format!("invalid video size {width}x{height}")));
        }
        return Ok(Header::Session { width, height });
    }
    let size = word(8);
    if size > MAX_PACKET_SIZE {
        return Err(StreamError(format!("video packet too large: {size} bytes")));
    }
    Ok(Header::Media { size: size as usize, config: word(0) & CONFIG_FLAG != 0 })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(first: u64, size: u32) -> [u8; HEADER_SIZE] {
        [&first.to_be_bytes()[..], &size.to_be_bytes()].concat().try_into().unwrap()
    }

    fn session(flags: u32, width: u32, height: u32) -> [u8; HEADER_SIZE] {
        [flags.to_be_bytes(), width.to_be_bytes(), height.to_be_bytes()].concat().try_into().unwrap()
    }

    #[test]
    fn h264_is_accepted() {
        assert_eq!(parse_codec(CODEC_H264.to_be_bytes()), Ok(CODEC_H264));
    }

    #[test]
    fn disabled_stream_and_configuration_error_are_reported() {
        assert!(parse_codec([0, 0, 0, 0]).unwrap_err().0.contains("disabled"));
        assert!(parse_codec([0, 0, 0, 1]).unwrap_err().0.contains("configuration"));
    }

    #[test]
    fn other_codecs_are_rejected() {
        assert!(parse_codec(*b"h265").unwrap_err().0.contains("unsupported"));
    }

    #[test]
    fn session_packet_carries_video_size() {
        assert_eq!(
            parse_header(session(0x8000_0000, 1080, 2424)),
            Ok(Header::Session { width: 1080, height: 2424 })
        );
        assert_eq!(
            parse_header(session(0x8000_0001, 2424, 1080)),
            Ok(Header::Session { width: 2424, height: 1080 })
        );
    }

    #[test]
    fn media_packet_carries_payload_size() {
        assert_eq!(parse_header(header(1 << 62, 37)), Ok(Header::Media { size: 37, config: true }));
        assert_eq!(parse_header(header((1 << 61) | 42, 9)), Ok(Header::Media { size: 9, config: false }));
    }

    #[test]
    fn empty_or_huge_session_sizes_are_rejected() {
        assert!(parse_header(session(0x8000_0000, 0, 2424)).is_err());
        assert!(parse_header(session(0x8000_0000, 1080, 100_000)).is_err());
    }

    #[test]
    fn oversized_packet_is_rejected() {
        assert!(parse_header(header(0, 64 * 1024 * 1024)).unwrap_err().0.contains("too large"));
    }
}
