//! The byte layouts of Vorbis comments and FLAC picture blocks. The reader
//! decides how to take a field from a file or stream. Callers interpret text
//! and map the fields to their own metadata types. The file reader advances
//! past the declared picture description only when at least one byte follows
//! it. The playback reader requires the declared number of description bytes.

pub(crate) trait Fields {
  type Bytes: AsRef<[u8]>;
  type Error;

  fn little_endian(&mut self) -> Result<u32, Self::Error>;

  fn big_endian(&mut self) -> Result<u32, Self::Error>;

  fn skip(&mut self, count: u64) -> Result<(), Self::Error>;

  fn bytes(&mut self, count: u64) -> Result<Self::Bytes, Self::Error>;

  fn description(&mut self, count: u64) -> Result<Self::Bytes, Self::Error>;
}

pub(crate) fn comments<R: Fields, Output>(
  reader: &mut R,
  output: &mut Output,
  mut visit: impl FnMut(&mut Output, &[u8]) -> Result<(), R::Error>,
) -> Result<(), R::Error> {
  let count = comments_little_endian(reader)?;

  for _comment in 0..count {
    let length = reader.little_endian()?;
    let bytes = reader.bytes(u64::from(length))?;

    visit(output, bytes.as_ref())?;
  }

  Ok(())
}

fn comments_little_endian<R: Fields>(reader: &mut R) -> Result<u32, R::Error> {
  let vendor_length = reader.little_endian()?;

  reader.skip(u64::from(vendor_length))?;

  reader.little_endian()
}

pub(crate) struct Picture<Bytes, MediaType> {
  pub(crate) kind: u32,
  pub(crate) media_type: MediaType,
  pub(crate) description: Bytes,
  pub(crate) width: u32,
  pub(crate) height: u32,
  pub(crate) bits_per_pixel: u32,
  pub(crate) indexed_colours: u32,
  pub(crate) data: Bytes,
}

pub(crate) fn picture<R: Fields, MediaType>(
  reader: &mut R,
  decode_media_type: impl FnOnce(&[u8]) -> Result<MediaType, R::Error>,
) -> Result<Picture<R::Bytes, MediaType>, R::Error> {
  let kind = reader.big_endian()?;
  let mime_length = reader.big_endian()?;
  let mime = reader.bytes(u64::from(mime_length))?;
  let media_type = decode_media_type(mime.as_ref())?;
  let description_length = reader.big_endian()?;
  let description = reader.description(u64::from(description_length))?;
  let width = reader.big_endian()?;
  let height = reader.big_endian()?;
  let bits_per_pixel = reader.big_endian()?;
  let indexed_colours = reader.big_endian()?;
  let data_length = reader.big_endian()?;
  let data = reader.bytes(u64::from(data_length))?;

  Ok(Picture {
    kind,
    media_type,
    description,
    width,
    height,
    bits_per_pixel,
    indexed_colours,
    data,
  })
}
