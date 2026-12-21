//!  Box Drawing. `U+2500 - U+257F`
use super::{legacy::BOX_LEGACY, FontUnicode, UnicodeFonts};
use core::fmt;

pub const BOX_UNICODE: [FontUnicode; 128] = [
    FontUnicode('\u{2500}', BOX_LEGACY[0]),
    FontUnicode('\u{2501}', BOX_LEGACY[1]),
    FontUnicode('\u{2502}', BOX_LEGACY[2]),
    FontUnicode('\u{2503}', BOX_LEGACY[3]),
    FontUnicode('\u{2504}', BOX_LEGACY[4]),
    FontUnicode('\u{2505}', BOX_LEGACY[5]),
    FontUnicode('\u{2506}', BOX_LEGACY[6]),
    FontUnicode('\u{2507}', BOX_LEGACY[7]),
    FontUnicode('\u{2508}', BOX_LEGACY[8]),
    FontUnicode('\u{2509}', BOX_LEGACY[9]),
    FontUnicode('\u{250A}', BOX_LEGACY[10]),
    FontUnicode('\u{250B}', BOX_LEGACY[11]),
    FontUnicode('\u{250C}', BOX_LEGACY[12]),
    FontUnicode('\u{250D}', BOX_LEGACY[13]),
    FontUnicode('\u{250E}', BOX_LEGACY[14]),
    FontUnicode('\u{250F}', BOX_LEGACY[15]),
    FontUnicode('\u{2510}', BOX_LEGACY[16]),
    FontUnicode('\u{2511}', BOX_LEGACY[17]),
    FontUnicode('\u{2512}', BOX_LEGACY[18]),
    FontUnicode('\u{2513}', BOX_LEGACY[19]),
    FontUnicode('\u{2514}', BOX_LEGACY[20]),
    FontUnicode('\u{2515}', BOX_LEGACY[21]),
    FontUnicode('\u{2516}', BOX_LEGACY[22]),
    FontUnicode('\u{2517}', BOX_LEGACY[23]),
    FontUnicode('\u{2518}', BOX_LEGACY[24]),
    FontUnicode('\u{2519}', BOX_LEGACY[25]),
    FontUnicode('\u{251A}', BOX_LEGACY[26]),
    FontUnicode('\u{251B}', BOX_LEGACY[27]),
    FontUnicode('\u{251C}', BOX_LEGACY[28]),
    FontUnicode('\u{251D}', BOX_LEGACY[29]),
    FontUnicode('\u{251E}', BOX_LEGACY[30]),
    FontUnicode('\u{251F}', BOX_LEGACY[31]),
    FontUnicode('\u{2520}', BOX_LEGACY[32]),
    FontUnicode('\u{2521}', BOX_LEGACY[33]),
    FontUnicode('\u{2522}', BOX_LEGACY[34]),
    FontUnicode('\u{2523}', BOX_LEGACY[35]),
    FontUnicode('\u{2524}', BOX_LEGACY[36]),
    FontUnicode('\u{2525}', BOX_LEGACY[37]),
    FontUnicode('\u{2526}', BOX_LEGACY[38]),
    FontUnicode('\u{2527}', BOX_LEGACY[39]),
    FontUnicode('\u{2528}', BOX_LEGACY[40]),
    FontUnicode('\u{2529}', BOX_LEGACY[41]),
    FontUnicode('\u{252A}', BOX_LEGACY[42]),
    FontUnicode('\u{252B}', BOX_LEGACY[43]),
    FontUnicode('\u{252C}', BOX_LEGACY[44]),
    FontUnicode('\u{252D}', BOX_LEGACY[45]),
    FontUnicode('\u{252E}', BOX_LEGACY[46]),
    FontUnicode('\u{252F}', BOX_LEGACY[47]),
    FontUnicode('\u{2530}', BOX_LEGACY[48]),
    FontUnicode('\u{2531}', BOX_LEGACY[49]),
    FontUnicode('\u{2532}', BOX_LEGACY[50]),
    FontUnicode('\u{2533}', BOX_LEGACY[51]),
    FontUnicode('\u{2534}', BOX_LEGACY[52]),
    FontUnicode('\u{2535}', BOX_LEGACY[53]),
    FontUnicode('\u{2536}', BOX_LEGACY[54]),
    FontUnicode('\u{2537}', BOX_LEGACY[55]),
    FontUnicode('\u{2538}', BOX_LEGACY[56]),
    FontUnicode('\u{2539}', BOX_LEGACY[57]),
    FontUnicode('\u{253A}', BOX_LEGACY[58]),
    FontUnicode('\u{253B}', BOX_LEGACY[59]),
    FontUnicode('\u{253C}', BOX_LEGACY[60]),
    FontUnicode('\u{253D}', BOX_LEGACY[61]),
    FontUnicode('\u{253E}', BOX_LEGACY[62]),
    FontUnicode('\u{253F}', BOX_LEGACY[63]),
    FontUnicode('\u{2540}', BOX_LEGACY[64]),
    FontUnicode('\u{2541}', BOX_LEGACY[65]),
    FontUnicode('\u{2542}', BOX_LEGACY[66]),
    FontUnicode('\u{2543}', BOX_LEGACY[67]),
    FontUnicode('\u{2544}', BOX_LEGACY[68]),
    FontUnicode('\u{2545}', BOX_LEGACY[69]),
    FontUnicode('\u{2546}', BOX_LEGACY[70]),
    FontUnicode('\u{2547}', BOX_LEGACY[72]),
    FontUnicode('\u{2548}', BOX_LEGACY[71]),
    FontUnicode('\u{2549}', BOX_LEGACY[74]),
    FontUnicode('\u{254A}', BOX_LEGACY[73]),
    FontUnicode('\u{254B}', BOX_LEGACY[75]),
    FontUnicode('\u{254C}', BOX_LEGACY[76]),
    FontUnicode('\u{254D}', BOX_LEGACY[77]),
    FontUnicode('\u{254E}', BOX_LEGACY[78]),
    FontUnicode('\u{254F}', BOX_LEGACY[79]),
    FontUnicode('\u{2550}', BOX_LEGACY[80]),
    FontUnicode('\u{2551}', BOX_LEGACY[81]),
    FontUnicode('\u{2552}', BOX_LEGACY[82]),
    FontUnicode('\u{2553}', BOX_LEGACY[83]),
    FontUnicode('\u{2554}', BOX_LEGACY[84]),
    FontUnicode('\u{2555}', BOX_LEGACY[85]),
    FontUnicode('\u{2556}', BOX_LEGACY[86]),
    FontUnicode('\u{2557}', BOX_LEGACY[87]),
    FontUnicode('\u{2558}', BOX_LEGACY[88]),
    FontUnicode('\u{2559}', BOX_LEGACY[89]),
    FontUnicode('\u{255A}', BOX_LEGACY[90]),
    FontUnicode('\u{255B}', BOX_LEGACY[91]),
    FontUnicode('\u{255C}', BOX_LEGACY[92]),
    FontUnicode('\u{255D}', BOX_LEGACY[93]),
    FontUnicode('\u{255E}', BOX_LEGACY[94]),
    FontUnicode('\u{255F}', BOX_LEGACY[95]),
    FontUnicode('\u{2560}', BOX_LEGACY[96]),
    FontUnicode('\u{2561}', BOX_LEGACY[97]),
    FontUnicode('\u{2562}', BOX_LEGACY[98]),
    FontUnicode('\u{2563}', BOX_LEGACY[99]),
    FontUnicode('\u{2564}', BOX_LEGACY[100]),
    FontUnicode('\u{2565}', BOX_LEGACY[101]),
    FontUnicode('\u{2566}', BOX_LEGACY[102]),
    FontUnicode('\u{2567}', BOX_LEGACY[103]),
    FontUnicode('\u{2568}', BOX_LEGACY[104]),
    FontUnicode('\u{2569}', BOX_LEGACY[105]),
    FontUnicode('\u{256A}', BOX_LEGACY[106]),
    FontUnicode('\u{256B}', BOX_LEGACY[107]),
    FontUnicode('\u{256C}', BOX_LEGACY[108]),
    FontUnicode('\u{256D}', BOX_LEGACY[109]),
    FontUnicode('\u{256E}', BOX_LEGACY[110]),
    FontUnicode('\u{256F}', BOX_LEGACY[111]),
    FontUnicode('\u{2570}', BOX_LEGACY[112]),
    FontUnicode('\u{2571}', BOX_LEGACY[113]),
    FontUnicode('\u{2572}', BOX_LEGACY[114]),
    FontUnicode('\u{2573}', BOX_LEGACY[115]),
    FontUnicode('\u{2574}', BOX_LEGACY[116]),
    FontUnicode('\u{2575}', BOX_LEGACY[117]),
    FontUnicode('\u{2576}', BOX_LEGACY[118]),
    FontUnicode('\u{2577}', BOX_LEGACY[119]),
    FontUnicode('\u{2578}', BOX_LEGACY[120]),
    FontUnicode('\u{2579}', BOX_LEGACY[121]),
    FontUnicode('\u{257A}', BOX_LEGACY[122]),
    FontUnicode('\u{257B}', BOX_LEGACY[123]),
    FontUnicode('\u{257C}', BOX_LEGACY[124]),
    FontUnicode('\u{257D}', BOX_LEGACY[125]),
    FontUnicode('\u{257E}', BOX_LEGACY[126]),
    FontUnicode('\u{257F}', BOX_LEGACY[127]),
];

pub const BOX_FONTS: BoxFonts = BoxFonts(BOX_UNICODE);

pub struct BoxFonts([FontUnicode; 128]);

impl BoxFonts {
    pub fn new() -> Self {
        BoxFonts(BOX_UNICODE)
    }
}

impl fmt::Debug for BoxFonts {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, stringify!(BOX_UNICODE))
    }
}

impl PartialEq for BoxFonts {
    fn eq(&self, other: &BoxFonts) -> bool {
        self.0
            .iter()
            .zip(other.0.iter())
            .fold(true, |eq, (a, b)| eq && a == b)
    }
}

impl Default for BoxFonts {
    fn default() -> Self {
        BoxFonts::new()
    }
}

impl UnicodeFonts for BoxFonts {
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
    fn box_fonts_inner_array_is_sorted_by_unicode_key() {
        let mut sorted = BOX_UNICODE;
        sorted.sort_by_key(|f| f.char());
        for (idx, key) in sorted.iter().enumerate() {
            assert_eq!(BOX_UNICODE[idx].char(), key.char());
        }
    }

    #[test]
    fn box_set_implements_default_trait_with_method_new() {
        let box_set: BoxFonts = Default::default();
        assert_eq!(box_set, BoxFonts::new());
    }

    #[test]
    fn box_fonts_constant_is_equal_to_a_new_instance() {
        assert_eq!(BOX_FONTS, BoxFonts::new());
    }

    #[test]
    fn box_fonts_constant_wraps_basic_unicode_constant() {
        let box_font = BoxFonts::new();
        assert!(box_font.0.len() == BOX_UNICODE.len());
        for (idx, font) in box_font.0.iter().enumerate() {
            assert_eq!(font, &BOX_UNICODE[idx]);
        }
    }
}
