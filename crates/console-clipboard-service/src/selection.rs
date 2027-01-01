//! Wire formats and payloads shared by selection transfers and history.

use console_clipboard_client::MAX_TEXT_BYTES;
use console_core_content_types::MimeType;
use console_core_bytes::Bytes;
use console_core_never::Never;
use console_core_number_conversion::fitted;

const MAX_IMAGE_BYTES: u32 = 8 * 1024 * 1024;

pub const OWN_OFFER: &str = "application/x-console-clipboard-history";
pub static PNG: MimeType = MimeType::PNG;
const TEXT_TYPES: &[&str] = &["text/plain;charset=utf-8", "UTF8_STRING", "text/plain"];
static IMAGE_TYPES: [MimeType; 5] = [
  MimeType::PNG,
  MimeType::JPEG,
  MimeType::WEBP,
  MimeType::GIF,
  MimeType::BMP,
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Format {
  Text,
  Image(&'static MimeType),
}

impl Format {
  pub fn limit(self) -> Result<u32, Never> {
    Ok(match self {
      Self::Text => MAX_TEXT_BYTES,
      Self::Image(_) => MAX_IMAGE_BYTES,
    })
  }

  pub fn offered(self) -> Result<Vec<&'static str>, Never> {
    Ok(match self {
      Self::Text => TEXT_TYPES.to_vec(),
      Self::Image(mime) => vec![mime.as_ref()],
    })
  }
}

pub fn format(offered: &[String]) -> Result<Option<(Format, &str)>, Never> {
  let private = offered.iter().find(|mime| {
    [
      OWN_OFFER,
      "x-kde-passwordManagerHint",
      "application/x-kde-passwordManagerHint",
    ]
    .into_iter()
    .any(|candidate| mime.eq_ignore_ascii_case(candidate))
  });

  match private {
    Some(_private_offer) => return Ok(None),
    None => {}
  }

  let matching = |name: &str| offered.iter().find(|mime| mime.eq_ignore_ascii_case(name));

  Ok(
    TEXT_TYPES
      .iter()
      .find_map(|name| matching(name).map(|mime| (Format::Text, mime.as_str())))
      .or_else(|| {
        IMAGE_TYPES.iter().find_map(|image| {
          matching(image.as_ref()).map(|wire| (Format::Image(image), wire.as_str()))
        })
      }),
  )
}

#[derive(Clone, PartialEq, Eq)]
pub struct Contents {
  pub format: Format,
  pub bytes: Bytes,
}

impl Contents {
  pub fn length(&self) -> Result<u32, Never> {
    fitted(self.bytes.len())
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn an_image_offer_keeps_its_wire_spelling_and_has_a_typed_format() {
    let offered = [String::from("Image/JPEG")];

    assert_eq!(
      format(&offered),
      Ok(Some((Format::Image(&MimeType::JPEG), "Image/JPEG")))
    );
    assert_eq!(
      format(&[String::from("UTF8_STRING")]),
      Ok(Some((Format::Text, "UTF8_STRING")))
    );
  }

  #[test]
  fn password_and_own_offers_are_ignored_before_receiving_any_data() {
    let mut offered = vec!["text/plain".to_string()];
    let Ok(ordinary) = format(&offered);
    assert_eq!(ordinary, Some((Format::Text, "text/plain")));

    for mime in [
      "x-kde-passwordManagerHint",
      "application/x-kde-passwordManagerHint",
      OWN_OFFER,
    ] {
      offered.push(mime.to_string());
      let Ok(ignored) = format(&offered);
      assert_eq!(ignored, None);
      offered.pop();
    }
  }
}
