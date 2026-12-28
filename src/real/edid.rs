//! What a screen says of itself.

/// Maker, model and serial number, as far as they can be read.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct About {
    pub make: String,
    pub model: String,
    pub serial: String,
}

const LENGTH: usize = 128;
const TEXTS: [usize; 4] = [54, 72, 90, 108];
const TEXT_LENGTH: usize = 18;
const NAME: u8 = 0xFC;
const SERIAL: u8 = 0xFF;

impl About {
    pub fn read(edid: &[u8]) -> Self {
        if edid.len() < LENGTH || edid[..8] != [0, 255, 255, 255, 255, 255, 255, 0] {
            return Self::default();
        }
        // Three letters of five bits each
        let code = u16::from_be_bytes([edid[8], edid[9]]);
        let letter = |shift: u16| char::from(b'@' + ((code >> shift) & 31) as u8);
        let text = |kind: u8| {
            let blocks = TEXTS.iter().map(|at| &edid[*at..at + TEXT_LENGTH]);
            let mut found = blocks.filter(|b| b[..3] == [0, 0, 0] && b[3] == kind);
            let bytes = &found.next()?[5..];
            let text: String = bytes
                .iter()
                .take_while(|b| **b != b'\n')
                .map(|b| char::from(*b))
                .filter(|c| c.is_ascii() && !c.is_ascii_control())
                .collect();
            Some(text.trim().to_owned()).filter(|t| !t.is_empty())
        };
        let number = u16::from_le_bytes([edid[10], edid[11]]);
        Self {
            make: [10, 5, 0].map(letter).iter().collect(),
            model: text(NAME).unwrap_or_else(|| format!("0x{number:04X}")),
            serial: text(SERIAL).unwrap_or_default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edid() -> Vec<u8> {
        let mut all = vec![0; LENGTH];
        all[1..7].fill(255);
        // "DEL", 0x4321
        all[8..12].copy_from_slice(&[0x10, 0xAC, 0x21, 0x43]);
        all
    }

    #[test]
    fn a_screen_says_who_made_it() {
        let mut all = edid();
        all[72..76].copy_from_slice(&[0, 0, 0, NAME]);
        all[77..90].copy_from_slice(b"U2720Q\n      ");
        let about = About::read(&all);
        assert_eq!((&*about.make, &*about.model), ("DEL", "U2720Q"));
        assert_eq!(about.serial, "");
    }

    #[test]
    fn a_silent_or_broken_one_does_no_harm() {
        assert_eq!(About::read(&edid()).model, "0x4321");
        assert_eq!(About::read(&[]), About::default());
        assert_eq!(About::read(&[7; 400]), About::default());
    }
}
