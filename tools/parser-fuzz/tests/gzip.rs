use console_core_scalable_vector_graphics::{Error, decompress_svgz};
use flate2::{Compression, GzBuilder};
use std::io::Write;

type Failure = Box<dyn std::error::Error + Send + Sync>;

fn member(bytes: &[u8], compression: Compression) -> Result<Vec<u8>, Failure> {
  let mut encoder = GzBuilder::new()
    .extra(b"extra".to_vec())
    .filename("sample.svg")
    .comment("first member")
    .write(Vec::new(), compression);
  encoder.write_all(bytes)?;
  let packed = encoder.finish()?;
  Ok(packed)
}

#[test]
fn gzip_decodes_members_from_flate2() -> Result<(), Failure> {
  let repeated = b"short phrase repeated across a deflate match".repeat(1000);
  let mixed = (0_u32..4096)
    .flat_map(|n| n.wrapping_mul(0x9e37_79b9).to_le_bytes())
    .collect::<Vec<_>>();

  for bytes in [
    b"".as_slice(),
    b"literal",
    mixed.as_slice(),
    repeated.as_slice(),
  ] {
    let size = u32::try_from(bytes.len())?;

    for compression in [
      Compression::none(),
      Compression::fast(),
      Compression::best(),
    ] {
      let packed = member(bytes, compression)?;
      let decoded = console_core_deflate::gzip::decode_first(&packed, size)?;
      assert_eq!(decoded, bytes);
    }
  }

  Ok(())
}

#[test]
fn svgz_reads_one_member_and_checks_its_trailer() -> Result<(), Failure> {
  let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"/>"#;
  let mut packed = member(svg, Compression::fast())?;
  let concatenated = [packed.as_slice(), packed.as_slice()].concat();
  let first = decompress_svgz(&concatenated)?;
  assert_eq!(first, svg);

  let last = packed.last_mut().ok_or("missing gzip trailer")?;
  *last ^= 1;
  assert!(matches!(
    decompress_svgz(&packed),
    Err(Error::MalformedGZip)
  ));
  Ok(())
}
