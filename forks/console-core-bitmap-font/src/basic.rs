//! Basic Latin. `U+0000` - `U+007F`
use super::{legacy::BASIC_LEGACY, FontUnicode, UnicodeFonts};

use core::fmt;

pub const BASIC_UNICODE: [FontUnicode; 128] = [
    FontUnicode('\u{0000}', BASIC_LEGACY[0]),
    FontUnicode('\u{0001}', BASIC_LEGACY[1]),
    FontUnicode('\u{0002}', BASIC_LEGACY[2]),
    FontUnicode('\u{0003}', BASIC_LEGACY[3]),
    FontUnicode('\u{0004}', BASIC_LEGACY[4]),
    FontUnicode('\u{0005}', BASIC_LEGACY[5]),
    FontUnicode('\u{0006}', BASIC_LEGACY[6]),
    FontUnicode('\u{0007}', BASIC_LEGACY[7]),
    FontUnicode('\u{0008}', BASIC_LEGACY[8]),
    FontUnicode('\u{0009}', BASIC_LEGACY[9]),
    FontUnicode('\u{000A}', BASIC_LEGACY[10]),
    FontUnicode('\u{000B}', BASIC_LEGACY[11]),
    FontUnicode('\u{000C}', BASIC_LEGACY[12]),
    FontUnicode('\u{000D}', BASIC_LEGACY[13]),
    FontUnicode('\u{000E}', BASIC_LEGACY[14]),
    FontUnicode('\u{000F}', BASIC_LEGACY[15]),
    FontUnicode('\u{0010}', BASIC_LEGACY[16]),
    FontUnicode('\u{0011}', BASIC_LEGACY[17]),
    FontUnicode('\u{0012}', BASIC_LEGACY[18]),
    FontUnicode('\u{0013}', BASIC_LEGACY[19]),
    FontUnicode('\u{0014}', BASIC_LEGACY[20]),
    FontUnicode('\u{0015}', BASIC_LEGACY[21]),
    FontUnicode('\u{0016}', BASIC_LEGACY[22]),
    FontUnicode('\u{0017}', BASIC_LEGACY[23]),
    FontUnicode('\u{0018}', BASIC_LEGACY[24]),
    FontUnicode('\u{0019}', BASIC_LEGACY[25]),
    FontUnicode('\u{001A}', BASIC_LEGACY[26]),
    FontUnicode('\u{001B}', BASIC_LEGACY[27]),
    FontUnicode('\u{001C}', BASIC_LEGACY[28]),
    FontUnicode('\u{001D}', BASIC_LEGACY[29]),
    FontUnicode('\u{001E}', BASIC_LEGACY[30]),
    FontUnicode('\u{001F}', BASIC_LEGACY[31]),
    FontUnicode('\u{0020}', BASIC_LEGACY[32]),
    FontUnicode('\u{0021}', BASIC_LEGACY[33]),
    FontUnicode('\u{0022}', BASIC_LEGACY[34]),
    FontUnicode('\u{0023}', BASIC_LEGACY[35]),
    FontUnicode('\u{0024}', BASIC_LEGACY[36]),
    FontUnicode('\u{0025}', BASIC_LEGACY[37]),
    FontUnicode('\u{0026}', BASIC_LEGACY[38]),
    FontUnicode('\u{0027}', BASIC_LEGACY[39]),
    FontUnicode('\u{0028}', BASIC_LEGACY[40]),
    FontUnicode('\u{0029}', BASIC_LEGACY[41]),
    FontUnicode('\u{002A}', BASIC_LEGACY[42]),
    FontUnicode('\u{002B}', BASIC_LEGACY[43]),
    FontUnicode('\u{002C}', BASIC_LEGACY[44]),
    FontUnicode('\u{002D}', BASIC_LEGACY[45]),
    FontUnicode('\u{002E}', BASIC_LEGACY[46]),
    FontUnicode('\u{002F}', BASIC_LEGACY[47]),
    FontUnicode('\u{0030}', BASIC_LEGACY[48]),
    FontUnicode('\u{0031}', BASIC_LEGACY[49]),
    FontUnicode('\u{0032}', BASIC_LEGACY[50]),
    FontUnicode('\u{0033}', BASIC_LEGACY[51]),
    FontUnicode('\u{0034}', BASIC_LEGACY[52]),
    FontUnicode('\u{0035}', BASIC_LEGACY[53]),
    FontUnicode('\u{0036}', BASIC_LEGACY[54]),
    FontUnicode('\u{0037}', BASIC_LEGACY[55]),
    FontUnicode('\u{0038}', BASIC_LEGACY[56]),
    FontUnicode('\u{0039}', BASIC_LEGACY[57]),
    FontUnicode('\u{003A}', BASIC_LEGACY[58]),
    FontUnicode('\u{003B}', BASIC_LEGACY[59]),
    FontUnicode('\u{003C}', BASIC_LEGACY[60]),
    FontUnicode('\u{003D}', BASIC_LEGACY[61]),
    FontUnicode('\u{003E}', BASIC_LEGACY[62]),
    FontUnicode('\u{003F}', BASIC_LEGACY[63]),
    FontUnicode('\u{0040}', BASIC_LEGACY[64]),
    FontUnicode('\u{0041}', BASIC_LEGACY[65]),
    FontUnicode('\u{0042}', BASIC_LEGACY[66]),
    FontUnicode('\u{0043}', BASIC_LEGACY[67]),
    FontUnicode('\u{0044}', BASIC_LEGACY[68]),
    FontUnicode('\u{0045}', BASIC_LEGACY[69]),
    FontUnicode('\u{0046}', BASIC_LEGACY[70]),
    FontUnicode('\u{0047}', BASIC_LEGACY[71]),
    FontUnicode('\u{0048}', BASIC_LEGACY[72]),
    FontUnicode('\u{0049}', BASIC_LEGACY[73]),
    FontUnicode('\u{004A}', BASIC_LEGACY[74]),
    FontUnicode('\u{004B}', BASIC_LEGACY[75]),
    FontUnicode('\u{004C}', BASIC_LEGACY[76]),
    FontUnicode('\u{004D}', BASIC_LEGACY[77]),
    FontUnicode('\u{004E}', BASIC_LEGACY[78]),
    FontUnicode('\u{004F}', BASIC_LEGACY[79]),
    FontUnicode('\u{0050}', BASIC_LEGACY[80]),
    FontUnicode('\u{0051}', BASIC_LEGACY[81]),
    FontUnicode('\u{0052}', BASIC_LEGACY[82]),
    FontUnicode('\u{0053}', BASIC_LEGACY[83]),
    FontUnicode('\u{0054}', BASIC_LEGACY[84]),
    FontUnicode('\u{0055}', BASIC_LEGACY[85]),
    FontUnicode('\u{0056}', BASIC_LEGACY[86]),
    FontUnicode('\u{0057}', BASIC_LEGACY[87]),
    FontUnicode('\u{0058}', BASIC_LEGACY[88]),
    FontUnicode('\u{0059}', BASIC_LEGACY[89]),
    FontUnicode('\u{005A}', BASIC_LEGACY[90]),
    FontUnicode('\u{005B}', BASIC_LEGACY[91]),
    FontUnicode('\u{005C}', BASIC_LEGACY[92]),
    FontUnicode('\u{005D}', BASIC_LEGACY[93]),
    FontUnicode('\u{005E}', BASIC_LEGACY[94]),
    FontUnicode('\u{005F}', BASIC_LEGACY[95]),
    FontUnicode('\u{0060}', BASIC_LEGACY[96]),
    FontUnicode('\u{0061}', BASIC_LEGACY[97]),
    FontUnicode('\u{0062}', BASIC_LEGACY[98]),
    FontUnicode('\u{0063}', BASIC_LEGACY[99]),
    FontUnicode('\u{0064}', BASIC_LEGACY[100]),
    FontUnicode('\u{0065}', BASIC_LEGACY[101]),
    FontUnicode('\u{0066}', BASIC_LEGACY[102]),
    FontUnicode('\u{0067}', BASIC_LEGACY[103]),
    FontUnicode('\u{0068}', BASIC_LEGACY[104]),
    FontUnicode('\u{0069}', BASIC_LEGACY[105]),
    FontUnicode('\u{006A}', BASIC_LEGACY[106]),
    FontUnicode('\u{006B}', BASIC_LEGACY[107]),
    FontUnicode('\u{006C}', BASIC_LEGACY[108]),
    FontUnicode('\u{006D}', BASIC_LEGACY[109]),
    FontUnicode('\u{006E}', BASIC_LEGACY[110]),
    FontUnicode('\u{006F}', BASIC_LEGACY[111]),
    FontUnicode('\u{0070}', BASIC_LEGACY[112]),
    FontUnicode('\u{0071}', BASIC_LEGACY[113]),
    FontUnicode('\u{0072}', BASIC_LEGACY[114]),
    FontUnicode('\u{0073}', BASIC_LEGACY[115]),
    FontUnicode('\u{0074}', BASIC_LEGACY[116]),
    FontUnicode('\u{0075}', BASIC_LEGACY[117]),
    FontUnicode('\u{0076}', BASIC_LEGACY[118]),
    FontUnicode('\u{0077}', BASIC_LEGACY[119]),
    FontUnicode('\u{0078}', BASIC_LEGACY[120]),
    FontUnicode('\u{0079}', BASIC_LEGACY[121]),
    FontUnicode('\u{007A}', BASIC_LEGACY[122]),
    FontUnicode('\u{007B}', BASIC_LEGACY[123]),
    FontUnicode('\u{007C}', BASIC_LEGACY[124]),
    FontUnicode('\u{007D}', BASIC_LEGACY[125]),
    FontUnicode('\u{007E}', BASIC_LEGACY[126]),
    FontUnicode('\u{007F}', BASIC_LEGACY[127]),
];

pub const BASIC_FONTS: BasicFonts = BasicFonts(BASIC_UNICODE);

pub struct BasicFonts([FontUnicode; 128]);

impl fmt::Debug for BasicFonts {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, stringify!(BASIC_UNICODE))
    }
}

impl PartialEq for BasicFonts {
    fn eq(&self, other: &BasicFonts) -> bool {
        self.0
            .iter()
            .zip(other.0.iter())
            .fold(true, |eq, (a, b)| eq && a == b)
    }
}

impl BasicFonts {
    pub fn new() -> Self {
        BasicFonts(BASIC_UNICODE)
    }
}

impl Default for BasicFonts {
    fn default() -> Self {
        BasicFonts::new()
    }
}

impl UnicodeFonts for BasicFonts {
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
    fn basic_fonts_inner_array_is_sorted_by_unicode_key() {
        let mut sorted = BASIC_UNICODE;
        sorted.sort_by_key(|f| f.char());
        for (idx, key) in sorted.iter().enumerate() {
            assert_eq!(BASIC_UNICODE[idx].char(), key.char());
        }
    }

    #[test]
    fn basic_set_implements_default_trait_with_method_new() {
        let basic_set: BasicFonts = Default::default();
        assert_eq!(basic_set, BasicFonts::new());
    }

    #[test]
    fn basic_fonts_constant_is_equal_to_a_new_instance() {
        assert_eq!(BASIC_FONTS, BasicFonts::new());
    }

    #[test]
    fn basic_fonts_constant_wraps_basic_unicode_constant() {
        let basic = BasicFonts::new();
        assert!(basic.0.len() == BASIC_UNICODE.len());
        for (idx, font) in basic.0.iter().enumerate() {
            assert_eq!(font, &BASIC_UNICODE[idx]);
        }
    }
}
