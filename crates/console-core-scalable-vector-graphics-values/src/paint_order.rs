#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PaintOrderKind {
  Fill,
  Stroke,
  Markers,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[cfg_attr(
  dylint_lib = "explicit065_checked_constructors",
  expect(
    explicit065_checked_constructors,
    reason = "paint orders are represented by typed paint kinds and the default is the SVG normal paint order"
  )
)]
pub struct PaintOrder {
  pub order: [PaintOrderKind; 3],
}

impl Default for PaintOrder {
  #[inline]
  fn default() -> Self {
    Self {
      order: [
        PaintOrderKind::Fill,
        PaintOrderKind::Stroke,
        PaintOrderKind::Markers,
      ],
    }
  }
}

impl From<[PaintOrderKind; 3]> for PaintOrder {
  #[inline]
  fn from(order: [PaintOrderKind; 3]) -> Self {
    Self { order }
  }
}

impl core::str::FromStr for PaintOrder {
  type Err = ();

  #[doc = "The unused suffix stays in normal order. A duplicate, fourth word or invalid kind resets the entire order."]
  fn from_str(text: &str) -> Result<Self, Self::Err> {
    let mut result = Self::default();
    let mut words = text.split([' ', '\t', '\n', '\r']);
    let parsed = words.try_fold(result.order.as_mut_slice(), select);

    Ok(match parsed {
      Ok(_) => result,
      Err(InvalidOrder) => Self::default(),
    })
  }
}

impl PaintOrderKind {
  fn keyword(self) -> Result<&'static str, console_core_never::Never> {
    Ok(match self {
      Self::Fill => "fill",
      Self::Stroke => "stroke",
      Self::Markers => "markers",
    })
  }
}

struct InvalidOrder;

fn select<'a>(
  remaining: &'a mut [PaintOrderKind],
  word: &str,
) -> Result<&'a mut [PaintOrderKind], InvalidOrder> {
  match word {
    "" => return Ok(remaining),
    _ => {}
  }

  match remaining.iter().position(|kind| {
    let Ok(name) = kind.keyword();
    name == word
  }) {
    Some(position) => {
      let prefix = remaining.get_mut(..=position).ok_or(InvalidOrder)?;
      prefix.rotate_right(1);
      remaining.get_mut(1..).ok_or(InvalidOrder)
    }
    None => Err(InvalidOrder),
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use core::str::FromStr;

  #[test]
  fn every_pair_keeps_its_order_and_only_accepts_the_missing_kind() {
    use PaintOrderKind::{Fill, Markers, Stroke};

    for (prefix, missing, order) in [
      ("stroke fill", "markers", [Stroke, Fill, Markers]),
      ("stroke markers", "fill", [Stroke, Markers, Fill]),
      ("fill markers", "stroke", [Fill, Markers, Stroke]),
      ("fill stroke", "markers", [Fill, Stroke, Markers]),
      ("markers stroke", "fill", [Markers, Stroke, Fill]),
      ("markers fill", "stroke", [Markers, Fill, Stroke]),
    ] {
      let expected = PaintOrder::from(order);
      assert_eq!(PaintOrder::from_str(prefix), Ok(expected));

      for word in ["stroke", "fill", "markers", "normal", "unknown"] {
        let full = alloc::format!("{prefix} {word}");
        let valid = match word.cmp(missing) {
          core::cmp::Ordering::Equal => expected,
          core::cmp::Ordering::Less | core::cmp::Ordering::Greater => PaintOrder::default(),
        };
        assert_eq!(PaintOrder::from_str(&full), Ok(valid));
        let extra = alloc::format!("{full} stroke");
        assert_eq!(PaintOrder::from_str(&extra), Ok(PaintOrder::default()));
      }
    }
  }

  #[test]
  fn parse_1() {
    assert_eq!(PaintOrder::from_str("normal"), Ok(PaintOrder::default()));
  }

  #[test]
  fn parse_2() {
    assert_eq!(PaintOrder::from_str("qwe"), Ok(PaintOrder::default()));
  }

  #[test]
  fn parse_3() {
    assert_eq!(PaintOrder::from_str(""), Ok(PaintOrder::default()));
  }

  #[test]
  fn parse_4() {
    assert_eq!(
      PaintOrder::from_str("stroke qwe"),
      Ok(PaintOrder::default())
    );
  }

  #[test]
  fn parse_5() {
    assert_eq!(
      PaintOrder::from_str("stroke stroke"),
      Ok(PaintOrder::default())
    );
  }

  #[test]
  fn parse_6() {
    assert_eq!(
      PaintOrder::from_str("stroke"),
      Ok(PaintOrder::from([
        PaintOrderKind::Stroke,
        PaintOrderKind::Fill,
        PaintOrderKind::Markers
      ]))
    );
  }

  #[test]
  fn parse_7() {
    assert_eq!(
      PaintOrder::from_str("stroke markers"),
      Ok(PaintOrder::from([
        PaintOrderKind::Stroke,
        PaintOrderKind::Markers,
        PaintOrderKind::Fill
      ]))
    );
  }

  #[test]
  fn parse_8() {
    assert_eq!(
      PaintOrder::from_str("stroke markers fill"),
      Ok(PaintOrder::from([
        PaintOrderKind::Stroke,
        PaintOrderKind::Markers,
        PaintOrderKind::Fill
      ]))
    );
  }

  #[test]
  fn parse_9() {
    assert_eq!(
      PaintOrder::from_str("markers"),
      Ok(PaintOrder::from([
        PaintOrderKind::Markers,
        PaintOrderKind::Fill,
        PaintOrderKind::Stroke
      ]))
    );
  }

  #[test]
  fn parse_10() {
    assert_eq!(
      PaintOrder::from_str("  stroke\n"),
      Ok(PaintOrder::from([
        PaintOrderKind::Stroke,
        PaintOrderKind::Fill,
        PaintOrderKind::Markers
      ]))
    );
  }

  #[test]
  fn parse_11() {
    assert_eq!(
      PaintOrder::from_str("stroke stroke stroke stroke"),
      Ok(PaintOrder::default())
    );
  }
}
