use console_core_arithmetic::WithinLimitsAdd;
use core::ops::Range;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum LineEnding {
  #[default]
  Lf,

  CrLf,

  Cr,

  LfCr,

  None,
}

impl LineEnding {
  pub const fn as_str(&self) -> Result<&'static str, console_core_never::Never> {
    {
      Ok(match self {
        Self::Lf => "\n",
        Self::CrLf => "\r\n",
        Self::Cr => "\r",
        Self::LfCr => "\n\r",
        Self::None => "",
      })
    }
  }
}

#[derive(Debug)]
pub struct LineIter<'a> {
  string: &'a str,
  start: u32,
  end: u32,
}

impl<'a> LineIter<'a> {
  pub fn new(string: &'a str) -> Result<Self, console_core_never::Never> {
    {
      Ok(Self {
        string,
        start: 0,
        end: (match console_core_number_conversion::fitted::<_, u32>(string.len()) {
          Ok(value) => value,
        }),
      })
    }
  }
}

impl Iterator for LineIter<'_> {
  type Item = (Range<u32>, LineEnding);

  fn next(&mut self) -> Option<Self::Item> {
    let start = self.start;
    let Ok(first) = console_core_number_conversion::index(start);
    let Ok(last) = console_core_number_conversion::index(self.end);
    let remaining = self.string.get(first..last)?;

    match remaining.find(['\r', '\n']) {
      Some(found) => {
        let Ok(offset) = console_core_number_conversion::fitted::<_, u32>(found);
        let Ok(item) = line_at_break(self, offset);

        item
      }
      None => {
        let Ok(answer) = finish_unterminated_line(self, start);

        answer
      }
    }
  }
}

fn finish_unterminated_line(
  iter: &mut LineIter<'_>,
  start: u32,
) -> Result<Option<(Range<u32>, LineEnding)>, console_core_never::Never> {
  Ok(
    match ::core::cmp::PartialOrd::partial_cmp(&(start), &(iter.end)) {
      Some(::core::cmp::Ordering::Less) => {
        iter.start = iter.end;
        Some((start..iter.end, LineEnding::None))
      }
      Some(::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater) | None => None,
    },
  )
}

fn line_at_break(
  iter: &mut LineIter<'_>,
  offset: u32,
) -> Result<Option<(Range<u32>, LineEnding)>, console_core_never::Never> {
  let start = iter.start;
  let end = start.within_limits_add(offset);
  iter.start = end;
  let Ok(end_index) = console_core_number_conversion::index(end);

  match iter.string.get(end_index..) {
    Some(after) => {
      let Ok((ending, length)) = ending_at(after);
      iter.start = end.within_limits_add(length);

      Ok(Some((start..end, ending)))
    }
    None => Ok(None),
  }
}

fn ending_at(after: &str) -> Result<(LineEnding, u32), console_core_never::Never> {
  Ok(match after.as_bytes() {
    [b'\r', b'\n', ..] => (LineEnding::CrLf, 2),
    [b'\n', b'\r', ..] => (LineEnding::LfCr, 2),
    [b'\n', ..] => (LineEnding::Lf, 1),
    [b'\r', ..] | [..] => {
      let Ok(ending) = ending_at_rest(after);

      ending
    }
  })
}

fn ending_at_rest(after: &str) -> Result<(LineEnding, u32), console_core_never::Never> {
  Ok(match after.as_bytes() {
    [b'\r', b'\n', ..] => (LineEnding::CrLf, 2),
    [b'\n', b'\r', ..] => (LineEnding::LfCr, 2),
    [b'\n', ..] => (LineEnding::Lf, 1),
    [b'\r', ..] => (LineEnding::Cr, 1),
    [..] => (LineEnding::None, 0),
  })
}

#[test]
fn test_line_iter() {
  let string = "LF\nCRLF\r\nCR\rLFCR\n\rNONE";
  let Ok(mut iter) = LineIter::new(string);
  assert_eq!(iter.next(), Some((0..2, LineEnding::Lf)));
  assert_eq!(iter.next(), Some((3..7, LineEnding::CrLf)));
  assert_eq!(iter.next(), Some((9..11, LineEnding::Cr)));
  assert_eq!(iter.next(), Some((12..16, LineEnding::LfCr)));
  assert_eq!(iter.next(), Some((18..22, LineEnding::None)));
}
