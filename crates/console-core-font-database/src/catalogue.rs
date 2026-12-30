//! A per-user index of installed faces. The directory walk still supplies the
//! order and live file names. A warm index avoids opening font contents until
//! a caller actually needs a face. Any changed file invalidates its directory
//! entry, and atomic publication lets other processes keep reading it.

use console_core_arithmetic::WithinLimitsAdd;
use console_core_atomic_writes::filesystem::{self, FileSystem};
use console_core_atomic_writes::{Effect, Reader, Writer};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};

use console_core_never::Never;
use serde::{Deserialize, Serialize};

use crate::{FaceInfo, FontSources, ID, Language, Pitch, Source, Stretch, Style, Weight};

const MAX_INDEX_BYTES: u32 = 8 * 1024 * 1024;

#[derive(PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Stamp {
  path: PathBuf,
  device: u64,
  inode: u64,
  bytes: u64,
  modified: (i64, i64),
  changed: (i64, i64),
}

impl Stamp {
  fn read(path: &Path, files: &mut impl FileSystem) -> io::Result<Option<Self>> {
    let metadata = filesystem::metadata(path).run(files)?;
    let Ok(observed) = console_operating_system_files_local::metadata_stamp(&metadata);

    Ok(observed.map(|stamp| Self {
      path: path.to_path_buf(),
      device: stamp.volume,
      inode: stamp.file_id,
      bytes: stamp.bytes,
      modified: stamp.modified,
      changed: stamp.changed,
    }))
  }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(
  unknown_lints,
  explicit064_no_unvalidated_input,
  reason = "read caps the entire JSON catalogue at MAX_INDEX_BYTES before decoding the face list"
)]
struct IndexedFile {
  stamp: Stamp,
  faces: Vec<IndexedFace>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(
  unknown_lints,
  explicit064_no_unvalidated_input,
  reason = "read caps the entire JSON catalogue at MAX_INDEX_BYTES before decoding family and PostScript names"
)]
struct IndexedFace {
  index: u32,
  families: Vec<(String, Language)>,
  post_script_name: String,
  style: Style,
  weight: Weight,
  variable_weight: Option<RangeInclusive<f32>>,
  stretch: Stretch,
  pitch: Pitch,
}

impl From<FaceInfo> for IndexedFace {
  fn from(face: FaceInfo) -> Self {
    Self {
      index: face.index,
      families: face.families,
      post_script_name: face.post_script_name,
      style: face.style,
      weight: face.weight,
      variable_weight: face.variable_weight,
      stretch: face.stretch,
      pitch: face.pitch,
    }
  }
}

impl IndexedFace {
  fn restore(self, path: &Path) -> Result<FaceInfo, Never> {
    let Ok(id) = ID::dummy();

    Ok(FaceInfo {
      id,
      source: Source::File(path.to_path_buf()),
      index: self.index,
      families: self.families,
      post_script_name: self.post_script_name,
      style: self.style,
      weight: self.weight,
      variable_weight: self.variable_weight,
      stretch: self.stretch,
      pitch: self.pitch,
    })
  }
}

#[must_use = "run the effect to load the font catalogue"]
pub(crate) fn load<'request, Sources: FontSources>(
  directory: &'request Path,
  files: &'request [PathBuf],
) -> impl Effect<Option<Vec<Vec<FaceInfo>>>, io::Error, Sources> + 'request {
  move |sources: &mut Sources| load_with(directory, files, sources)
}

fn load_with(
  directory: &Path,
  files: &[PathBuf],
  sources: &mut impl FontSources,
) -> io::Result<Option<Vec<Vec<FaceInfo>>>> {
  match files {
    [] => return Ok(None),
    [_, ..] => {}
  }

  let Ok(cache_root) = console_core_places::Base::Cache
    .ours()
    .run(sources.places());
  let cache = match cache_root {
    Some(root) => root.join("font-catalog-v1"),
    None => return Ok(None),
  };
  let mut hash = DefaultHasher::new();
  directory.hash(&mut hash);
  #[cfg_attr(
    dylint_lib = "explicit086_no_climbing_join",
    expect(
      explicit086_no_climbing_join,
      reason = "the file name contains only hexadecimal digits and the fixed JSON extension"
    )
  )]
  let record = cache.join(format!("{:016x}.json", hash.finish()));
  let mut stamps = Vec::with_capacity(files.len());

  for file in files {
    let observed = Stamp::read(file, sources.files())?;

    match observed {
      Some(stamp) => stamps.push(stamp),
      None => return Ok(None),
    }
  }

  let Ok(previous) = read(&record, &stamps, sources.files());
  let indexed = match previous {
    Some(indexed) => indexed,
    None => {
      let indexed = scan(stamps, files, sources)?;
      let Ok(()) = publish(&record, &indexed, sources.files());

      indexed
    }
  };

  Ok(Some(
    indexed
      .into_iter()
      .map(|file| {
        file
          .faces
          .into_iter()
          .map(|face| {
            let Ok(restored) = face.restore(&file.stamp.path);

            restored
          })
          .collect()
      })
      .collect(),
  ))
}

fn read(
  record: &Path,
  stamps: &[Stamp],
  files: &mut impl Reader,
) -> Result<Option<Vec<IndexedFile>>, Never> {
  let bytes =
    match console_core_atomic_writes::read_prefix(record, MAX_INDEX_BYTES.within_limits_add(1))
      .run(files)
    {
      Ok(bytes) => bytes,
      Err(fault) => {
        console_core_logging::debug!("Opening font index '{}': {fault}", record.display());

        return Ok(None);
      }
    };
  let Ok(size) = console_core_number_conversion::fixed_index(bytes.len());

  match size.cmp(&u64::from(MAX_INDEX_BYTES)) {
    std::cmp::Ordering::Less | std::cmp::Ordering::Equal => {}
    std::cmp::Ordering::Greater => return Ok(None),
  }

  read_indexed(record, stamps, &bytes)
}

fn read_indexed(
  record: &Path,
  stamps: &[Stamp],
  bytes: &[u8],
) -> Result<Option<Vec<IndexedFile>>, Never> {
  let indexed: Vec<IndexedFile> = match serde_json::from_slice(bytes) {
    Ok(indexed) => indexed,
    Err(fault) => {
      console_core_logging::debug!("Reading font index '{}': {fault}", record.display());

      return Ok(None);
    }
  };

  Ok(
    indexed
      .iter()
      .map(|file| &file.stamp)
      .eq(stamps)
      .then_some(indexed),
  )
}

fn scan(
  stamps: Vec<Stamp>,
  files: &[PathBuf],
  sources: &mut impl FontSources,
) -> io::Result<Vec<IndexedFile>> {
  let Ok(scanned) = sources.read_faces(files);
  stamps
    .into_iter()
    .zip(scanned)
    .map(|(stamp, result)| {
      let faces = result?;

      Ok(IndexedFile {
        stamp,
        faces: faces.into_iter().map(IndexedFace::from).collect(),
      })
    })
    .collect()
}

fn publish(record: &Path, indexed: &[IndexedFile], files: &mut impl Writer) -> Result<(), Never> {
  let bytes = match serde_json::to_vec(indexed) {
    Ok(bytes) => bytes,
    Err(fault) => {
      console_core_logging::debug!("Encoding font index '{}': {fault}", record.display());

      return Ok(());
    }
  };
  let Ok(size) = console_core_number_conversion::fixed_index(bytes.len());

  match size.cmp(&u64::from(MAX_INDEX_BYTES)) {
    std::cmp::Ordering::Less | std::cmp::Ordering::Equal => {
      match console_core_atomic_writes::whole_with_folders(record, &bytes).run(files) {
        Ok(()) => {}
        Err(fault) => {
          console_core_logging::debug!("Publishing font index '{}': {fault}", record.display())
        }
      }
    }
    std::cmp::Ordering::Greater => {}
  }

  Ok(())
}
