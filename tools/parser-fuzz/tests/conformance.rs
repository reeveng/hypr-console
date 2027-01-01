use std::io::{Cursor, Read, Write};

use console_core_extensible_markup::{Document, Dtd, ParsingOptions};
use console_operating_system::processor_budget::{SystemProcessorBudget, cores};
use console_operating_system_workers::for_each;

type Failure = Box<dyn std::error::Error + Send + Sync>;

const PNG_SUITE: &[(&str, &[u8])] = &[
  ("1-bit gray", include_bytes!("../corpus/png/basn0g01.png")),
  ("16-bit RGB", include_bytes!("../corpus/png/basn2c16.png")),
  ("palette", include_bytes!("../corpus/png/basn3p08.png")),
  (
    "gray and alpha",
    include_bytes!("../corpus/png/basn4a08.png"),
  ),
  ("RGBA", include_bytes!("../corpus/png/basn6a08.png")),
  (
    "interlaced RGB",
    include_bytes!("../corpus/png/ibasn2c08.png"),
  ),
  (
    "palette transparency",
    include_bytes!("../corpus/png/ftp1n3p08.png"),
  ),
];

#[test]
fn pngsuite_pixels_match_the_reference_decoder() -> Result<(), Failure> {
  let Ok(cores) = SystemProcessorBudget::run(cores());
  let compared = cores.run(for_each(PNG_SUITE, |(name, bytes)| {
    let ours = console_core_portable_network_graphics_files::decoded_rgba(
      bytes,
      console_core_portable_network_graphics_files::Reduction::HighByte,
    )?;
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info()?;
    let output_size = reader.output_buffer_size().ok_or("invalid output size")?;
    let mut reference = vec![0; output_size];
    let info = reader.next_frame(&mut reference)?;
    let pixels = reference
      .get(..info.buffer_size())
      .ok_or("invalid frame size")?;
    let mut rgba = Vec::new();

    for pixel in pixels.chunks_exact(info.color_type.samples()) {
      let color = match pixel {
        [gray] => [*gray, *gray, *gray, 255],
        [gray, alpha] => [*gray, *gray, *gray, *alpha],
        [red, green, blue] => [*red, *green, *blue, 255],
        [red, green, blue, alpha] => [*red, *green, *blue, *alpha],
        _ => return Err("unexpected reference channel count".into()),
      };
      rgba.extend(color);
    }

    let same_size = (ours.size.width, ours.size.height) == (info.width, info.height);

    match (same_size && ours.bytes == rgba).then_some(()) {
      Some(()) => Ok::<(), Failure>(()),
      None => Err(format!("PNG conformance mismatch for {name}").into()),
    }
  }))?;

  for result in compared {
    result?;
  }

  Ok(())
}

#[test]
fn deflate_round_trips_with_flate2_in_both_directions() -> Result<(), Failure> {
  let repeated = b"short phrase repeated across a deflate match".repeat(1000);
  let mixed = (0_u32..4096)
    .flat_map(|n| n.wrapping_mul(0x9e37_79b9).to_le_bytes())
    .collect::<Vec<_>>();

  let samples: [&[u8]; 4] = [&[], b"literal", mixed.as_slice(), repeated.as_slice()];

  for bytes in samples {
    let size = u32::try_from(bytes.len())?;

    for compression in [
      flate2::Compression::none(),
      flate2::Compression::fast(),
      flate2::Compression::best(),
    ] {
      let mut compressor = flate2::write::DeflateEncoder::new(Vec::new(), compression);
      compressor.write_all(bytes)?;
      let packed = compressor.finish()?;
      let inflated = console_core_deflate::inflate(&packed, size)?;
      assert_eq!(inflated, bytes);

      let mut zlib = flate2::write::ZlibEncoder::new(Vec::new(), compression);
      zlib.write_all(bytes)?;
      let packed = zlib.finish()?;
      let decoded = console_core_deflate::zlib::decode(&packed, size)?;
      assert_eq!(decoded, bytes);
    }

    let ours = console_core_deflate::deflate(bytes)?;
    let mut unpacked = Vec::new();
    flate2::read::DeflateDecoder::new(ours.as_slice()).read_to_end(&mut unpacked)?;
    assert_eq!(unpacked, bytes);
  }

  Ok(())
}

#[test]
fn truetype_headers_match_the_reference_reader() -> Result<(), Failure> {
  use console_core_font_reading::TableProvider;

  const FONTS: &[(&str, &[u8])] = &[
    (
      "Fira Mono",
      include_bytes!("../../../crates/console-core-text-layout/fonts/FiraMono-Medium.ttf"),
    ),
    (
      "Inter Variable",
      include_bytes!("../../../crates/console-core-text-layout/fonts/InterVariable.ttf"),
    ),
    (
      "Noto Sans Arabic",
      include_bytes!("../../../crates/console-core-text-layout/fonts/NotoSansArabic.ttf"),
    ),
  ];

  for &(name, bytes) in FONTS {
    let ours = console_core_font_reading::FontRef::new(bytes)?;
    let reference = read_fonts::FontRef::new(bytes)?;
    let head = ours.head()?;
    let maxp = ours.maxp()?;
    let Ok(units_per_em) = head.units_per_em();
    let Ok(glyph_count) = maxp.num_glyphs();
    let reference_head = read_fonts::TableProvider::head(&reference)?;
    let reference_maxp = read_fonts::TableProvider::maxp(&reference)?;

    assert_eq!(units_per_em, reference_head.units_per_em(), "{name}");
    assert_eq!(glyph_count, reference_maxp.num_glyphs(), "{name}");
  }

  Ok(())
}

#[test]
fn xml_element_order_matches_quick_xml() -> Result<(), Failure> {
  use quick_xml::{Reader, events::Event};

  for text in [
    "<library><item id='1'/><item><name>one &amp; two</name></item></library>",
    "<?xml version='1.0'?><x:root xmlns:x='urn:example'><x:entry><![CDATA[<one>]]></x:entry></x:root>",
  ] {
    let ours = Document::parse(text)?;
    let Ok(descendants) = ours.descendants();
    let our_names: Vec<_> = descendants
      .flat_map(|node| {
        let Ok(tag) = node.tag_name();
        let Ok(name) = tag.name();
        (!name.is_empty()).then(|| name.to_owned())
      })
      .collect();
    let mut reference = Reader::from_str(text);
    let mut names = Vec::new();
    loop {
      match reference.read_event()? {
        Event::Start(tag) | Event::Empty(tag) => {
          names.push(tag.local_name().as_ref().to_owned());
        }
        Event::Eof => break,
        _ => {}
      }
    }
    assert_eq!(our_names, names);
  }
  Ok(())
}

#[test]
#[ignore = "set XML_CONFORMANCE_ARCHIVE to the W3C XML Test Suite archive"]
fn w3c_standalone_xml_examples_are_classified() -> Result<(), Failure> {
  let path = std::env::var_os("XML_CONFORMANCE_ARCHIVE").ok_or("missing W3C corpus path")?;
  let archive = std::fs::read(path)?;
  let files = console_core_zip_files::entries(&archive)?;

  for (name, expected_valid) in [
    ("xmlconf/xmltest/valid/sa/001.xml", true),
    ("xmlconf/xmltest/valid/sa/002.xml", true),
    ("xmlconf/xmltest/not-wf/sa/001.xml", false),
    ("xmlconf/xmltest/not-wf/sa/006.xml", false),
  ] {
    let Ok(found) = console_core_zip_files::find(&files, name);
    let entry = found.ok_or("missing XML case")?;
    let data = console_core_zip_files::extract(&archive, entry)?;
    let text = std::str::from_utf8(&data)?;
    let options = ParsingOptions {
      dtd: Dtd::Allow,
      ..ParsingOptions::default()
    };
    assert_eq!(
      Document::parse_with_options(text, options).is_ok(),
      expected_valid,
      "{name}"
    );
  }
  Ok(())
}
