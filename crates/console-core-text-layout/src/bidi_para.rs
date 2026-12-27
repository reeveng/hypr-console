use alloc::vec::Vec;
use console_core_arithmetic::WithinLimitsAdd;
use console_core_text_direction::{BidiClass, BidiInfo, ParagraphInfo, bidi_class};

#[derive(Debug)]
pub struct BidiParagraphs<'text> {
  text: &'text str,
  info: alloc::vec::IntoIter<ParagraphInfo>,
}

enum ParagraphAnalysis {
  Ascii,
  Unicode,
}

impl From<bool> for ParagraphAnalysis {
  fn from(ascii: bool) -> Self {
    match ascii {
      true => Self::Ascii,
      false => Self::Unicode,
    }
  }
}

impl<'text> BidiParagraphs<'text> {
  pub fn new(text: &'text str) -> Result<Self, console_core_never::Never> {
    let simple = text.bytes().all(|byte| {
      byte.is_ascii() && (!byte.is_ascii_control() || matches!(byte, b'\n' | b'\r' | b'\t'))
    });

    let paragraphs = match ParagraphAnalysis::from(simple) {
      ParagraphAnalysis::Ascii => {
        let Ok(paragraphs) = ascii_paragraphs(text);
        paragraphs
      }
      ParagraphAnalysis::Unicode => {
        let Ok(info) = BidiInfo::new(text, None);
        let Ok(paragraphs) = info.into_paragraphs();
        paragraphs
      }
    };

    Ok(Self {
      text,
      info: paragraphs.into_iter(),
    })
  }
}

fn ascii_paragraphs(text: &str) -> Result<Vec<ParagraphInfo>, console_core_never::Never> {
  let mut paragraphs = Vec::new();
  let mut start = 0;

  for (position, _) in text.match_indices('\n') {
    let Ok(end) = console_core_number_conversion::fitted::<_, u32>(position);
    paragraphs.push(ParagraphInfo {
      range: start..end,
      level: console_core_text_direction::Level::LEFT_TO_RIGHT,
    });
    start = end.within_limits_add(1);
  }

  let Ok(length) = console_core_number_conversion::fitted::<_, u32>(text.len());

  match ::core::cmp::PartialOrd::partial_cmp(&(start), &(length)) {
    Some(::core::cmp::Ordering::Less) => paragraphs.push(ParagraphInfo {
      range: start..length,
      level: console_core_text_direction::Level::LEFT_TO_RIGHT,
    }),
    Some(::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater) | None => {}
  }

  Ok(paragraphs)
}

impl<'text> Iterator for BidiParagraphs<'text> {
  type Item = &'text str;

  fn next(&mut self) -> Option<Self::Item> {
    let para = self.info.next()?;
    let Ok(indices) = console_core_number_conversion::indices(para.range);
    let paragraph = self.text.get(indices)?;

    let mut char_indices = paragraph.char_indices();
    char_indices
      .next_back()
      .and_then(|(i, c)| (bidi_class(c) == Ok(BidiClass::B)).then_some(i))
      .map_or(Some(paragraph), |i| {
        Some(match (paragraph).get(0..i) {
          Some(value) => value,
          None => return None,
        })
      })
  }
}
