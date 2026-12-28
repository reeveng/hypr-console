use alloc::vec::Vec;

#[cfg(feature = "embed-cmaps")]
use std::sync::LazyLock;

#[cfg(feature = "embed-cmaps")]
use console_core_never::Never;
#[cfg(feature = "embed-cmaps")]
use console_core_number_conversion::index;

use super::huffman::{Huffman, tables};
use super::reader::Reader;
#[cfg(feature = "embed-cmaps")]
use super::reader::Remaining;
#[cfg(feature = "embed-cmaps")]
use crate::CMapName;
use crate::ParseError;

#[cfg(feature = "embed-cmaps")]
const FILE_HEADER: u32 = 10;
const MAX_BUNDLE_BYTES: u32 = 524_288;

#[cfg(feature = "embed-cmaps")]
const NAMES: [&[u8]; 65] = [
  b"83pv-RKSJ-H",
  b"90ms-RKSJ-H",
  b"90ms-RKSJ-V",
  b"90msp-RKSJ-H",
  b"90msp-RKSJ-V",
  b"90pv-RKSJ-H",
  b"Add-RKSJ-H",
  b"Add-RKSJ-V",
  b"Adobe-CNS1-UCS2",
  b"Adobe-GB1-UCS2",
  b"Adobe-Japan1-UCS2",
  b"Adobe-Korea1-UCS2",
  b"B5pc-H",
  b"B5pc-V",
  b"CNS-EUC-H",
  b"CNS-EUC-V",
  b"ETen-B5-H",
  b"ETen-B5-V",
  b"ETenms-B5-H",
  b"ETenms-B5-V",
  b"EUC-H",
  b"EUC-V",
  b"Ext-RKSJ-H",
  b"Ext-RKSJ-V",
  b"GB-EUC-H",
  b"GB-EUC-V",
  b"GBK-EUC-H",
  b"GBK-EUC-V",
  b"GBK2K-H",
  b"GBK2K-V",
  b"GBKp-EUC-H",
  b"GBKp-EUC-V",
  b"GBpc-EUC-H",
  b"GBpc-EUC-V",
  b"H",
  b"HKscs-B5-H",
  b"HKscs-B5-V",
  b"Identity-H",
  b"Identity-V",
  b"KSC-EUC-H",
  b"KSC-EUC-V",
  b"KSCms-UHC-H",
  b"KSCms-UHC-HW-H",
  b"KSCms-UHC-HW-V",
  b"KSCms-UHC-V",
  b"KSCpc-EUC-H",
  b"UniCNS-UCS2-H",
  b"UniCNS-UCS2-V",
  b"UniCNS-UTF16-H",
  b"UniCNS-UTF16-V",
  b"UniGB-UCS2-H",
  b"UniGB-UCS2-V",
  b"UniGB-UTF16-H",
  b"UniGB-UTF16-V",
  b"UniJIS-UCS2-H",
  b"UniJIS-UCS2-HW-H",
  b"UniJIS-UCS2-HW-V",
  b"UniJIS-UCS2-V",
  b"UniJIS-UTF16-H",
  b"UniJIS-UTF16-V",
  b"UniKS-UCS2-H",
  b"UniKS-UCS2-V",
  b"UniKS-UTF16-H",
  b"UniKS-UTF16-V",
  b"V",
];

#[cfg(feature = "embed-cmaps")]
#[cfg_attr(
  dylint_lib = "explicit044_no_ambient_value",
  allow(
    explicit044_no_ambient_value,
    reason = "load_embedded hands out slices of the one decompressed bundle for the life of the process, so the bundle can live nowhere but in the process and nobody is in a position to hand it in"
  )
)]
#[cfg_attr(
  dylint_lib = "explicit068_no_global_mutable_state",
  expect(
    explicit068_no_global_mutable_state,
    reason = "the bundle is filled once on first use and never changed after, and the static lifetime of what load_embedded returns is the contract of its callers"
  )
)]
static BUNDLE: LazyLock<Result<Bundle, ParseError>> = LazyLock::new(load);

#[derive(Debug)]
pub(crate) struct Tables {
  pub(crate) delta: Huffman,
  pub(crate) count: Huffman,
}

#[cfg(feature = "embed-cmaps")]
struct Bundle {
  data: Vec<u8>,
  tables: Tables,
  files: Vec<(u32, u32)>,
}

fn decompressed_bundle() -> Result<Vec<u8>, ParseError> {
  let compressed = include_bytes!("../../assets/cmaps.zlib");
  console_core_deflate::zlib::decode(compressed, MAX_BUNDLE_BYTES)
    .map_err(|_broken| ParseError::BadBundle)
}

fn read_tables(head: &mut Reader<'_>) -> Result<(Tables, u32), ParseError> {
  let tables_length = head.u32()?;
  let table_data = head.take(tables_length)?;
  let (delta, count) = tables(table_data)?;

  Ok((Tables { delta, count }, tables_length))
}

#[cfg(feature = "embed-cmaps")]
fn load() -> Result<Bundle, ParseError> {
  let decompressed = decompressed_bundle()?;
  let Ok(mut head) = Reader::new(&decompressed);
  let (tables, tables_length) = read_tables(&mut head)?;
  let files = load_files(&decompressed, &mut head, tables_length)?;

  Ok(Bundle {
    data: decompressed,
    tables,
    files,
  })
}

#[cfg(feature = "embed-cmaps")]
fn load_files(
  decompressed: &[u8],
  head: &mut Reader<'_>,
  tables_length: u32,
) -> Result<Vec<(u32, u32)>, ParseError> {
  let mut offset = tables_length.checked_add(4).ok_or(ParseError::BadBundle)?;
  let mut files = Vec::new();

  for _file in decompressed {
    let Ok(remaining) = head.remaining();

    match remaining {
      Remaining::Absent => break,
      Remaining::Present => {}
    }

    let end = load_file(head, offset)?;

    files.push((offset, end));
    offset = end;
  }

  Ok(files)
}

#[cfg(feature = "embed-cmaps")]
fn load_file(head: &mut Reader<'_>, offset: u32) -> Result<u32, ParseError> {
  head.take(6)?;

  let length = head.u32()?;
  let body = length
    .checked_sub(FILE_HEADER)
    .ok_or(ParseError::BadBundle)?;

  head.take(body)?;

  offset.checked_add(length).ok_or(ParseError::BadBundle)
}

#[cfg(feature = "embed-cmaps")]
fn bundle() -> Result<&'static Bundle, ParseError> {
  match &*BUNDLE {
    Ok(bundle) => Ok(bundle),
    Err(fault) => Err(*fault),
  }
}

#[cfg(feature = "embed-cmaps")]
pub(crate) fn with_tables<T>(
  parse: impl FnOnce(&Tables) -> Result<T, ParseError>,
) -> Result<T, ParseError> {
  let available = bundle()?;

  parse(&available.tables)
}

#[cfg(not(feature = "embed-cmaps"))]
pub(crate) fn with_tables<T>(
  parse: impl FnOnce(&Tables) -> Result<T, ParseError>,
) -> Result<T, ParseError> {
  let decompressed = decompressed_bundle()?;
  let Ok(mut head) = Reader::new(&decompressed);
  let (tables, _byte_count) = read_tables(&mut head)?;

  parse(&tables)
}

#[cfg(feature = "embed-cmaps")]
pub fn load_embedded(name: CMapName<'_>) -> Result<Option<&'static [u8]>, Never> {
  let Ok(wanted) = name.to_bytes();
  let bundle = match bundle() {
    Ok(bundle) => bundle,
    Err(_broken) => return Ok(None),
  };
  let span = NAMES
    .iter()
    .position(|known| *known == wanted)
    .and_then(|at| bundle.files.get(at));

  Ok(match span {
    Some((from, to)) => {
      let Ok(start) = index(*from);
      let Ok(end) = index(*to);

      bundle.data.get(start..end)
    }
    None => None,
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::{CMap, CidFamily};
  use console_core_arithmetic::WithinLimitsAdd;
  use console_core_number_conversion::index;

  #[test]
  fn binary_maps_can_be_read_from_caller_supplied_bytes() -> Result<(), ParseError> {
    let data = decompressed_bundle()?;
    let Ok(mut head) = Reader::new(&data);
    let tables_length = head.u32()?;
    let Ok(first_file) = index(tables_length.within_limits_add(4));
    let bytes = data.get(first_file..).ok_or(ParseError::BadBundle)?;
    let map = CMap::parse(bytes, |_name| None)?;

    assert_eq!(
      map
        .metadata
        .character_collection
        .map(|collection| collection.family),
      Some(CidFamily::AdobeJapan1)
    );

    Ok(())
  }
}
