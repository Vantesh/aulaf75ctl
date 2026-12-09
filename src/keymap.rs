use serde::Serialize;

use crate::{
    Error,
    protocol::{KEYMAP_LEN, Layer},
};

#[derive(Serialize)]
pub struct Keymap {
    pub base: Vec<Entry>,
    pub function: Vec<Entry>,
}

#[derive(Serialize)]
pub struct Entry {
    pub slot: usize,
    pub kind: &'static str,
    pub raw: [u8; 4],
}

impl Keymap {
    pub fn read(mut read: impl FnMut(Layer) -> Result<Vec<u8>, Error>) -> Result<Self, Error> {
        Ok(Self {
            base: decode(&read(Layer::Base)?)?,
            function: decode(&read(Layer::Fn)?)?,
        })
    }
}

fn decode(bytes: &[u8]) -> Result<Vec<Entry>, Error> {
    if bytes.len() != KEYMAP_LEN {
        return Err(Error::new(
            "unexpected_keymap_reply",
            "Expected 504 bytes per keymap layer",
        ));
    }
    Ok(bytes
        .as_chunks::<4>()
        .0
        .iter()
        .copied()
        .enumerate()
        .map(|(slot, raw)| {
            let kind = match raw {
                [0, 0, 0, 0] => "empty",
                [0, ..] => "keyboard",
                [2, ..] => "consumer",
                [7 | 8, ..] => "vendor_function",
                [13, ..] => "fn",
                _ => "unknown",
            };
            Entry { slot, kind, raw }
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_both_layers_and_retains_vendor_and_unknown_values() {
        let map = Keymap::read(|layer| {
            let mut bytes = vec![0; KEYMAP_LEN];
            bytes[48..52].copy_from_slice(&match layer {
                Layer::Base => [0, 0, 0, 0x3a],
                Layer::Fn => [2, 0, 2, 0x23],
            });
            bytes[212..216].copy_from_slice(&[13, 0, 0, 0]);
            bytes[500..504].copy_from_slice(&[0xef, 1, 2, 3]);
            Ok(bytes)
        })
        .unwrap();
        assert_eq!(map.base[12].raw, [0, 0, 0, 0x3a]);
        assert_eq!(map.function[12].kind, "consumer");
        assert_eq!(map.base[53].kind, "fn");
        assert_eq!(map.function[125].raw, [0xef, 1, 2, 3]);
        assert_eq!(map.function[125].kind, "unknown");
        assert!(decode(&[0; KEYMAP_LEN - 1]).is_err());
    }
}
