//! Extended Latin. `U+00A0 - U+00FF`
use super::{
    legacy::LATIN_LEGACY,
    unicode::{FontUnicode, UnicodeFonts},
};
use core::fmt;

pub const LATIN_UNICODE: [FontUnicode; 96] = [
    FontUnicode('\u{00A0}', LATIN_LEGACY[0]),
    FontUnicode('\u{00A1}', LATIN_LEGACY[1]),
    FontUnicode('\u{00A2}', LATIN_LEGACY[2]),
    FontUnicode('\u{00A3}', LATIN_LEGACY[3]),
    FontUnicode('\u{00A4}', LATIN_LEGACY[4]),
    FontUnicode('\u{00A5}', LATIN_LEGACY[5]),
    FontUnicode('\u{00A6}', LATIN_LEGACY[6]),
    FontUnicode('\u{00A7}', LATIN_LEGACY[7]),
    FontUnicode('\u{00A8}', LATIN_LEGACY[8]),
    FontUnicode('\u{00A9}', LATIN_LEGACY[9]),
    FontUnicode('\u{00AA}', LATIN_LEGACY[10]),
    FontUnicode('\u{00AB}', LATIN_LEGACY[11]),
    FontUnicode('\u{00AC}', LATIN_LEGACY[12]),
    FontUnicode('\u{00AD}', LATIN_LEGACY[13]),
    FontUnicode('\u{00AE}', LATIN_LEGACY[14]),
    FontUnicode('\u{00AF}', LATIN_LEGACY[15]),
    FontUnicode('\u{00B0}', LATIN_LEGACY[16]),
    FontUnicode('\u{00B1}', LATIN_LEGACY[17]),
    FontUnicode('\u{00B2}', LATIN_LEGACY[18]),
    FontUnicode('\u{00B2}', LATIN_LEGACY[19]),
    FontUnicode('\u{00B2}', LATIN_LEGACY[20]),
    FontUnicode('\u{00B5}', LATIN_LEGACY[21]),
    FontUnicode('\u{00B6}', LATIN_LEGACY[22]),
    FontUnicode('\u{00B7}', LATIN_LEGACY[23]),
    FontUnicode('\u{00B8}', LATIN_LEGACY[24]),
    FontUnicode('\u{00B9}', LATIN_LEGACY[25]),
    FontUnicode('\u{00BA}', LATIN_LEGACY[26]),
    FontUnicode('\u{00BB}', LATIN_LEGACY[27]),
    FontUnicode('\u{00BC}', LATIN_LEGACY[28]),
    FontUnicode('\u{00BD}', LATIN_LEGACY[29]),
    FontUnicode('\u{00BE}', LATIN_LEGACY[30]),
    FontUnicode('\u{00BF}', LATIN_LEGACY[31]),
    FontUnicode('\u{00C0}', LATIN_LEGACY[32]),
    FontUnicode('\u{00C1}', LATIN_LEGACY[33]),
    FontUnicode('\u{00C2}', LATIN_LEGACY[34]),
    FontUnicode('\u{00C3}', LATIN_LEGACY[35]),
    FontUnicode('\u{00C4}', LATIN_LEGACY[36]),
    FontUnicode('\u{00C5}', LATIN_LEGACY[37]),
    FontUnicode('\u{00C6}', LATIN_LEGACY[38]),
    FontUnicode('\u{00C7}', LATIN_LEGACY[39]),
    FontUnicode('\u{00C8}', LATIN_LEGACY[40]),
    FontUnicode('\u{00C9}', LATIN_LEGACY[41]),
    FontUnicode('\u{00CA}', LATIN_LEGACY[42]),
    FontUnicode('\u{00CB}', LATIN_LEGACY[43]),
    FontUnicode('\u{00CC}', LATIN_LEGACY[44]),
    FontUnicode('\u{00CD}', LATIN_LEGACY[45]),
    FontUnicode('\u{00CE}', LATIN_LEGACY[46]),
    FontUnicode('\u{00CF}', LATIN_LEGACY[47]),
    FontUnicode('\u{00D0}', LATIN_LEGACY[48]),
    FontUnicode('\u{00D1}', LATIN_LEGACY[49]),
    FontUnicode('\u{00D2}', LATIN_LEGACY[50]),
    FontUnicode('\u{00D3}', LATIN_LEGACY[51]),
    FontUnicode('\u{00D4}', LATIN_LEGACY[52]),
    FontUnicode('\u{00D5}', LATIN_LEGACY[53]),
    FontUnicode('\u{00D6}', LATIN_LEGACY[54]),
    FontUnicode('\u{00D7}', LATIN_LEGACY[55]),
    FontUnicode('\u{00D8}', LATIN_LEGACY[56]),
    FontUnicode('\u{00D9}', LATIN_LEGACY[57]),
    FontUnicode('\u{00DA}', LATIN_LEGACY[58]),
    FontUnicode('\u{00DB}', LATIN_LEGACY[59]),
    FontUnicode('\u{00DC}', LATIN_LEGACY[60]),
    FontUnicode('\u{00DD}', LATIN_LEGACY[61]),
    FontUnicode('\u{00DE}', LATIN_LEGACY[62]),
    FontUnicode('\u{00DF}', LATIN_LEGACY[63]),
    FontUnicode('\u{00E0}', LATIN_LEGACY[64]),
    FontUnicode('\u{00E1}', LATIN_LEGACY[65]),
    FontUnicode('\u{00E2}', LATIN_LEGACY[66]),
    FontUnicode('\u{00E3}', LATIN_LEGACY[67]),
    FontUnicode('\u{00E4}', LATIN_LEGACY[68]),
    FontUnicode('\u{00E5}', LATIN_LEGACY[69]),
    FontUnicode('\u{00E6}', LATIN_LEGACY[70]),
    FontUnicode('\u{00E7}', LATIN_LEGACY[71]),
    FontUnicode('\u{00E8}', LATIN_LEGACY[72]),
    FontUnicode('\u{00E9}', LATIN_LEGACY[73]),
    FontUnicode('\u{00EA}', LATIN_LEGACY[74]),
    FontUnicode('\u{00EB}', LATIN_LEGACY[75]),
    FontUnicode('\u{00EC}', LATIN_LEGACY[76]),
    FontUnicode('\u{00ED}', LATIN_LEGACY[77]),
    FontUnicode('\u{00EE}', LATIN_LEGACY[78]),
    FontUnicode('\u{00EF}', LATIN_LEGACY[79]),
    FontUnicode('\u{00F0}', LATIN_LEGACY[80]),
    FontUnicode('\u{00F1}', LATIN_LEGACY[81]),
    FontUnicode('\u{00F2}', LATIN_LEGACY[82]),
    FontUnicode('\u{00F3}', LATIN_LEGACY[83]),
    FontUnicode('\u{00F4}', LATIN_LEGACY[84]),
    FontUnicode('\u{00F5}', LATIN_LEGACY[85]),
    FontUnicode('\u{00F6}', LATIN_LEGACY[86]),
    FontUnicode('\u{00F7}', LATIN_LEGACY[87]),
    FontUnicode('\u{00F8}', LATIN_LEGACY[88]),
    FontUnicode('\u{00F9}', LATIN_LEGACY[89]),
    FontUnicode('\u{00FA}', LATIN_LEGACY[90]),
    FontUnicode('\u{00FB}', LATIN_LEGACY[91]),
    FontUnicode('\u{00FC}', LATIN_LEGACY[92]),
    FontUnicode('\u{00FD}', LATIN_LEGACY[93]),
    FontUnicode('\u{00FE}', LATIN_LEGACY[94]),
    FontUnicode('\u{00FF}', LATIN_LEGACY[95]),
];

pub const LATIN_FONTS: LatinFonts = LatinFonts(LATIN_UNICODE);

pub struct LatinFonts([FontUnicode; 96]);

impl LatinFonts {
    pub fn new() -> Self {
        LatinFonts(LATIN_UNICODE)
    }
}

impl fmt::Debug for LatinFonts {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, stringify!(LATIN_UNICODE))
    }
}

impl PartialEq for LatinFonts {
    fn eq(&self, other: &LatinFonts) -> bool {
        self.0
            .iter()
            .zip(other.0.iter())
            .fold(true, |eq, (a, b)| eq && a == b)
    }
}

impl Default for LatinFonts {
    fn default() -> Self {
        LatinFonts::new()
    }
}

impl UnicodeFonts for LatinFonts {
    fn get(&self, key: char) -> Option<[u8; 8]> {
        match self.get_font(key) {
            Some(font) => Some(font.into()),
            None => None,
        }
    }

    fn get_font(&self, key: char) -> Option<FontUnicode> {
        match self.0.binary_search_by_key(&key, |&f| f.char()) {
            Ok(idx) => <[_]>::get(&self.0, idx).copied(),
            _ => None,
        }
    }

    fn iter(&self) -> ::core::slice::Iter<'_, FontUnicode> {
        self.0.iter()
    }

    #[cfg(feature = "std")]
    fn print_set(&self) {
        println!();
        println!("# `{:?}`", self);
        for (idx, font) in self.0.iter().enumerate() {
            print!("## `{:?}[{:?}]: U+{:04X}`", self, idx, font.char() as u32,);
            if font.is_whitespace() {
                println!(" `WHITESPACE`");
            } else {
                println!();
                println!("`{:?}`", font.to_string());
                println!();
                println!("```text");
                for x in &font.byte_array() {
                    for bit in 0..8 {
                        match *x & 1 << bit {
                            0 => print!("░"),
                            _ => print!("█"),
                        }
                    }
                    println!();
                }
                println!("```");
                println!();
            }
        }
    }

    #[cfg(feature = "std")]
    fn to_vec(&self) -> Vec<(char, FontUnicode)> {
        self.0.iter().fold(Vec::with_capacity(128), |mut v, font| {
            v.push((font.char(), *font));
            v
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latin_fonts_inner_array_is_sorted_by_unicode_key() {
        let mut sorted = LATIN_UNICODE;
        sorted.sort_by_key(|f| f.char());
        for (idx, key) in sorted.iter().enumerate() {
            assert_eq!(LATIN_UNICODE[idx].char(), key.char());
        }
    }

    #[test]
    fn latin_set_implements_default_trait_with_method_new() {
        let latin_set: LatinFonts = Default::default();
        assert_eq!(latin_set, LatinFonts::new());
    }

    #[test]
    fn latin_fonts_constant_is_equal_to_a_new_instance() {
        assert_eq!(LATIN_FONTS, LatinFonts::new());
    }

    #[test]
    fn latin_fonts_constant_wraps_basic_unicode_constant() {
        let latin = LatinFonts::new();
        assert!(latin.0.len() == LATIN_UNICODE.len());
        for (idx, font) in latin.0.iter().enumerate() {
            assert_eq!(font, &LATIN_UNICODE[idx]);
        }
    }
}
