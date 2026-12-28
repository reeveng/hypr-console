use console_core_arithmetic::WithinLimitsAdd;
use console_core_electronic_publication_files::{Epub, ReadError};
use console_core_zip_files::ZipError;

#[test]
fn an_epub_provides_its_reading_order_and_chapter_bytes() -> Result<(), ReadError> {
  let epub = Epub::read(include_bytes!("a-short-book.epub"))?;

  assert_eq!(epub.publication.title.as_deref(), Some("Loomings"));
  assert_eq!(
    epub.publication.chapters,
    ["OEBPS/one.xhtml", "OEBPS/two.xhtml"]
  );

  let chapter = epub.extract("OEBPS/one.xhtml").map_err(ReadError::Zip)?;
  assert!(chapter.is_some_and(|bytes| bytes.starts_with(b"<html><body><h1>Loomings</h1>")));
  let missing = epub
    .extract("OEBPS/missing.xhtml")
    .map_err(ReadError::Zip)?;

  assert_eq!(missing, None);

  Ok(())
}

#[test]
fn a_damaged_package_is_reported_as_corruption() -> Result<(), Box<dyn std::error::Error>> {
  const HEADER: &[u8] = b"PK\x01\x02";
  const PACKAGE: &[u8] = b"OEBPS/content.opf";

  let mut bytes = include_bytes!("a-short-book.epub").to_vec();
  let checksum = match bytes
    .windows(PACKAGE.len().within_limits_add(46))
    .position(|entry| (entry.starts_with(HEADER), entry.ends_with(PACKAGE)) == (true, true))
  {
    Some(header) => bytes.get_mut(header.within_limits_add(16)),
    None => None,
  };
  let crc = checksum.ok_or("the EPUB fixture has no package checksum")?;
  *crc ^= 1;

  assert!(matches!(
    Epub::read(&bytes),
    Err(ReadError::Zip(ZipError::Corrupt))
  ));

  Ok(())
}
