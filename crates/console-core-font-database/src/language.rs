//! Windows font language identifiers and their original display names.
//!
//! The internal discriminants carry even parity. Windows identifiers are
//! decoded by `windows_language`.

use console_core_never::Never;

struct Names {
  primary: &'static str,
  region: &'static str,
}

#[cfg_attr(
  dylint_lib = "explicit080_macro_budget",
  expect(
    explicit080_macro_budget,
    reason = "one row keeps the Windows identifier, parity-protected variant, primary language and region together for all 206 locales"
  )
)]
macro_rules! languages {
  ($($id:literal => $variant:ident = $tag:literal, $primary:literal, $region:literal;)+) => {
    #[expect(
      non_camel_case_types,
      reason = "public variants retain the upstream Windows language identifiers used in font name records"
    )]
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    #[cfg_attr(feature = "fs", derive(serde::Serialize, serde::Deserialize))]
    #[repr(u16)]
    pub enum Language {
      $($variant = $tag,)+
    }

    impl Language {
      pub(crate) fn windows_language(id: u16) -> Result<Self, Never> {
        Ok(match id {
          $($id => Self::$variant,)+
          _ => Self::Unknown,
        })
      }

      fn names(&self) -> Result<Names, Never> {
        Ok(match self {
          $(Self::$variant => Names { primary: $primary, region: $region },)+
        })
      }
    }
  };
}

languages! {
  0x0000 => Unknown = 0, "Unknown", "Unknown";
  0x0436 => Afrikaans_SouthAfrica = 0x101, "Afrikaans", "South Africa";
  0x041C => Albanian_Albania = 0x102, "Albanian", "Albania";
  0x0484 => Alsatian_France = 0x3, "Alsatian", "France";
  0x045E => Amharic_Ethiopia = 0x104, "Amharic", "Ethiopia";
  0x1401 => Arabic_Algeria = 0x5, "Arabic", "Algeria";
  0x3C01 => Arabic_Bahrain = 0x6, "Arabic", "Bahrain";
  0x0C01 => Arabic_Egypt = 0x107, "Arabic", "Egypt";
  0x0801 => Arabic_Iraq = 0x108, "Arabic", "Iraq";
  0x2C01 => Arabic_Jordan = 0x9, "Arabic", "Jordan";
  0x3401 => Arabic_Kuwait = 0xa, "Arabic", "Kuwait";
  0x3001 => Arabic_Lebanon = 0x10b, "Arabic", "Lebanon";
  0x1001 => Arabic_Libya = 0xc, "Arabic", "Libya";
  0x1801 => Arabic_Morocco = 0x10d, "Arabic", "Morocco";
  0x2001 => Arabic_Oman = 0x10e, "Arabic", "Oman";
  0x4001 => Arabic_Qatar = 0xf, "Arabic", "Qatar";
  0x0401 => Arabic_SaudiArabia = 0x110, "Arabic", "Saudi Arabia";
  0x2801 => Arabic_Syria = 0x11, "Arabic", "Syria";
  0x1C01 => Arabic_Tunisia = 0x12, "Arabic", "Tunisia";
  0x3801 => Arabic_UAE = 0x113, "Arabic", "U.A.E.";
  0x2401 => Arabic_Yemen = 0x14, "Arabic", "Yemen";
  0x042B => Armenian_Armenia = 0x115, "Armenian", "Armenia";
  0x044D => Assamese_India = 0x116, "Assamese", "India";
  0x082C => Azeri_Cyrillic_Azerbaijan = 0x17, "Azeri (Cyrillic)", "Azerbaijan";
  0x042C => Azeri_Latin_Azerbaijan = 0x18, "Azeri (Latin)", "Azerbaijan";
  0x046D => Bashkir_Russia = 0x119, "Bashkir", "Russia";
  0x042D => Basque_Basque = 0x11a, "Basque", "Basque";
  0x0423 => Belarusian_Belarus = 0x1b, "Belarusian", "Belarus";
  0x0845 => Bengali_Bangladesh = 0x11c, "Bengali", "Bangladesh";
  0x0445 => Bengali_India = 0x1d, "Bengali", "India";
  0x201A => Bosnian_Cyrillic_BosniaAndHerzegovina = 0x1e, "Bosnian (Cyrillic)", "Bosnia and Herzegovina";
  0x141A => Bosnian_Latin_BosniaAndHerzegovina = 0x11f, "Bosnian (Latin)", "Bosnia and Herzegovina";
  0x047E => Breton_France = 0x120, "Breton", "France";
  0x0402 => Bulgarian_Bulgaria = 0x21, "Bulgarian", "Bulgaria";
  0x0403 => Catalan_Catalan = 0x22, "Catalan", "Catalan";
  0x0C04 => Chinese_HongKongSAR = 0x123, "Chinese", "Hong Kong S.A.R.";
  0x1404 => Chinese_MacaoSAR = 0x24, "Chinese", "Macao S.A.R.";
  0x0804 => Chinese_PeoplesRepublicOfChina = 0x125, "Chinese", "People's Republic of China";
  0x1004 => Chinese_Singapore = 0x126, "Chinese", "Singapore";
  0x0404 => Chinese_Taiwan = 0x27, "Chinese", "Taiwan";
  0x0483 => Corsican_France = 0x28, "Corsican", "France";
  0x041A => Croatian_Croatia = 0x129, "Croatian", "Croatia";
  0x101A => Croatian_Latin_BosniaAndHerzegovina = 0x12a, "Croatian (Latin)", "Bosnia and Herzegovina";
  0x0405 => Czech_CzechRepublic = 0x2b, "Czech", "Czech Republic";
  0x0406 => Danish_Denmark = 0x12c, "Danish", "Denmark";
  0x048C => Dari_Afghanistan = 0x2d, "Dari", "Afghanistan";
  0x0465 => Divehi_Maldives = 0x2e, "Divehi", "Maldives";
  0x0813 => Dutch_Belgium = 0x12f, "Dutch", "Belgium";
  0x0413 => Dutch_Netherlands = 0x30, "Dutch", "Netherlands";
  0x0C09 => English_Australia = 0x131, "English", "Australia";
  0x2809 => English_Belize = 0x132, "English", "Belize";
  0x1009 => English_Canada = 0x33, "English", "Canada";
  0x2409 => English_Caribbean = 0x134, "English", "Caribbean";
  0x4009 => English_India = 0x35, "English", "India";
  0x1809 => English_Ireland = 0x36, "English", "Ireland";
  0x2009 => English_Jamaica = 0x137, "English", "Jamaica";
  0x4409 => English_Malaysia = 0x138, "English", "Malaysia";
  0x1409 => English_NewZealand = 0x39, "English", "New Zealand";
  0x3409 => English_RepublicOfThePhilippines = 0x3a, "English", "Republic of the Philippines";
  0x4809 => English_Singapore = 0x13b, "English", "Singapore";
  0x1C09 => English_SouthAfrica = 0x3c, "English", "South Africa";
  0x2C09 => English_TrinidadAndTobago = 0x13d, "English", "Trinidad and Tobago";
  0x0809 => English_UnitedKingdom = 0x13e, "English", "United Kingdom";
  0x0409 => English_UnitedStates = 0x3f, "English", "United States";
  0x3009 => English_Zimbabwe = 0x140, "English", "Zimbabwe";
  0x0425 => Estonian_Estonia = 0x41, "Estonian", "Estonia";
  0x0438 => Faroese_FaroeIslands = 0x42, "Faroese", "Faroe Islands";
  0x0464 => Filipino_Philippines = 0x143, "Filipino", "Philippines";
  0x040B => Finnish_Finland = 0x44, "Finnish", "Finland";
  0x080C => French_Belgium = 0x145, "French", "Belgium";
  0x0C0C => French_Canada = 0x146, "French", "Canada";
  0x040C => French_France = 0x47, "French", "France";
  0x140c => French_Luxembourg = 0x48, "French", "Luxembourg";
  0x180C => French_PrincipalityOfMonaco = 0x149, "French", "Principality of Monaco";
  0x100C => French_Switzerland = 0x14a, "French", "Switzerland";
  0x0462 => Frisian_Netherlands = 0x4b, "Frisian", "Netherlands";
  0x0456 => Galician_Galician = 0x14c, "Galician", "Galician";
  0x0437 => Georgian_Georgia = 0x4d, "Georgian", "Georgia";
  0x0C07 => German_Austria = 0x4e, "German", "Austria";
  0x0407 => German_Germany = 0x14f, "German", "Germany";
  0x1407 => German_Liechtenstein = 0x50, "German", "Liechtenstein";
  0x1007 => German_Luxembourg = 0x151, "German", "Luxembourg";
  0x0807 => German_Switzerland = 0x152, "German", "Switzerland";
  0x0408 => Greek_Greece = 0x53, "Greek", "Greece";
  0x046F => Greenlandic_Greenland = 0x154, "Greenlandic", "Greenland";
  0x0447 => Gujarati_India = 0x55, "Gujarati", "India";
  0x0468 => Hausa_Latin_Nigeria = 0x56, "Hausa (Latin)", "Nigeria";
  0x040D => Hebrew_Israel = 0x157, "Hebrew", "Israel";
  0x0439 => Hindi_India = 0x158, "Hindi", "India";
  0x040E => Hungarian_Hungary = 0x59, "Hungarian", "Hungary";
  0x040F => Icelandic_Iceland = 0x5a, "Icelandic", "Iceland";
  0x0470 => Igbo_Nigeria = 0x15b, "Igbo", "Nigeria";
  0x0421 => Indonesian_Indonesia = 0x5c, "Indonesian", "Indonesia";
  0x045D => Inuktitut_Canada = 0x15d, "Inuktitut", "Canada";
  0x085D => Inuktitut_Latin_Canada = 0x15e, "Inuktitut (Latin)", "Canada";
  0x083C => Irish_Ireland = 0x5f, "Irish", "Ireland";
  0x0434 => isiXhosa_SouthAfrica = 0x60, "isiXhosa", "South Africa";
  0x0435 => isiZulu_SouthAfrica = 0x161, "isiZulu", "South Africa";
  0x0410 => Italian_Italy = 0x162, "Italian", "Italy";
  0x0810 => Italian_Switzerland = 0x63, "Italian", "Switzerland";
  0x0411 => Japanese_Japan = 0x164, "Japanese", "Japan";
  0x044B => Kannada_India = 0x65, "Kannada", "India";
  0x043F => Kazakh_Kazakhstan = 0x66, "Kazakh", "Kazakhstan";
  0x0453 => Khmer_Cambodia = 0x167, "Khmer", "Cambodia";
  0x0486 => Kiche_Guatemala = 0x168, "K'iche", "Guatemala";
  0x0487 => Kinyarwanda_Rwanda = 0x69, "Kinyarwanda", "Rwanda";
  0x0441 => Kiswahili_Kenya = 0x6a, "Kiswahili", "Kenya";
  0x0457 => Konkani_India = 0x16b, "Konkani", "India";
  0x0412 => Korean_Korea = 0x6c, "Korean", "Korea";
  0x0440 => Kyrgyz_Kyrgyzstan = 0x16d, "Kyrgyz", "Kyrgyzstan";
  0x0454 => Lao_LaoPDR = 0x16e, "Lao", "Lao P.D.R.";
  0x0426 => Latvian_Latvia = 0x6f, "Latvian", "Latvia";
  0x0427 => Lithuanian_Lithuania = 0x170, "Lithuanian", "Lithuania";
  0x082E => LowerSorbian_Germany = 0x71, "Lower Sorbian", "Germany";
  0x046E => Luxembourgish_Luxembourg = 0x72, "Luxembourgish", "Luxembourg";
  0x042F => Macedonian_NorthMacedonia = 0x173, "Macedonian", "North Macedonia";
  0x083E => Malay_BruneiDarussalam = 0x74, "Malay", "Brunei Darussalam";
  0x043E => Malay_Malaysia = 0x175, "Malay", "Malaysia";
  0x044C => Malayalam_India = 0x176, "Malayalam", "India";
  0x043A => Maltese_Malta = 0x77, "Maltese", "Malta";
  0x0481 => Maori_NewZealand = 0x78, "Maori", "New Zealand";
  0x047A => Mapudungun_Chile = 0x179, "Mapudungun", "Chile";
  0x044E => Marathi_India = 0x17a, "Marathi", "India";
  0x047C => Mohawk_Mohawk = 0x7b, "Mohawk", "Mohawk";
  0x0450 => Mongolian_Cyrillic_Mongolia = 0x17c, "Mongolian (Cyrillic)", "Mongolia";
  0x0850 => Mongolian_Traditional_PeoplesRepublicOfChina = 0x7d, "Mongolian (Traditional)", "People's Republic of China";
  0x0461 => Nepali_Nepal = 0x7e, "Nepali", "Nepal";
  0x0414 => Norwegian_Bokmal_Norway = 0x17f, "Norwegian (Bokmal)", "Norway";
  0x0814 => Norwegian_Nynorsk_Norway = 0x180, "Norwegian (Nynorsk)", "Norway";
  0x0482 => Occitan_France = 0x81, "Occitan", "France";
  0x0448 => Odia_India = 0x82, "Odia (formerly Oriya)", "India";
  0x0463 => Pashto_Afghanistan = 0x183, "Pashto", "Afghanistan";
  0x0415 => Polish_Poland = 0x84, "Polish", "Poland";
  0x0416 => Portuguese_Brazil = 0x185, "Portuguese", "Brazil";
  0x0816 => Portuguese_Portugal = 0x186, "Portuguese", "Portugal";
  0x0446 => Punjabi_India = 0x87, "Punjabi", "India";
  0x046B => Quechua_Bolivia = 0x88, "Quechua", "Bolivia";
  0x086B => Quechua_Ecuador = 0x189, "Quechua", "Ecuador";
  0x0C6B => Quechua_Peru = 0x18a, "Quechua", "Peru";
  0x0418 => Romanian_Romania = 0x8b, "Romanian", "Romania";
  0x0417 => Romansh_Switzerland = 0x18c, "Romansh", "Switzerland";
  0x0419 => Russian_Russia = 0x8d, "Russian", "Russia";
  0x243B => Sami_Inari_Finland = 0x8e, "Sami (Inari)", "Finland";
  0x103B => Sami_Lule_Norway = 0x18f, "Sami (Lule)", "Norway";
  0x143B => Sami_Lule_Sweden = 0x90, "Sami (Lule)", "Sweden";
  0x0C3B => Sami_Northern_Finland = 0x191, "Sami (Northern)", "Finland";
  0x043B => Sami_Northern_Norway = 0x192, "Sami (Northern)", "Norway";
  0x083B => Sami_Northern_Sweden = 0x93, "Sami (Northern)", "Sweden";
  0x203B => Sami_Skolt_Finland = 0x194, "Sami (Skolt)", "Finland";
  0x183B => Sami_Southern_Norway = 0x95, "Sami (Southern)", "Norway";
  0x1C3B => Sami_Southern_Sweden = 0x96, "Sami (Southern)", "Sweden";
  0x044F => Sanskrit_India = 0x197, "Sanskrit", "India";
  0x1C1A => Serbian_Cyrillic_BosniaAndHerzegovina = 0x198, "Serbian (Cyrillic)", "Bosnia and Herzegovina";
  0x0C1A => Serbian_Cyrillic_Serbia = 0x99, "Serbian (Cyrillic)", "Serbia";
  0x181A => Serbian_Latin_BosniaAndHerzegovina = 0x9a, "Serbian (Latin)", "Bosnia and Herzegovina";
  0x081A => Serbian_Latin_Serbia = 0x19b, "Serbian (Latin)", "Serbia";
  0x046C => SesothoSaLeboa_SouthAfrica = 0x9c, "Sesotho sa Leboa", "South Africa";
  0x0432 => Setswana_SouthAfrica = 0x19d, "Setswana", "South Africa";
  0x045B => Sinhala_SriLanka = 0x19e, "Sinhala", "Sri Lanka";
  0x041B => Slovak_Slovakia = 0x9f, "Slovak", "Slovakia";
  0x0424 => Slovenian_Slovenia = 0xa0, "Slovenian", "Slovenia";
  0x2C0A => Spanish_Argentina = 0x1a1, "Spanish", "Argentina";
  0x400A => Spanish_Bolivia = 0x1a2, "Spanish", "Bolivia";
  0x340A => Spanish_Chile = 0xa3, "Spanish", "Chile";
  0x240A => Spanish_Colombia = 0x1a4, "Spanish", "Colombia";
  0x140A => Spanish_CostaRica = 0xa5, "Spanish", "Costa Rica";
  0x1C0A => Spanish_DominicanRepublic = 0xa6, "Spanish", "Dominican Republic";
  0x300A => Spanish_Ecuador = 0x1a7, "Spanish", "Ecuador";
  0x440A => Spanish_ElSalvador = 0x1a8, "Spanish", "El Salvador";
  0x100A => Spanish_Guatemala = 0xa9, "Spanish", "Guatemala";
  0x480A => Spanish_Honduras = 0xaa, "Spanish", "Honduras";
  0x080A => Spanish_Mexico = 0x1ab, "Spanish", "Mexico";
  0x4C0A => Spanish_Nicaragua = 0xac, "Spanish", "Nicaragua";
  0x180A => Spanish_Panama = 0x1ad, "Spanish", "Panama";
  0x3C0A => Spanish_Paraguay = 0x1ae, "Spanish", "Paraguay";
  0x280A => Spanish_Peru = 0xaf, "Spanish", "Peru";
  0x500A => Spanish_PuertoRico = 0x1b0, "Spanish", "Puerto Rico";
  0x0C0A => Spanish_ModernSort_Spain = 0xb1, "Spanish (Modern Sort)", "Spain";
  0x040A => Spanish_TraditionalSort_Spain = 0xb2, "Spanish (Traditional Sort)", "Spain";
  0x540A => Spanish_UnitedStates = 0x1b3, "Spanish", "United States";
  0x380A => Spanish_Uruguay = 0xb4, "Spanish", "Uruguay";
  0x200A => Spanish_Venezuela = 0x1b5, "Spanish", "Venezuela";
  0x081D => Swedish_Finland = 0x1b6, "Swedish", "Finland";
  0x041D => Swedish_Sweden = 0xb7, "Swedish", "Sweden";
  0x045A => Syriac_Syria = 0xb8, "Syriac", "Syria";
  0x0428 => Tajik_Cyrillic_Tajikistan = 0x1b9, "Tajik (Cyrillic)", "Tajikistan";
  0x085F => Tamazight_Latin_Algeria = 0x1ba, "Tamazight (Latin)", "Algeria";
  0x0449 => Tamil_India = 0xbb, "Tamil", "India";
  0x0444 => Tatar_Russia = 0x1bc, "Tatar", "Russia";
  0x044A => Telugu_India = 0xbd, "Telugu", "India";
  0x041E => Thai_Thailand = 0xbe, "Thai", "Thailand";
  0x0451 => Tibetan_PRC = 0x1bf, "Tibetan", "PRC";
  0x041F => Turkish_Turkey = 0xc0, "Turkish", "Turkey";
  0x0442 => Turkmen_Turkmenistan = 0x1c1, "Turkmen", "Turkmenistan";
  0x0480 => Uighur_PRC = 0x1c2, "Uighur", "PRC";
  0x0422 => Ukrainian_Ukraine = 0xc3, "Ukrainian", "Ukraine";
  0x042E => UpperSorbian_Germany = 0x1c4, "Upper Sorbian", "Germany";
  0x0420 => Urdu_IslamicRepublicOfPakistan = 0xc5, "Urdu", "Islamic Republic of Pakistan";
  0x0843 => Uzbek_Cyrillic_Uzbekistan = 0xc6, "Uzbek (Cyrillic)", "Uzbekistan";
  0x0443 => Uzbek_Latin_Uzbekistan = 0x1c7, "Uzbek (Latin)", "Uzbekistan";
  0x042A => Vietnamese_Vietnam = 0x1c8, "Vietnamese", "Vietnam";
  0x0452 => Welsh_UnitedKingdom = 0xc9, "Welsh", "United Kingdom";
  0x0488 => Wolof_Senegal = 0xca, "Wolof", "Senegal";
  0x0485 => Yakut_Russia = 0x1cb, "Yakut", "Russia";
  0x0478 => Yi_PRC = 0xcc, "Yi", "PRC";
  0x046A => Yoruba_Nigeria = 0x1cd, "Yoruba", "Nigeria";
}

impl Language {
  pub fn primary_language(&self) -> Result<&'static str, Never> {
    let Ok(names) = self.names();

    Ok(names.primary)
  }

  pub fn region(&self) -> Result<&'static str, Never> {
    let Ok(names) = self.names();

    Ok(names.region)
  }
}

impl core::fmt::Display for Language {
  fn fmt(&self, to: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
    let Ok(primary) = self.primary_language();
    let Ok(region) = self.region();

    write!(to, "{primary} ({region})")
  }
}

#[cfg(test)]
mod tests {
  use super::Language;

  #[test]
  fn windows_identifiers_distinguish_regions_and_unknown_languages() {
    let Ok(us) = Language::windows_language(0x0409);
    let Ok(uk) = Language::windows_language(0x0809);
    let Ok(unknown) = Language::windows_language(0xffff);

    assert_eq!(us.primary_language(), Ok("English"));
    assert_eq!(uk.primary_language(), us.primary_language());
    assert_eq!(us.region(), Ok("United States"));
    assert_eq!(uk.region(), Ok("United Kingdom"));
    assert_eq!(unknown, Language::Unknown);
    assert_eq!(unknown.region(), Ok("Unknown"));
  }
}
