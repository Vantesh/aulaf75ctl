use std::fs::OpenOptions;
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::{
    Error,
    protocol::{Color, LIVE_RGB_LEN},
};

const SLOT_COUNT: usize = LIVE_RGB_LEN / 3;
const LAYOUT: &str = "aula-f75-original-group-0";

// Names agreed between F75 Hub's LED map and the local base layer. Empty
// positions include the disputed Fn/Right Alt slots and the vendor knob.
#[rustfmt::skip]
const KEY_NAMES: [&str; 90] = [
    "esc", "grave", "tab", "capslock", "lshift", "lctrl",
    "", "1", "q", "a", "z", "lwin",
    "f1", "2", "w", "s", "x", "lalt",
    "f2", "3", "e", "d", "c", "",
    "f3", "4", "r", "f", "v", "",
    "f4", "5", "t", "g", "b", "space",
    "f5", "6", "y", "h", "n", "",
    "f6", "7", "u", "j", "m", "",
    "f7", "8", "i", "k", "comma", "",
    "f8", "9", "o", "l", "period", "",
    "f9", "0", "p", "semicolon", "slash", "",
    "f10", "minus", "lbracket", "quote", "rshift", "",
    "f11", "equal", "rbracket", "", "", "left",
    "f12", "backspace", "backslash", "enter", "up", "down",
    "", "delete", "pgup", "pgdn", "end", "right",
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Edit {
    pub slot: u8,
    pub rgb: [u8; 3],
}

pub fn parse_edits(assignments: &[&str]) -> Result<Vec<Edit>, Error> {
    let mut edits = Vec::new();
    for assignment in assignments {
        let (key, color) = assignment.split_once('=').ok_or_else(|| {
            Error::new(
                "invalid_arguments",
                "Expected key=#RRGGBB or slot:N=#RRGGBB",
            )
        })?;
        let slot = match key.strip_prefix("slot:") {
            Some(number) => number
                .parse::<usize>()
                .ok()
                .filter(|&slot| slot < SLOT_COUNT),
            None => KEY_NAMES
                .iter()
                .position(|name| !name.is_empty() && name.eq_ignore_ascii_case(key)),
        }
        .ok_or_else(|| {
            Error::new(
                "invalid_key",
                &format!("Unknown key '{key}'; use a verified key name or slot:0 through slot:125"),
            )
        })?;
        edits.push(Edit {
            slot: slot as u8,
            rgb: Color::parse(color)?.0,
        });
    }
    edits.sort_by_key(|edit| edit.slot);
    if let Some(pair) = edits.windows(2).find(|pair| pair[0].slot == pair[1].slot) {
        return Err(Error::new(
            "duplicate_key",
            &format!("More than one RGB assignment for slot {}", pair[0].slot),
        ));
    }
    Ok(edits)
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Layout {
    schema_version: u8,
    layout: String,
    slots: Vec<[u8; 3]>,
}

impl Layout {
    pub fn from_matrix(matrix: &[u8]) -> Self {
        Self {
            schema_version: 1,
            layout: LAYOUT.into(),
            slots: (0..SLOT_COUNT)
                .map(|slot| {
                    [
                        matrix[slot],
                        matrix[slot + SLOT_COUNT],
                        matrix[slot + 2 * SLOT_COUNT],
                    ]
                })
                .collect(),
        }
    }
}

pub fn load(path: &Path) -> Result<Box<[u8; LIVE_RGB_LEN]>, Error> {
    let invalid = || {
        Error::new(
            "invalid_rgb_layout",
            "Expected a regular RGB export file (maximum 8 KiB) with 126 RGB slots for the original AULA F75",
        )
    };
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(nix::libc::O_NONBLOCK)
        .open(path)
        .map_err(|_| invalid())?;
    if !file.metadata().map_err(|_| invalid())?.is_file() {
        return Err(invalid());
    }
    let mut bytes = Vec::new();
    file.take(8193)
        .read_to_end(&mut bytes)
        .map_err(|_| invalid())?;
    if bytes.len() > 8192 {
        return Err(invalid());
    }
    decode(&bytes)
}

fn decode(bytes: &[u8]) -> Result<Box<[u8; LIVE_RGB_LEN]>, Error> {
    let invalid = || {
        Error::new(
            "invalid_rgb_layout",
            "Expected RGB export schema 1 with 126 RGB slots for the original AULA F75",
        )
    };
    let layout: Layout = serde_json::from_slice(bytes).map_err(|_| invalid())?;
    if layout.schema_version != 1 || layout.layout != LAYOUT || layout.slots.len() != SLOT_COUNT {
        return Err(invalid());
    }
    let mut matrix = Box::new([0; LIVE_RGB_LEN]);
    for (slot, rgb) in layout.slots.iter().enumerate() {
        for (channel, &value) in rgb.iter().enumerate() {
            matrix[channel * SLOT_COUNT + slot] = value;
        }
    }
    Ok(matrix)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn batch_names_and_slots_are_canonical_and_disputed_names_are_rejected() {
        let edits = parse_edits(&["slot:125=#000102", "F1=#123456", "1=#223344"]).unwrap();
        assert_eq!(
            edits.iter().map(|edit| edit.slot).collect::<Vec<_>>(),
            [7, 12, 125]
        );
        assert_eq!(
            parse_edits(&["f1=#000000", "slot:12=#000000"])
                .unwrap_err()
                .code,
            "duplicate_key"
        );
        for invalid in ["fn=#ffffff", "ralt=#ffffff", "slot:126=#123456", "esc=#fff"] {
            assert!(parse_edits(&[invalid]).is_err());
        }
    }

    #[test]
    fn export_round_trips_only_rgb_and_rejects_incompatible_layouts() {
        let matrix: [u8; LIVE_RGB_LEN] = std::array::from_fn(|i| i as u8);
        let layout = Layout::from_matrix(&matrix);
        assert_eq!(
            *decode(&serde_json::to_vec(&layout).unwrap()).unwrap(),
            matrix
        );
        let mut wrong = layout;
        wrong.layout = "other".into();
        assert_eq!(
            decode(&serde_json::to_vec(&wrong).unwrap())
                .unwrap_err()
                .code,
            "invalid_rgb_layout"
        );
        wrong.layout = LAYOUT.into();
        wrong.slots.pop();
        assert!(decode(&serde_json::to_vec(&wrong).unwrap()).is_err());
    }
}
