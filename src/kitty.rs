use base64::Engine;
use base64::engine::general_purpose::STANDARD;

const CHUNK: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

fn commands(first: &str, payload: &[u8]) -> Vec<u8> {
    let encoded = STANDARD.encode(payload);
    let bytes = encoded.as_bytes();
    let chunks: Vec<&[u8]> = if bytes.is_empty() { vec![&[]] } else { bytes.chunks(CHUNK).collect() };
    let last = chunks.len() - 1;
    chunks
        .iter()
        .enumerate()
        .flat_map(|(index, chunk)| {
            let more = u8::from(index < last);
            let control = if index == 0 { format!("{first},m={more}") } else { format!("m={more}") };
            [b"\x1b_G", control.as_bytes(), b";", chunk, b"\x1b\\"].concat()
        })
        .collect()
}

pub struct Placement {
    pub image_id: u32,
    pub cols: u32,
    pub rows: u32,
    pub col: u32,
}

pub fn transmit(placement: &Placement, size: (u32, u32), zlib_rgb: &[u8]) -> Vec<u8> {
    let control = format!(
        "a=T,f=24,o=z,t=d,s={},v={},i={},p=1,c={},r={},C=1,q=2",
        size.0, size.1, placement.image_id, placement.cols, placement.rows
    );
    [format!("\x1b[1;{}H", placement.col + 1).into_bytes(), commands(&control, zlib_rgb)].concat()
}

pub fn patch(image_id: u32, rect: Rect, zlib_rgb: &[u8]) -> Vec<u8> {
    let control = format!(
        "a=f,f=24,o=z,t=d,i={image_id},r=1,x={},y={},s={},v={},q=2",
        rect.x, rect.y, rect.width, rect.height
    );
    commands(&control, zlib_rgb)
}

pub fn delete(image_id: u32) -> Vec<u8> {
    format!("\x1b_Ga=d,d=I,i={image_id},q=2\x1b\\").into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parts(data: &[u8]) -> Vec<(String, Vec<u8>)> {
        let text = String::from_utf8_lossy(data).into_owned();
        text.split("\x1b_G")
            .skip(1)
            .map(|part| {
                let body = part.split("\x1b\\").next().unwrap();
                let (control, payload) = body.split_once(';').unwrap();
                (control.to_owned(), STANDARD.decode(payload).unwrap_or_default())
            })
            .collect()
    }

    fn placement() -> Placement {
        Placement { image_id: 3, cols: 40, rows: 20, col: 5 }
    }

    #[test]
    fn small_frame_is_one_command_with_placement_box() {
        let data = transmit(&placement(), (100, 200), b"zlib");
        assert!(data.starts_with(b"\x1b[1;6H"));
        let parsed = parts(&data);
        assert_eq!(parsed.len(), 1);
        let (control, payload) = &parsed[0];
        for key in ["a=T", "f=24", "o=z", "s=100", "v=200", "i=3", "c=40", "r=20", "C=1", "q=2", "m=0"] {
            assert!(control.split(',').any(|part| part == key), "missing {key} in {control}");
        }
        assert_eq!(payload, b"zlib");
    }

    #[test]
    fn large_frame_is_chunked() {
        let payload: Vec<u8> = (0..20_000u32).map(|value| value as u8).collect();
        let data = transmit(&placement(), (1, 1), &payload);
        let text = String::from_utf8(data).unwrap();
        let controls: Vec<&str> = text.split("\x1b_G").skip(1).map(|part| part.split(';').next().unwrap()).collect();
        assert!(controls.len() > 1);
        assert!(controls[..controls.len() - 1].iter().all(|control| control.ends_with("m=1")));
        assert_eq!(*controls.last().unwrap(), "m=0");
        let joined: String = text
            .split("\x1b_G")
            .skip(1)
            .map(|part| part.split(';').nth(1).unwrap().split("\x1b\\").next().unwrap())
            .collect();
        assert_eq!(STANDARD.decode(joined).unwrap(), payload);
    }

    #[test]
    fn patch_edits_the_root_frame_rectangle() {
        let parsed = parts(&patch(2, Rect { x: 1, y: 2, width: 3, height: 4 }, b"z"));
        let control = &parsed[0].0;
        for key in ["a=f", "i=2", "r=1", "x=1", "y=2", "s=3", "v=4", "o=z", "f=24"] {
            assert!(control.split(',').any(|part| part == key), "missing {key} in {control}");
        }
    }

    #[test]
    fn delete_frees_image_data() {
        assert_eq!(delete(7), b"\x1b_Ga=d,d=I,i=7,q=2\x1b\\".to_vec());
    }
}
