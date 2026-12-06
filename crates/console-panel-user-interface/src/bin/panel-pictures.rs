//! Decode the pictures a list wants, once, into the one file it reads.
//!
//!     panel-pictures --side 32 /usr/share/icons/.../firefox.svg /usr/share/pixmaps/x.png
//!
//! Off the panel, like `files-thumbnails` and for the same reason: this is the work
//! that was making the menu slow to appear, and doing it where the panel draws
//! is doing it in the one place where nothing else can happen. The panel that
//! asks for it is already on the screen and goes on answering buttons; what
//! this is for is the next opening.
//!
//! The side is what the caller draws at, and it is half of what the picture is
//! called: the rows want one size and the home screen wants another, and the
//! same file at two sizes is two pictures. A run with no `--side` is the rows',
//! which is the size everything in this store was before there were two.
//!
//! What is asked for is decoded again whether or not the store already has it,
//! and everything else in the store whose file still exists is kept. So a
//! package that adds an application costs one rebuild of the pictures that
//! application's list wanted, and one that removes it leaves nothing behind.
//!
//! Two of these can run at once -- the books asking for their covers while the
//! menu asks for its icons -- and each writes the whole store. One that read
//! the store before decoding wrote back what was there when it began, and the
//! other's pictures were gone for good, because a list asks for a picture
//! once. So the store is read after the decoding, under a lock on a file beside
//! it, and held until it has been written again.
//!
//! Every picture asked for is decoded at once, one per core, through
//! `console_concurrency`: a list of sixty is sixty SVGs rasterised, none of them
//! reading another. The store is still written once, after the last of them.
//!
//! `console_panel_user_interface::pictures` is the file's shape, who reads it and why.

use console_core_arguments::{Command, Operands, Reason, ValidationError, read};
use console_core_atomic_writes::LocalFiles;
use console_core_geometry::Size;
use console_core_never::Never;
use console_core_number_conversion::fitted;
use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::path::Path;
use std::process::ExitCode;

use console_panel_user_interface::pictures::{self, Picture};
use console_panel_user_interface::strip::PICTURE;

const COMMAND: Command = Command {
  name: "panel-pictures",
  about: "decode each FILE at the side asked for into the one store every list reads",
  flags: &[pictures::SIDE],
  operands: Operands::Any("FILE"),
};

fn main() -> ExitCode {
  let words: Vec<String> = std::env::args().skip(1).collect();
  let Ok(asked) = request(&words);

  let (side, wanted) = match asked {
    Ok(asked_2) => asked_2,
    Err(refusal) => {
      let Ok(code) = refusal.print();

      return ExitCode::from(code);
    }
  };

  let Ok(cores) = console_operating_system_linux::Effect::run(
    console_operating_system_linux::cpu::cores(),
    &mut console_operating_system_linux::cpu::LocalTopology,
  );
  let every = console_concurrency::map(cores, &wanted, |of| decode(of, side));

  let every_3 = match every {
    Ok(every_2) => every_2,
    Err(fault) => {
      eprintln!("panel-pictures: {fault}");

      return ExitCode::FAILURE;
    }
  };

  let Ok(_held) = hold_store();
  let Ok(mut made) = load_store();

  for (of, drawn) in wanted.iter().zip(every_3) {
    let Ok(named) = pictures::key(of, side);
    let Ok(drawn_2) = drawn;

    match drawn_2 {
      Some(picture) => {
        made.insert(
          named.clone(),
          Picture {
            of: named,
            ..picture
          },
        );
      }
      None => {
        made.remove(&named);
      }
    }
  }

  let pictures: Vec<Picture> = made.into_values().collect();

  let Ok(written) = save_store(&pictures);

  match written {
    Written::Yes => ExitCode::SUCCESS,
    Written::No => ExitCode::FAILURE,
  }
}

fn request(
  words: &[String],
) -> Result<Result<(pictures::Side, Vec<String>), ValidationError>, Never> {
  let line = match read(&COMMAND, words) {
    Ok(line) => line,
    Err(refusal) => return Ok(Err(refusal)),
  };
  let Ok(rows) = fitted::<i32, u32>(PICTURE);

  let side = match line.parsed::<u32>(pictures::SIDE) {
    Ok(Some(pixels)) => pictures::Side(pixels),
    Ok(None) => pictures::Side(rows),
    Err(refusal) => return Ok(Err(refusal)),
  };
  let Ok(operands) = line.operands();

  Ok(
    match operands.len() {
      0 => {
        let Ok(refusal) = line.refusal(Reason::MissingOperands(vec!["FILE"]));

        Err(refusal)
      }
      1.. => Ok((side, operands.to_vec())),
    },
  )
}

fn hold_store() -> Result<Option<File>, Never> {
  let Ok(store) = pictures::store();

  let at = match store {
    Some(path) => path.with_extension("lock"),
    None => return Ok(None),
  };

  #[cfg_attr(
    dylint_lib = "explicit040_no_torn_write",
    allow(
      explicit040_no_torn_write,
      reason = "the lock, whose whole point is the open file and not its bytes, and a rename would hand the next maker a different file to take the lock on"
    )
  )]
  let opened = at
    .parent()
    .map(std::fs::create_dir_all)
    .transpose()
    .and_then(|_| {
      OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&at)
    });

  let handle = match opened {
    Ok(handle) => handle,
    Err(fault) => {
      eprintln!("panel-pictures: {}: {fault}", at.display());

      return Ok(None);
    }
  };

  Ok(
    match rustix::fs::flock(&handle, rustix::fs::FlockOperation::LockExclusive) {
      Ok(()) => Some(handle),
      Err(fault) => {
        eprintln!("panel-pictures: {}: {fault}", at.display());

        None
      }
    },
  )
}

fn load_store() -> Result<BTreeMap<String, Picture>, Never> {
  let Ok(store) = pictures::store();

  let store_3 = match store {
    Some(store_2) => store_2,
    None => return Ok(BTreeMap::new()),
  };

  let bytes = match console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::read(store_3),
  ) {
    Ok(bytes) => bytes,
    Err(_unreadable) => return Ok(BTreeMap::new()),
  };

  let index = match pictures::read(&bytes) {
    Ok(Some(index)) => index,
    Ok(None) | Err(_) => return Ok(BTreeMap::new()),
  };

  Ok(
    index
      .into_iter()
      .filter(|(named, _)| match pictures::parse_key(named) {
        Ok(Some((of, _))) => match std::fs::metadata(of) {
          Ok(_source_is_present) => true,
          Err(_source_cannot_be_read) => false,
        },
        Ok(None) | Err(_) => false,
      })
      .filter_map(|(of, found)| {
        let Ok(pixels) = found.pixels(&bytes);
        let pixels_2 = pixels?;

        Some((
          of.clone(),
          Picture {
            of,
            pixels: pixels_2,
          },
        ))
      })
      .collect(),
  )
}

fn decode(of: &str, side: pictures::Side) -> Result<Option<Picture>, Never> {
  let Ok(cores) = console_operating_system_linux::Effect::run(
    console_operating_system_linux::cpu::cores(),
    &mut console_operating_system_linux::cpu::LocalTopology,
  );
  let read = console_pictures::LocalPictureSources::run(console_pictures::decoded(
    cores,
    Path::new(of),
    Size {
      width: side.0,
      height: side.0,
    },
  ));

  let held = match read {
    Ok(Some(held)) => held,
    Ok(None) => return Ok(None),
    Err(why) => {
      eprintln!("panel-pictures: {of}: {why}");

      return Ok(None);
    }
  };

  Ok(Some(Picture {
    of: of.to_string(),
    pixels: held,
  }))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Written {
  Yes,
  No,
}

fn save_store(pictures: &[Picture]) -> Result<Written, Never> {
  let Ok(at) = pictures::store();

  let at_3 = match at {
    Some(at_2) => at_2,
    None => return Ok(Written::No),
  };

  let above = match at_3.parent() {
    Some(above) => above,
    None => return Ok(Written::No),
  };

  match LocalFiles::run(console_core_atomic_writes::filesystem::create_folders(
    above,
  )) {
    Ok(_) => {}
    Err(fault) => {
      eprintln!("panel-pictures: {}: {fault}", above.display());

      return Ok(Written::No);
    }
  }

  let Ok(said) = pictures::serialize(pictures);

  Ok(
    match LocalFiles::run(console_core_atomic_writes::whole(&at_3, &said)) {
      Ok(()) => Written::Yes,

      Err(fault) => {
        eprintln!("panel-pictures: {}: {fault}", at_3.display());

        Written::No
      }
    },
  )
}
