//! What has to be on the machine before a claimed type will actually open.
//!
//! The manifest describes what is installed. It does not describe what is
//! *needed*, and the difference is where this desktop has been bitten twice.
//! `desktop.conf` names `kew`, so an apply installs the packaged kew -- and the
//! music panel wants two answers only our fork gives, which nothing in the
//! manifest can say. A fresh machine comes up with next and previous dead and
//! no card explaining why.
//!
//! This panel had the same exposure and it was found before it shipped. Seven
//! image types are claimed, and on the machine this was written on all seven
//! decode -- so every test passed and a picture opened. But `gtk4` pulls
//! `gdk-pixbuf2`, which pulls `glycin`, and `libheif` is an **optional**
//! dependency of glycin. It is on this laptop because something else wanted
//! it. On a device rebuilt from the manifest alone it is not there, the
//! `glycin-heif` loader has nothing to load, and an `.avif` or a `.heic` --
//! which is what a phone camera writes -- opens a panel that cannot decode it.
//!
//! The one shape of fault worth naming: it is invisible on the machine that
//! develops this, by construction. A developer's machine has everything.
//!
//! # So the table is written down and crossed
//!
//! Every type this panel claims says which package decodes it, and a test
//! crosses that both ways against `desktop.conf`. A type claimed with no
//! decoder named is a file that will not open; a decoder named that the
//! manifest does not install is a package on the device by luck, which is the
//! same thing one apply later.
//!
//! It is a written-down table rather than a reading of the machine for the
//! reason `console_application_settings::defaults::KINDS` is: what a machine happens to
//! have says nothing about what a rebuilt one will have, and the rebuilt one
//! is the machine this file is about.
//!
//! # Why ffmpeg, and what it replaced
//!
//! It was glycin, which was not chosen so much as inherited: every picture on
//! this desktop went through gdk-pixbuf -- the row squares, the thumbnails, the
//! sleeve on the now-playing card -- and gdk-pixbuf now decodes through glycin,
//! in a sandbox, with libheif beside it for what a phone camera writes.
//!
//! The toolkit went, and the sandbox and the loader framework were the
//! toolkit's. What replaced them is what was already here for films: ffmpeg
//! reads every one of these types, scales while it reads, and writes out the
//! run of RGBA a surface puts in a buffer -- so one package decodes the whole
//! list, `console-media-pictures` is the one place that calls it, and the types a
//! phone writes are read by dav1d and hevc rather than by an optional
//! dependency of a dependency.
//!
//! What was lost with glycin is the sandbox, and it is worth writing down
//! rather than discovering: a decoder is a way in, and this device opens files
//! that came off the net through the download panel. ffmpeg runs as its own
//! process here, which is the boundary a crash stops at but not the one an
//! exploit does. Putting that process under the same seccomp and namespace
//! rules the notifications daemon already has is the backlog's, and it is one
//! unit file rather than a library choice.
//!
//! A drawing is not on the list at all. SVG was the one thing ffmpeg does not
//! read, and librsvg drew it as `rsvg-convert` until the renderer moved into
//! the tree; `console-media-pictures` now draws one in its own process, so no
//! package stands behind it.
//!
//! libvips was considered and is not being used. It is a processing library
//! and not a drawing one, so it would sit behind this rather than replace it.
//! What would change the answer is one measurement, and it is a device
//! measurement: a photograph at *its own size* or *four times* is held whole,
//! which for one off this machine's camera is the better part of a hundred
//! megabytes on an APU sharing its memory with the screen. libvips would pull
//! only the tile being looked at. If panning a zoomed photograph on the device
//! is slow, or the panel's RSS is ugly while one is open, that is the finding
//! that justifies it. Nothing here has measured it.

use console_device_content_types::MimeType;
use console_core_never::Never;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decoder {
  pub mime: MimeType,
  pub package: &'static str,
  pub because: &'static str,
}

const READS_IT: &str = "one decoder for the whole list, already here for films";

const A_PHONE_WRITES_IT: &str =
  "read by dav1d and hevc inside ffmpeg, rather than by an optional dependency";

const A_DEMUXER: &str = "the container, opened by the same program that decodes what is in it";

pub static DECODERS: [Decoder; 14] = [
  Decoder {
    mime: MimeType::PNG,
    package: "ffmpeg",
    because: READS_IT,
  },
  Decoder {
    mime: MimeType::JPEG,
    package: "ffmpeg",
    because: READS_IT,
  },
  Decoder {
    mime: MimeType::WEBP,
    package: "ffmpeg",
    because: READS_IT,
  },
  Decoder {
    mime: MimeType::GIF,
    package: "ffmpeg",
    because: READS_IT,
  },
  Decoder {
    mime: MimeType::TIFF,
    package: "ffmpeg",
    because: READS_IT,
  },
  Decoder {
    mime: MimeType::AVIF,
    package: "ffmpeg",
    because: A_PHONE_WRITES_IT,
  },
  Decoder {
    mime: MimeType::HEIF,
    package: "ffmpeg",
    because: A_PHONE_WRITES_IT,
  },
  Decoder {
    mime: MimeType::VIDEO_MP4,
    package: "ffmpeg",
    because: A_DEMUXER,
  },
  Decoder {
    mime: MimeType::MATROSKA,
    package: "ffmpeg",
    because: A_DEMUXER,
  },
  Decoder {
    mime: MimeType::X_MATROSKA,
    package: "ffmpeg",
    because: A_DEMUXER,
  },
  Decoder {
    mime: MimeType::WEBM,
    package: "ffmpeg",
    because: A_DEMUXER,
  },
  Decoder {
    mime: MimeType::QUICKTIME,
    package: "ffmpeg",
    because: A_DEMUXER,
  },
  Decoder {
    mime: MimeType::AVI,
    package: "ffmpeg",
    because: A_DEMUXER,
  },
  Decoder {
    mime: MimeType::VIDEO_OGG,
    package: "ffmpeg",
    because: A_DEMUXER,
  },
];

pub fn packages() -> Result<Vec<&'static str>, Never> {
  let mut every: Vec<&'static str> = DECODERS.iter().map(|one| one.package).collect();
  every.sort_unstable();
  every.dedup();

  Ok(every)
}

pub fn decoder(mime: &MimeType) -> Result<Option<&'static Decoder>, Never> {
  Ok(DECODERS.iter().find(|one| &one.mime == mime))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn every_claimed_type_says_what_decodes_it() {
    for one in &DECODERS {
      assert!(!one.package.is_empty(), "{}", one.mime);
      assert!(!one.because.is_empty(), "{} says no reason", one.mime);
    }
  }

  #[test]
  fn the_two_a_phone_writes_are_not_left_to_luck() {
    assert_eq!(
      decoder(&MimeType::AVIF).map(|one| one.map(|one_3| one_3.package)),
      Ok(Some("ffmpeg"))
    );
    assert_eq!(
      decoder(&MimeType::HEIF).map(|one| one.map(|one_2| one_2.package)),
      Ok(Some("ffmpeg"))
    );
  }

  #[test]
  fn the_packages_are_a_list_with_no_repeats_in_it() {
    let Ok(every) = packages();
    let mut sorted = every.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(every, sorted);
    assert!(every.contains(&"ffmpeg"));
  }

  #[test]
  fn a_drawing_needs_no_package_because_it_is_drawn_here() {
    let Ok(every) = packages();

    assert!(!every.contains(&"librsvg"), "{every:?}");
  }

  #[test]
  fn a_type_nothing_here_names_has_no_decoder() {
    assert_eq!(decoder(&MimeType::MPEG_AUDIO), Ok(None));
    let Ok(jpeg_xl) = MimeType::parse("image/jxl");

    assert_eq!(jpeg_xl.as_ref().map(decoder), Some(Ok(None)));
  }
}
