//! A picture turned, flipped or cropped, kept as a new file beside the one it
//! was made from.
//!
//! The file a person opened is never written. Every edit is a new picture
//! named after the old one -- `beach edited.jpg`, then `beach edited 2.jpg` --
//! and the copy is given its name only if nobody has it yet, so a name that
//! turned up between choosing it and writing it is refused rather than
//! replaced. Editing an edit starts from the name it was edited from, so a
//! third turn of the beach is `beach edited 3` rather than
//! `beach edited edited edited`.
//!
//! There is no crop box. What is kept is what is on the screen: the zoom and
//! the pan already say which part of the picture someone is looking at, and on
//! a machine with sticks and a thumb that is a better way to choose a
//! rectangle than four corners dragged one at a time. [`crop_region`] is that
//! region in the picture's own pixels, worked out by the same
//! `console_panel_user_interface::zoom` arithmetic the surface drew it with.
//!
//! **No second program.** The edit used to be an ffmpeg filter, which read
//! every format ffmpeg reads and wrote most of them back. Everything it was
//! handed in practice is a photograph or a screenshot, and this tree reads
//! both and writes both, so the picture is read by `console_media_pictures`, turned
//! here as rows of pixels, and written by the JPEG and PNG encoders. A JPEG
//! comes back a JPEG and anything else a PNG -- a GIF, whose animation one
//! frame of cannot keep anyway, and a WebP, which nothing here writes. A file
//! none of the decoders read -- a HEIC off a phone, a camera's raw -- is not
//! edited, and the viewer says so by name rather than starting ffmpeg for it;
//! a format worth editing is a decoder and an encoder added when somebody
//! meets it.

use console_core_arithmetic::WithinLimitsSubtract;
use std::cmp::Ordering;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use console_operating_system_atomic_writes::filesystem::{self, FileSystem};
use console_operating_system_atomic_writes::{Effect, LocalFiles, Unwritten, Writer};
use console_core_geometry::{Point, Size};
use console_core_joint_photographic_experts_group_files::{JpegError, Quality};
use console_core_never::Never;
use console_core_number_conversion::{index, whole_u32};
use console_core_portable_network_graphics_files::PngError;
use console_core_words::Words;
use console_panel_user_interface::zoom::{Framed, Zoomed};
use console_media_pictures::{Bitmap, Format, FullSize, LocalPictureSources, PictureSources};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Words)]
pub enum Edit {
  #[words(says = "Rotate Left")]
  RotateLeft,
  #[words(says = "Rotate Right")]
  RotateRight,
  #[words(says = "Flip")]
  Flip,
  #[words(says = "Crop")]
  Crop,
}

pub const EDITS: [Edit; 4] = [Edit::RotateLeft, Edit::RotateRight, Edit::Flip, Edit::Crop];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Region {
  pub from: Point<u32>,
  pub size: Size<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
  RotateLeft,
  RotateRight,
  Flip,
  Crop(Region),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Planned {
  Change(Change),
  ZoomInFirst,
}

pub fn crop_region(framed: &Framed, of: Size<u32>) -> Result<Option<Region>, Never> {
  let Ok(zoomed) = framed.zoom.zoomed();

  match zoomed {
    Zoomed::Whole => return Ok(None),
    Zoomed::ZoomedIn => {}
  }

  let Ok(placed) = framed.zoom.place(of, framed.room);
  let Ok(across) = whole_u32(placed.from.x);
  let Ok(down) = whole_u32(placed.from.y);
  let across_2 = across.min(of.width.within_limits_subtract(1));
  let down_2 = down.min(of.height.within_limits_subtract(1));
  let Ok(wide) = whole_u32(placed.seen.width);
  let Ok(tall) = whole_u32(placed.seen.height);
  let wide_2 = wide.clamp(1, of.width.within_limits_subtract(across_2).max(1));
  let tall_2 = tall.clamp(1, of.height.within_limits_subtract(down_2).max(1));

  Ok(Some(Region {
    from: Point {
      x: across_2,
      y: down_2,
    },
    size: Size {
      width: wide_2,
      height: tall_2,
    },
  }))
}

pub fn planned(edit: Edit, region: Option<Region>) -> Result<Planned, Never> {
  Ok(match (edit, region) {
    (Edit::RotateLeft, _) => Planned::Change(Change::RotateLeft),
    (Edit::RotateRight, _) => Planned::Change(Change::RotateRight),
    (Edit::Flip, _) => Planned::Change(Change::Flip),
    (Edit::Crop, Some(region_2)) => Planned::Change(Change::Crop(region_2)),
    (Edit::Crop, None) => Planned::ZoomInFirst,
  })
}

pub fn changed(bitmap: &Bitmap, change: Change) -> Result<Bitmap, Never> {
  let Size { width, height } = bitmap.size;
  let Ok(across) = index(width);
  let Ok(pixels) = bitmap.pixels();
  let rows: Vec<&[[u8; 4]]> = pixels.chunks_exact(across.max(1)).collect();
  let rows_2 = rows.as_slice();
  let turned = Size {
    width: height,
    height: width,
  };

  let (size, pixels_2): (Size<u32>, Vec<[u8; 4]>) = match change {
    Change::RotateRight => (
      turned,
      (0..across)
        .flat_map(|column| {
          rows_2
            .iter()
            .rev()
            .flat_map(move |row| row.get(column))
            .copied()
        })
        .collect(),
    ),
    Change::RotateLeft => (
      turned,
      (0..across)
        .rev()
        .flat_map(|column| rows_2.iter().flat_map(move |row| row.get(column)).copied())
        .collect(),
    ),
    Change::Flip => (
      bitmap.size,
      rows_2
        .iter()
        .flat_map(|row| row.iter().rev().copied())
        .collect(),
    ),
    Change::Crop(Region { from, size }) => {
      let left = from.x.min(width);
      let top = from.y.min(height);
      let kept = Size {
        width: size.width.min(width.within_limits_subtract(left)),
        height: size.height.min(height.within_limits_subtract(top)),
      };
      let Ok(left_2) = index(left);
      let Ok(top_2) = index(top);
      let Ok(wide) = index(kept.width);
      let Ok(tall) = index(kept.height);

      (
        kept,
        rows_2
          .iter()
          .skip(top_2)
          .take(tall)
          .flat_map(|row| row.iter().skip(left_2).take(wide).copied())
          .collect(),
      )
    }
  };

  Ok(Bitmap {
    size,
    bytes: pixels_2.into_flattened(),
  })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Written {
  Jpeg,
  Png,
}

fn written(format: Format) -> Result<Written, Never> {
  Ok(match format {
    Format::Jpeg => Written::Jpeg,
    Format::Png | Format::Gif | Format::Webp => Written::Png,
  })
}

const QUALITY: u8 = 95;

const JPEG_ENDINGS: [&str; 2] = ["jpg", "jpeg"];

const PNG_ENDINGS: [&str; 1] = ["png"];

const EDITED: &str = " edited";

fn ending(at: &Path, written: Written) -> Result<String, Never> {
  let came = at.extension().and_then(OsStr::to_str);

  let (kept, otherwise): (&[&str], &str) = match written {
    Written::Jpeg => (&JPEG_ENDINGS, "jpg"),
    Written::Png => (&PNG_ENDINGS, "png"),
  };

  ending_with_otherwise(came, kept, otherwise)
}

fn ending_with_otherwise(
  came: Option<&str>,
  kept: &[&str],
  otherwise: &str,
) -> Result<String, Never> {
  Ok(match came {
    Some(came_2) => match kept.iter().find(|ending| came_2.to_lowercase() == **ending) {
      Some(_accepted_format) => came_2.to_owned(),
      None => otherwise.to_string(),
    },
    None => otherwise.to_string(),
  })
}

fn edited_from(stem: &OsStr) -> Result<&OsStr, Never> {
  let raw = stem.as_bytes();
  let marker = EDITED.as_bytes();

  match raw.strip_suffix(marker) {
    Some(from) => return Ok(OsStr::from_bytes(from)),
    None => {}
  }

  let mut pieces = raw.rsplitn(2, |byte| *byte == b' ');
  let count = pieces
    .next()
    .and_then(|bytes| OsStr::from_bytes(bytes).to_str());
  let original = pieces.next().and_then(|before| before.strip_suffix(marker));

  Ok(match (count.map(str::parse::<u32>), original) {
    (Some(Ok(_ordinal)), Some(from)) => OsStr::from_bytes(from),
    _ => stem,
  })
}

enum NameAvailability {
  Occupied,
  Free,
}

fn beside<Names, Failure>(
  at: &Path,
  written: Written,
  names: &mut Names,
  availability: impl Fn(&mut Names, &Path) -> Result<NameAvailability, Failure>,
) -> Result<Option<PathBuf>, Failure> {
  let stem = match at.file_stem() {
    Some(stem) => stem,
    None => return Ok(None),
  };
  let Ok(from) = edited_from(stem);
  let Ok(ending) = ending(at, written);

  let names_for_edit = EditNames { at, from, ending };

  names_for_edit.first_available(names, availability)
}

struct EditNames<'a> {
  at: &'a Path,
  from: &'a OsStr,
  ending: String,
}

impl EditNames<'_> {
  fn first_available<Names, Failure>(
    &self,
    names: &mut Names,
    availability: impl Fn(&mut Names, &Path) -> Result<NameAvailability, Failure>,
  ) -> Result<Option<PathBuf>, Failure> {
    for count in 1..=u32::MAX {
      let Ok(candidate) = self.candidate(count);
      let available = availability(names, &candidate)?;

      match available {
        NameAvailability::Occupied => {}
        NameAvailability::Free => return Ok(Some(candidate)),
      }
    }

    Ok(None)
  }

  fn candidate(&self, count: u32) -> Result<PathBuf, Never> {
    let suffix = match count {
      1 => format!("{EDITED}.{}", self.ending),
      _ => format!("{EDITED} {count}.{}", self.ending),
    };
    let mut filename = self.from.to_os_string();
    filename.push(suffix);
    Ok(self.at.with_file_name(filename))
  }
}

#[derive(Debug)]
pub enum EditError {
  Unsupported(PathBuf),
  Rejected(PathBuf, Format),
  Unnamed(PathBuf),
  CheckingName(PathBuf, std::io::Error),
  Jpeg(PathBuf, JpegError),
  Png(PathBuf, PngError),
  Unwritten(Unwritten),
}

pub(crate) enum EditProblem<'a> {
  DecodeError(DecodeError<'a>),
  SaveError(SaveError<'a>),
}

pub(crate) enum DecodeError<'a> {
  Unsupported(&'a PathBuf),
  Rejected(&'a PathBuf, &'a Format),
}

pub(crate) enum SaveError<'a> {
  Unnamed(&'a PathBuf),
  CheckingName(&'a PathBuf, &'a std::io::Error),
  Jpeg(&'a PathBuf, &'a JpegError),
  Png(&'a PathBuf, &'a PngError),
  Unwritten(&'a Unwritten),
}

impl<'a> From<&'a EditError> for EditProblem<'a> {
  fn from(message: &'a EditError) -> Self {
    match message {
      EditError::Unsupported(at) => Self::DecodeError(DecodeError::Unsupported(at)),
      EditError::Rejected(at, format) => Self::DecodeError(DecodeError::Rejected(at, format)),
      EditError::Unnamed(at) => Self::SaveError(SaveError::Unnamed(at)),
      EditError::CheckingName(at, fault) => Self::SaveError(SaveError::CheckingName(at, fault)),
      EditError::Jpeg(into, fault) => Self::SaveError(SaveError::Jpeg(into, fault)),
      EditError::Png(into, fault) => Self::SaveError(SaveError::Png(into, fault)),
      EditError::Unwritten(fault) => Self::SaveError(SaveError::Unwritten(fault)),
    }
  }
}

impl std::fmt::Display for EditError {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match EditProblem::from(self) {
      EditProblem::DecodeError(problem) => problem.fmt(to),
      EditProblem::SaveError(problem) => problem.fmt(to),
    }
  }
}

impl std::fmt::Display for DecodeError<'_> {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      DecodeError::Unsupported(at) => write!(to, "{}: no decoder here reads this", at.display()),
      DecodeError::Rejected(at, format) => {
        let Ok(says) = format.says();

        write!(
          to,
          "{}: the {says} decoder here will not read this one",
          at.display()
        )
      }
    }
  }
}

impl std::fmt::Display for SaveError<'_> {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      SaveError::Unnamed(at) => write!(to, "{}: no name is left beside it", at.display()),
      SaveError::CheckingName(at, fault) => {
        write!(to, "{}: checking the edit name: {fault}", at.display())
      }
      SaveError::Jpeg(into, fault) => write!(to, "{}: writing the JPEG: {fault}", into.display()),
      SaveError::Png(into, fault) => write!(to, "{}: writing the PNG: {fault}", into.display()),
      SaveError::Unwritten(fault) => write!(to, "{fault}"),
    }
  }
}

impl std::error::Error for EditError {}

fn encoded(bitmap: &Bitmap, written: (Written, &Path)) -> Result<Vec<u8>, EditError> {
  let (written_2, into) = written;

  match written_2 {
    Written::Jpeg => {
      let Ok(quality) = Quality::percent(QUALITY);

      console_core_joint_photographic_experts_group_files::encoded(bitmap, quality)
        .map_err(|fault| EditError::Jpeg(into.to_path_buf(), fault))
    }
    Written::Png => console_core_portable_network_graphics_files::encoded(bitmap)
      .map_err(|fault| EditError::Png(into.to_path_buf(), fault)),
  }
}

pub trait EditServices {
  type Pictures: PictureSources;
  type Files: FileSystem + Writer;

  fn pictures(&mut self) -> &mut Self::Pictures;

  fn files(&mut self) -> &mut Self::Files;
}

pub struct LocalEdits {
  pictures: LocalPictureSources,
  files: LocalFiles,
}

impl LocalEdits {
  pub fn run<Value, Error>(effect: impl Effect<Value, Error, Self>) -> Result<Value, Error> {
    effect.provide_with(Self::acquire()).run(&mut ())
  }

  #[must_use = "acquire the local provider when the program runs"]
  pub fn acquire<Error>() -> impl Effect<Self, Error, ()> {
    |_: &mut ()| {
      Ok(Self {
        pictures: LocalPictureSources,
        files: LocalFiles,
      })
    }
  }
}

impl EditServices for LocalEdits {
  type Pictures = LocalPictureSources;
  type Files = LocalFiles;

  fn pictures(&mut self) -> &mut Self::Pictures {
    &mut self.pictures
  }

  fn files(&mut self) -> &mut Self::Files {
    &mut self.files
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn saved<Dependency: EditServices>(
  cores: console_operating_system_workers::Cores,
  at: &Path,
  change: Change,
) -> impl Effect<PathBuf, EditError, Dependency> {
  move |services: &mut Dependency| save_with(cores, at, change, services)
}

fn save_with(
  cores: console_operating_system_workers::Cores,
  at: &Path,
  change: Change,
  services: &mut impl EditServices,
) -> Result<PathBuf, EditError> {
  let Ok(read) = console_media_pictures::full_size(cores, at).run(services.pictures());

  let (format, bitmap) = decoded(at, read)?;
  let Ok(written) = written(format);
  let into = destination(at, written, services.files())?;
  let Ok(changed) = changed(&bitmap, change);
  let bytes = encoded(&changed, (written, &into))?;

  let recorded =
    console_operating_system_atomic_writes::whole_without_overwriting(&into, &bytes).run(services.files());
  recorded.map_err(EditError::Unwritten)?;

  Ok(into)
}

fn decoded(at: &Path, read: FullSize) -> Result<(Format, Bitmap), EditError> {
  match read {
    FullSize::Decoded(format, bitmap) => Ok((format, bitmap)),
    FullSize::Rejected(format) => Err(EditError::Rejected(at.to_path_buf(), format)),
    FullSize::Unrecognized => Err(EditError::Unsupported(at.to_path_buf())),
  }
}

fn destination(
  at: &Path,
  written: Written,
  files: &mut impl FileSystem,
) -> Result<PathBuf, EditError> {
  let named = beside(at, written, files, availability)?;
  named.ok_or_else(|| EditError::Unnamed(at.to_path_buf()))
}

fn availability(
  files: &mut impl FileSystem,
  candidate: &Path,
) -> Result<NameAvailability, EditError> {
  match filesystem::link_metadata(candidate).run(files) {
    Ok(_existing) => Ok(NameAvailability::Occupied),
    Err(fault) => match fault.kind().cmp(&std::io::ErrorKind::NotFound) {
      Ordering::Equal => Ok(NameAvailability::Free),
      Ordering::Less | Ordering::Greater => {
        Err(EditError::CheckingName(candidate.to_path_buf(), fault))
      }
    },
  }
}

#[cfg(test)]
mod tests {
  use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply};
  use std::error::Error;

  use super::*;
  use console_panel_user_interface::zoom::Zoom;

  impl From<bool> for NameAvailability {
    fn from(occupied: bool) -> Self {
      match occupied {
        true => Self::Occupied,
        false => Self::Free,
      }
    }
  }

  fn free_name(at: &str, written: Written, taken: &[&str]) -> Result<Option<String>, Never> {
    let Ok(named) = beside(Path::new(at), written, &mut &taken, |names, asked| {
      Ok::<_, Never>(NameAvailability::from(
        names.iter().any(|named| Path::new(named) == asked),
      ))
    });

    Ok(named.and_then(|path| path.to_str().map(str::to_owned)))
  }

  #[test]
  fn a_versioned_edit_preserves_a_native_stem() {
    let at = Path::new(OsStr::from_bytes(b"/p/beach\xff edited 3.png"));
    let Ok(named) = beside(at, Written::Png, &mut (), |_, candidate| {
      Ok::<_, Never>(NameAvailability::from(
        candidate.as_os_str().as_bytes() == b"/p/beach\xff edited.png",
      ))
    });
    let bytes = named.as_deref().map(Path::as_os_str).map(OsStr::as_bytes);

    assert_eq!(bytes, Some(b"/p/beach\xff edited 2.png".as_slice()));
  }

  #[test]
  fn an_edit_is_named_after_the_picture_and_never_takes_a_name_that_is_there() {
    assert_eq!(
      free_name("/p/beach.jpg", Written::Jpeg, &[]),
      Ok(Some(String::from("/p/beach edited.jpg")))
    );
    assert_eq!(
      free_name(
        "/p/beach.jpg",
        Written::Jpeg,
        &["/p/beach edited.jpg", "/p/beach edited 2.jpg"]
      ),
      Ok(Some(String::from("/p/beach edited 3.jpg")))
    );
  }

  #[test]
  fn an_edit_of_an_edit_counts_on_from_the_picture_it_came_from() {
    assert_eq!(
      free_name(
        "/p/beach edited.jpg",
        Written::Jpeg,
        &["/p/beach edited.jpg"]
      ),
      Ok(Some(String::from("/p/beach edited 2.jpg")))
    );
    assert_eq!(
      free_name(
        "/p/beach edited 2.jpg",
        Written::Jpeg,
        &["/p/beach edited.jpg", "/p/beach edited 2.jpg"]
      ),
      Ok(Some(String::from("/p/beach edited 3.jpg")))
    );
    assert_eq!(
      free_name("/p/room 2.jpg", Written::Jpeg, &[]),
      Ok(Some(String::from("/p/room 2 edited.jpg")))
    );
  }

  #[test]
  fn a_copy_keeps_the_ending_it_came_with_when_it_is_written_in_the_same_format() {
    assert_eq!(
      free_name("/p/photo.JPEG", Written::Jpeg, &[]),
      Ok(Some(String::from("/p/photo edited.JPEG")))
    );
    assert_eq!(
      free_name("/p/shot.PNG", Written::Png, &[]),
      Ok(Some(String::from("/p/shot edited.PNG")))
    );
    assert_eq!(
      free_name("/p/wave.gif", Written::Png, &[]),
      Ok(Some(String::from("/p/wave edited.png")))
    );
    assert_eq!(
      free_name("/p/web.webp", Written::Png, &[]),
      Ok(Some(String::from("/p/web edited.png")))
    );
  }

  fn framed(zoom: Zoom) -> Result<Framed, Never> {
    Ok(Framed {
      of: PathBuf::from("/p/beach.jpg"),
      zoom,
      room: Size {
        width: 1280,
        height: 800,
      },
    })
  }

  #[test]
  fn nothing_is_cropped_from_a_picture_that_is_all_on_the_screen() {
    let Ok(whole) = framed(Zoom::default());

    assert_eq!(
      crop_region(
        &whole,
        Size {
          width: 4000,
          height: 3000
        }
      ),
      Ok(None)
    );
    assert_eq!(planned(Edit::Crop, None), Ok(Planned::ZoomInFirst));
  }

  #[test]
  fn what_is_kept_is_what_the_screen_showed_and_not_a_square_of_the_zoom() {
    let Ok(twice) = Zoom::default().times(2.0);
    let Ok(twice_2) = framed(twice);
    let region = crop_region(
      &twice_2,
      Size {
        width: 4000,
        height: 3000,
      },
    );

    assert_eq!(
      region,
      Ok(Some(Region {
        from: Point { x: 800, y: 750 },
        size: Size {
          width: 2400,
          height: 1500
        }
      }))
    );
  }

  #[test]
  fn a_crop_never_reaches_past_an_edge_of_the_picture() -> Result<(), &'static str> {
    let Ok(close) = Zoom::default().times(8.0);
    let Ok(far) = close.panned(
      Point {
        x: -99_999.0,
        y: -99_999.0,
      },
      Size {
        width: 1280,
        height: 800,
      },
    );
    let Ok(far_2) = framed(far);
    let Ok(region) = crop_region(
      &far_2,
      Size {
        width: 4001,
        height: 2999,
      },
    );
    let kept = region.as_ref().ok_or("a zoomed picture keeps something")?;

    assert!(
      kept.from.x.within_limits_add(kept.size.width) <= 4001,
      "{region:?}"
    );
    assert!(
      kept.from.y.within_limits_add(kept.size.height) <= 2999,
      "{region:?}"
    );

    Ok(())
  }

  const A: [u8; 4] = [1, 1, 1, 255];
  const B: [u8; 4] = [2, 2, 2, 255];
  const C: [u8; 4] = [3, 3, 3, 255];
  const D: [u8; 4] = [4, 4, 4, 255];
  const E: [u8; 4] = [5, 5, 5, 255];
  const F: [u8; 4] = [6, 6, 6, 255];

  fn three_by_two() -> Result<Bitmap, Never> {
    Ok(Bitmap {
      size: Size {
        width: 3,
        height: 2,
      },
      bytes: [A, B, C, D, E, F].concat(),
    })
  }

  fn reads(size: (u32, u32), pixels: &[[u8; 4]]) -> Result<Bitmap, Never> {
    Ok(Bitmap {
      size: Size {
        width: size.0,
        height: size.1,
      },
      bytes: pixels.concat(),
    })
  }

  #[test]
  fn a_turn_to_the_right_puts_the_left_edge_along_the_top() {
    let Ok(picture) = three_by_two();

    assert_eq!(
      changed(&picture, Change::RotateRight),
      reads((2, 3), &[D, A, E, B, F, C])
    );
  }

  #[test]
  fn a_turn_to_the_left_puts_the_right_edge_along_the_top() {
    let Ok(picture) = three_by_two();

    assert_eq!(
      changed(&picture, Change::RotateLeft),
      reads((2, 3), &[C, F, B, E, A, D])
    );
  }

  #[test]
  fn a_flip_swaps_left_and_right_and_leaves_top_and_bottom() {
    let Ok(picture) = three_by_two();

    assert_eq!(
      changed(&picture, Change::Flip),
      reads((3, 2), &[C, B, A, F, E, D])
    );
  }

  #[test]
  fn a_crop_keeps_the_region_and_nothing_past_the_edge() {
    let Ok(picture) = three_by_two();
    let corner = Region {
      from: Point { x: 1, y: 1 },
      size: Size {
        width: 9,
        height: 9,
      },
    };

    assert_eq!(
      changed(&picture, Change::Crop(corner)),
      reads((2, 1), &[E, F])
    );
  }

  fn red(size: Size<u32>) -> Result<Vec<u8>, Never> {
    let Ok(area) = index(u64::from(size.width).within_limits_multiply(u64::from(size.height)));

    Ok([255, 0, 0, 255].repeat(area))
  }

  #[test]
  fn an_edit_is_a_new_file_and_the_picture_it_came_from_is_untouched()
  -> Result<(), Box<dyn Error>> {
    let folder = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("viewer-editing"),
    )?;
    let result = check_edits(&folder);
    LocalFiles::run(console_operating_system_atomic_writes::filesystem::remove_folder_tree(
      &folder,
    ))?;

    result
  }

  fn original_picture(folder: &Path) -> Result<PathBuf, Box<dyn Error>> {
    let at = folder.join("wide.png");
    let size = Size {
      width: 40,
      height: 20,
    };
    let Ok(rgba) = red(size);
    let png = console_core_portable_network_graphics_files::encoded(
      &console_core_portable_network_graphics_files::Picture { size, bytes: rgba },
    )?;

    LocalFiles::run(console_operating_system_atomic_writes::whole(&at, &png))?;

    Ok(at)
  }

  fn check_edits(folder: &Path) -> Result<(), Box<dyn Error>> {
    let at = original_picture(folder)?;
    check_original_and_copies(folder, &at)
  }

  fn check_original_and_copies(folder: &Path, at: &Path) -> Result<(), Box<dyn Error>> {
    let before = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read(at),
    )?;
    let Ok(cores) = console_operating_system_workers::Cores::one();
    let once = LocalEdits::run(saved(cores, at, Change::RotateRight))?;
    let twice = LocalEdits::run(saved(cores, at, Change::RotateRight))?;
    let after = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read(at),
    )?;
    let turned = edited_size(&once)?;

    assert_eq!(
      before, after,
      "the picture that was edited was written over"
    );
    assert_eq!(once, folder.join("wide edited.png"));
    assert_eq!(twice, folder.join("wide edited 2.png"));
    assert_eq!(
      turned,
      Size {
        width: 20,
        height: 40
      },
      "the turn was not written"
    );

    Ok(())
  }

  fn edited_size(once: &Path) -> Result<Size<u32>, Box<dyn Error>> {
    let written = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read(once),
    )?;
    let turned = console_core_portable_network_graphics_files::measured(&written)?;

    Ok(turned)
  }

  #[test]
  fn a_jpeg_comes_back_a_jpeg() -> Result<(), Box<dyn Error>> {
    let folder = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("viewer-editing-jpeg"),
    )?;
    let at = folder.join("beach.jpg");
    let size = Size {
      width: 32,
      height: 16,
    };
    let Ok(rgba) = red(size);
    let Ok(quality) = Quality::percent(90);
    let jpeg = console_core_joint_photographic_experts_group_files::encoded(
      &console_core_joint_photographic_experts_group_files::Picture { size, bytes: rgba },
      quality,
    )?;

    LocalFiles::run(console_operating_system_atomic_writes::whole(&at, &jpeg))?;

    let Ok(cores) = console_operating_system_workers::Cores::one();
    let into = LocalEdits::run(saved(cores, &at, Change::RotateLeft))?;
    let turned = prepare_turned(&folder, &into)?;

    assert_eq!(into, folder.join("beach edited.jpg"));
    assert_eq!(
      turned,
      Size {
        width: 16,
        height: 32
      }
    );

    Ok(())
  }

  #[cfg(test)]
  fn prepare_turned(folder: &PathBuf, into: &PathBuf) -> Result<Size<u32>, Box<dyn Error>> {
    let written = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read(into),
    )?;
    let turned = console_core_joint_photographic_experts_group_files::measured(&written)?;

    LocalFiles::run(console_operating_system_atomic_writes::filesystem::remove_folder_tree(
      folder,
    ))?;
    Ok(turned)
  }

  #[test]
  fn a_format_nothing_here_reads_is_refused_and_nothing_is_written() -> Result<(), Box<dyn Error>>
  {
    let folder = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
      console_operating_system_temporary_directories::fresh("viewer-editing-heic"),
    )?;
    let at = folder.join("phone.HEIC");

    LocalFiles::run(console_operating_system_atomic_writes::whole(
      &at,
      b"\0\0\0\x18ftypheic\0\0\0\0mif1heic",
    ))?;

    let Ok(cores) = console_operating_system_workers::Cores::one();
    let refused = LocalEdits::run(saved(cores, &at, Change::Flip));
    let listing = console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_directory(&folder),
    )?;
    let left = listing
      .map(|entry| entry.map(|entry_2| entry_2.path()))
      .collect::<Result<Vec<PathBuf>, std::io::Error>>();
    let left_2 = left?;

    LocalFiles::run(console_operating_system_atomic_writes::filesystem::remove_folder_tree(
      &folder,
    ))?;

    assert!(
      matches!(refused, Err(EditError::Unsupported(_))),
      "{refused:?}"
    );
    assert_eq!(left_2, vec![at], "something was written beside it");

    Ok(())
  }
}
