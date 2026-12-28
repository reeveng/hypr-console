use crate::Error;
use crate::stream::Stream;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::fmt::Display;

pub fn parse_font_families(text: &str) -> Result<Vec<FontFamily>, Error> {
  let mut s = Stream::from(text);
  let font_families = s.parse_font_families()?;

  let Ok(()) = s.skip_spaces();
  let Ok(at_end) = s.at_end();

  match at_end {
    crate::End::Pending => {
      let Ok(calc_char_pos) = s.calc_char_pos();
      return Err(Error::UnexpectedData(calc_char_pos));
    }
    crate::End::Reached => {}
  }

  Ok(font_families)
}

#[derive(Clone, PartialEq, Eq, Debug, Hash)]
pub enum FontFamily {
  Serif,

  SansSerif,

  Cursive,

  Fantasy,

  Monospace,

  Named(String),
}

impl Display for FontFamily {
  fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
    let str = match self {
      Self::Monospace => "monospace".to_string(),
      Self::Serif => "serif".to_string(),
      Self::SansSerif => "sans-serif".to_string(),
      Self::Cursive => "cursive".to_string(),
      Self::Fantasy => "fantasy".to_string(),
      Self::Named(s) => format!("\"{s}\""),
    };
    write!(f, "{str}")
  }
}

impl Stream<'_> {
  pub fn parse_font_families(&mut self) -> Result<Vec<FontFamily>, Error> {
    let mut families = Vec::new();
    let Ok(remaining) = self.remaining();

    for _ in 0..remaining {
      let Ok(end) = self.at_end();

      match end {
        crate::End::Reached => break,
        crate::End::Pending => {}
      }

      let Ok(()) = self.skip_spaces();
      self.parse_family(&mut families)?;

      match self.curr_byte() {
        Ok(b',') => {
          let Ok(()) = self.advance(1);
        }
        Ok(_) => break,
        Err(_the_last_family_ended_at_eof) => break,
      }
    }

    Ok(families)
  }

  fn parse_family(&mut self, families: &mut Vec<FontFamily>) -> Result<(), Error> {
    let family = self.parse_font_family()?;

    match &family {
      FontFamily::Named(name) => match name.as_str() {
        "" => {}
        _ => families.push(family),
      },
      FontFamily::Monospace
      | FontFamily::Serif
      | FontFamily::SansSerif
      | FontFamily::Cursive
      | FontFamily::Fantasy => families.push(family),
    }

    Ok(())
  }

  fn parse_font_family(&mut self) -> Result<FontFamily, Error> {
    let first = self.curr_byte()?;

    match first {
      b'\'' | b'"' => {
        let name = self.parse_quoted_string()?;

        Ok(FontFamily::Named(name.to_string()))
      }
      _ => self.parse_unquoted_family(),
    }
  }

  fn parse_unquoted_family(&mut self) -> Result<FontFamily, Error> {
    let mut parts = Vec::new();
    let Ok(remaining) = self.remaining();

    for _ in 0..remaining {
      match self.curr_byte() {
        Ok(b',') => break,
        Err(_the_name_ended_at_eof) => break,
        Ok(_) => {}
      }

      let part = self.parse_ident()?;
      parts.push(part);
      let Ok(()) = self.skip_spaces();
    }

    let name = parts.join(" ");

    Ok(match name.as_str() {
      "serif" => FontFamily::Serif,
      "sans-serif" => FontFamily::SansSerif,
      "cursive" => FontFamily::Cursive,
      "fantasy" => FontFamily::Fantasy,
      "monospace" => FontFamily::Monospace,
      _ => FontFamily::Named(name),
    })
  }
}

#[derive(Clone, PartialEq, Eq, Debug, Hash)]
pub struct FontShorthand<'a> {
  pub font_style: Option<&'a str>,

  pub font_variant: Option<&'a str>,

  pub font_weight: Option<&'a str>,

  pub font_stretch: Option<&'a str>,

  pub font_size: &'a str,

  pub font_family: &'a str,
}

impl<'a> FontShorthand<'a> {
  #[expect(
    clippy::should_implement_trait,
    reason = "the value parsed borrows from the text it was parsed from, which FromStr has no lifetime to say"
  )]
  pub fn from_str(text: &'a str) -> Result<Self, Error> {
    let mut stream = Stream::from(text);
    let Ok(()) = stream.skip_spaces();

    let Ok(mut prev_pos) = stream.pos();

    let mut font_style = None;
    let mut font_variant = None;
    let mut font_weight = None;
    let mut font_stretch = None;

    for _ in 0..4 {
      let Ok(ident) = stream.consume_ascii_ident();

      match ident {
        "normal" => {}
        "small-caps" => font_variant = Some(ident),
        "italic" | "oblique" => font_style = Some(ident),
        "bold" | "bolder" | "lighter" | "100" | "200" | "300" | "400" | "500" | "600" | "700"
        | "800" | "900" => font_weight = Some(ident),
        "ultra-condensed" | "extra-condensed" | "condensed" | "semi-condensed"
        | "semi-expanded" | "expanded" | "extra-expanded" | "ultra-expanded" => {
          font_stretch = Some(ident);
        }
        _ => {
          stream = Stream::from(text);
          let Ok(()) = stream.advance(prev_pos);
          break;
        }
      }

      let Ok(()) = stream.skip_spaces();
      let Ok(pos) = stream.pos();
      prev_pos = pos;
    }

    let Ok(pos) = stream.pos();
    prev_pos = pos;
    let curr_byte = stream.curr_byte()?;

    Self::from_curr_byte(&mut stream, prev_pos, curr_byte)?;

    let Ok(font_size) = stream.slice_back(prev_pos);
    let Ok(()) = stream.skip_spaces();

    let stream_curr_byte = stream.curr_byte()?;

    Self::from_at_end(&mut stream, stream_curr_byte)?;

    let Ok(font_family) = stream.slice_tail();

    Ok(Self {
      font_style,
      font_variant,
      font_weight,
      font_stretch,
      font_size,
      font_family,
    })
  }

  fn from_curr_byte(stream: &mut Stream<'_>, prev_pos: u64, curr_byte: u8) -> Result<(), Error> {
    match curr_byte {
      b'0'..=b'9' => {
        let _ = stream.parse_length()?;
      }
      _ => {
        let Ok(size) = stream.consume_ascii_ident();

        (!(!matches!(
          size,
          "xx-small"
            | "x-small"
            | "small"
            | "medium"
            | "large"
            | "x-large"
            | "xx-large"
            | "larger"
            | "smaller"
        )))
        .then_some(())
        .ok_or(Error::UnexpectedData(prev_pos))?;
      }
    }

    Ok(())
  }

  fn from_at_end(stream: &mut Stream<'_>, stream_curr_byte: u8) -> Result<(), Error> {
    match stream_curr_byte {
      b'/' => {
        let Ok(()) = stream.advance(1);
        let Ok(()) = stream.skip_spaces();
        let _ = stream.parse_length()?;
        let Ok(()) = stream.skip_spaces();
      }
      _ => {}
    }

    let Ok(at_end) = stream.at_end();

    match at_end {
      crate::End::Reached => {
        return Err(Error::UnexpectedEndOfStream);
      }
      crate::End::Pending => {}
    }

    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use alloc::vec;

  const SERIF: FontFamily = FontFamily::Serif;
  const SANS_SERIF: FontFamily = FontFamily::SansSerif;
  const FANTASY: FontFamily = FontFamily::Fantasy;
  const MONOSPACE: FontFamily = FontFamily::Monospace;
  const CURSIVE: FontFamily = FontFamily::Cursive;

  parse_case!(
    font_family_1,
    parse_font_families("Times New Roman"),
    Ok(vec![FontFamily::Named("Times New Roman".to_string())])
  );
  parse_case!(font_family_2, parse_font_families("serif"), Ok(vec![SERIF]));
  parse_case!(
    font_family_3,
    parse_font_families("sans-serif"),
    Ok(vec![SANS_SERIF])
  );
  parse_case!(
    font_family_4,
    parse_font_families("cursive"),
    Ok(vec![CURSIVE])
  );
  parse_case!(
    font_family_5,
    parse_font_families("fantasy"),
    Ok(vec![FANTASY])
  );
  parse_case!(
    font_family_6,
    parse_font_families("monospace"),
    Ok(vec![MONOSPACE])
  );
  parse_case!(
    font_family_7,
    parse_font_families("'Times New Roman'"),
    Ok(vec![FontFamily::Named("Times New Roman".to_string())])
  );
  parse_case!(
    font_family_8,
    parse_font_families("'Times New Roman', sans-serif"),
    Ok(vec![
      FontFamily::Named("Times New Roman".to_string()),
      SANS_SERIF
    ])
  );
  parse_case!(
    font_family_9,
    parse_font_families("'Times New Roman', sans-serif"),
    Ok(vec![
      FontFamily::Named("Times New Roman".to_string()),
      SANS_SERIF
    ])
  );
  parse_case!(
    font_family_10,
    parse_font_families("Arial, sans-serif, 'fantasy'"),
    Ok(vec![
      FontFamily::Named("Arial".to_string()),
      SANS_SERIF,
      FontFamily::Named("fantasy".to_string())
    ])
  );
  parse_case!(
    font_family_11,
    parse_font_families("    Arial  , monospace  , 'fantasy'"),
    Ok(vec![
      FontFamily::Named("Arial".to_string()),
      MONOSPACE,
      FontFamily::Named("fantasy".to_string())
    ])
  );
  parse_case!(
    font_family_12,
    parse_font_families("Times    New Roman"),
    Ok(vec![FontFamily::Named("Times New Roman".to_string())])
  );
  parse_case!(
    font_family_13,
    parse_font_families("\"Times New Roman\", sans-serif, sans-serif, \"Arial\""),
    Ok(vec![
      FontFamily::Named("Times New Roman".to_string()),
      SANS_SERIF,
      SANS_SERIF,
      FontFamily::Named("Arial".to_string())
    ])
  );
  parse_case!(
    font_family_14,
    parse_font_families("Times New Roman,,,Arial"),
    Ok(vec![
      FontFamily::Named("Times New Roman".to_string()),
      FontFamily::Named("Arial".to_string())
    ])
  );
  parse_case!(
    font_family_15,
    parse_font_families("简体中文,sans-serif  , ,\"日本語フォント\",Arial"),
    Ok(vec![
      FontFamily::Named("简体中文".to_string()),
      SANS_SERIF,
      FontFamily::Named("日本語フォント".to_string()),
      FontFamily::Named("Arial".to_string())
    ])
  );

  parse_case!(font_family_16, parse_font_families(""), Ok(vec![]));

  parse_case!(
    font_family_err_1,
    parse_font_families("Red/Black, sans-serif").map_err(|fault| fault.to_string()),
    Err("invalid ident".to_string())
  );
  parse_case!(
    font_family_err_2,
    parse_font_families("\"Lucida\" Grande, sans-serif").map_err(|fault| fault.to_string()),
    Err("unexpected data at position 10".to_string())
  );
  parse_case!(
    font_family_err_3,
    parse_font_families("Ahem!, sans-serif").map_err(|fault| fault.to_string()),
    Err("invalid ident".to_string())
  );
  parse_case!(
    font_family_err_4,
    parse_font_families("test@foo, sans-serif").map_err(|fault| fault.to_string()),
    Err("invalid ident".to_string())
  );
  parse_case!(
    font_family_err_5,
    parse_font_families("#POUND, sans-serif").map_err(|fault| fault.to_string()),
    Err("invalid ident".to_string())
  );
  parse_case!(
    font_family_err_6,
    parse_font_families("Hawaii 5-0, sans-serif").map_err(|fault| fault.to_string()),
    Err("invalid ident".to_string())
  );

  parse_case!(
    font_shorthand_1,
    FontShorthand::from_str("12pt/14pt sans-serif"),
    Ok(FontShorthand {
      font_style: None,
      font_variant: None,
      font_weight: None,
      font_stretch: None,
      font_size: "12pt",
      font_family: "sans-serif"
    })
  );
  parse_case!(
    font_shorthand_2,
    FontShorthand::from_str("80% sans-serif"),
    Ok(FontShorthand {
      font_style: None,
      font_variant: None,
      font_weight: None,
      font_stretch: None,
      font_size: "80%",
      font_family: "sans-serif"
    })
  );
  parse_case!(
    font_shorthand_3,
    FontShorthand::from_str("bold italic large Palatino, serif"),
    Ok(FontShorthand {
      font_style: Some("italic"),
      font_variant: None,
      font_weight: Some("bold"),
      font_stretch: None,
      font_size: "large",
      font_family: "Palatino, serif"
    })
  );
  parse_case!(
    font_shorthand_4,
    FontShorthand::from_str("x-large/110% \"new century schoolbook\", serif"),
    Ok(FontShorthand {
      font_style: None,
      font_variant: None,
      font_weight: None,
      font_stretch: None,
      font_size: "x-large",
      font_family: "\"new century schoolbook\", serif"
    })
  );
  parse_case!(
    font_shorthand_5,
    FontShorthand::from_str("normal small-caps 120%/120% fantasy"),
    Ok(FontShorthand {
      font_style: None,
      font_variant: Some("small-caps"),
      font_weight: None,
      font_stretch: None,
      font_size: "120%",
      font_family: "fantasy"
    })
  );
  parse_case!(
    font_shorthand_6,
    FontShorthand::from_str("condensed oblique 12pt \"Helvetica Neue\", serif"),
    Ok(FontShorthand {
      font_style: Some("oblique"),
      font_variant: None,
      font_weight: None,
      font_stretch: Some("condensed"),
      font_size: "12pt",
      font_family: "\"Helvetica Neue\", serif"
    })
  );
  parse_case!(
    font_shorthand_7,
    FontShorthand::from_str("italic 500 2em sans-serif, 'Noto Sans'"),
    Ok(FontShorthand {
      font_style: Some("italic"),
      font_variant: None,
      font_weight: Some("500"),
      font_stretch: None,
      font_size: "2em",
      font_family: "sans-serif, 'Noto Sans'"
    })
  );
  parse_case!(
    font_shorthand_8,
    FontShorthand::from_str("xx-large 'Noto Sans'"),
    Ok(FontShorthand {
      font_style: None,
      font_variant: None,
      font_weight: None,
      font_stretch: None,
      font_size: "xx-large",
      font_family: "'Noto Sans'"
    })
  );
  parse_case!(
    font_shorthand_9,
    FontShorthand::from_str("small-caps normal normal italic xx-small Times"),
    Ok(FontShorthand {
      font_style: Some("italic"),
      font_variant: Some("small-caps"),
      font_weight: None,
      font_stretch: None,
      font_size: "xx-small",
      font_family: "Times"
    })
  );

  parse_case!(
    font_shorthand_err_1,
    FontShorthand::from_str(""),
    Err(Error::UnexpectedEndOfStream)
  );
  parse_case!(
    font_shorthand_err_2,
    FontShorthand::from_str("Noto Sans"),
    Err(Error::UnexpectedData(0))
  );
  parse_case!(
    font_shorthand_err_3,
    FontShorthand::from_str("12pt  "),
    Err(Error::UnexpectedEndOfStream)
  );
  parse_case!(
    font_shorthand_err_4,
    FontShorthand::from_str("something 12pt 'Noto Sans'"),
    Err(Error::UnexpectedData(0))
  );
  parse_case!(
    font_shorthand_err_5,
    FontShorthand::from_str("'Noto Sans' 13pt"),
    Err(Error::UnexpectedData(0))
  );
  parse_case!(
    font_shorthand_err_6,
    FontShorthand::from_str("small-caps normal normal normal italic xx-large Times"),
    Err(Error::UnexpectedData(32))
  );
}
