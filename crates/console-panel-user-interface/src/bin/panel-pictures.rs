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
//! `console_operating_system_workers`: a list of sixty is sixty SVGs rasterised, none of them
//! reading another. The store is still written once, after the last of them.
//!
//! `console_panel_user_interface::pictures` is the file's shape, who reads it and why.

use console_core_arguments::{Command, Operands, Reason, ValidationError, read};
use console_core_geometry::Size;
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_operating_system::processor_budget::{SystemProcessorBudget, cores};
use console_operating_system_atomic_writes::{Effect, LocalFiles, filesystem};
use std::collections::BTreeMap;
use std::fs::File;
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

  let Ok(written) = generate(side, &wanted);

  match written {
    Written::Yes => ExitCode::SUCCESS,
    Written::No => ExitCode::FAILURE,
  }
}

fn generate(side: pictures::Side, wanted: &[String]) -> Result<Written, Never> {
  let Ok(cores) = SystemProcessorBudget::run(cores());
  let every = cores.run(console_operating_system_workers::map(wanted, |of| {
    decode(of, side)
  }));

  match every {
    Ok(decoded) => update_store(side, wanted, decoded),
    Err(fault) => {
      eprintln!("panel-pictures: {fault}");
      Ok(Written::No)
    }
  }
}

fn update_store(
  side: pictures::Side,
  wanted: &[String],
  decoded: Vec<Result<Option<Picture>, Never>>,
) -> Result<Written, Never> {
  let Ok(_held) = hold_store();
  let Ok(mut made) = load_store();

  for (of, drawn) in wanted.iter().zip(decoded) {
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

  save_store(&pictures)
}

fn request(
  words: &[String],
) -> Result<Result<(pictures::Side, Vec<String>), ValidationError>, Never> {
  let line = match read(&COMMAND, words) {
    Ok(line) => line,
    Err(refusal) => return Ok(Err(refusal)),
  };
  request_with_line(&line)
}

fn request_with_line(
  line: &console_core_arguments::CommandLine<console_core_arguments::NoSubcommand>,
) -> Result<Result<(pictures::Side, Vec<String>), ValidationError>, Never> {
  let Ok(rows) = fitted::<i32, u32>(PICTURE);

  let side = match line.parsed::<u32>(pictures::SIDE) {
    Ok(Some(pixels)) => pictures::Side(pixels),
    Ok(None) => pictures::Side(rows),
    Err(refusal) => return Ok(Err(refusal)),
  };
  let Ok(operands) = line.operands();

  Ok(match operands.len() {
    0 => {
      let Ok(refusal) = line.refusal(Reason::MissingOperands(vec!["FILE"]));

      Err(refusal)
    }
    1.. => Ok((side, operands.to_vec())),
  })
}

fn hold_store() -> Result<Option<File>, Never> {
  let Ok(store) = pictures::store();

  let at = match store {
    Some(path) => path.with_extension("lock"),
    None => return Ok(None),
  };

  hold_store_opened(&at)
}

fn hold_store_opened(at: &std::path::PathBuf) -> Result<Option<File>, Never> {
  let opened = at
    .parent()
    .map(|parent| LocalFiles::run(filesystem::create_folders(parent)))
    .transpose()
    .and_then(|_| {
      LocalFiles::run(filesystem::open_lock_record(
        at,
        filesystem::LockRecord::CreateIfMissing,
      ))
    });

  let handle = match opened {
    Ok(handle) => handle,
    Err(fault) => {
      eprintln!("panel-pictures: {}: {fault}", at.display());

      return Ok(None);
    }
  };

  Ok(match filesystem::lock().run(&mut &handle) {
    Ok(()) => Some(handle),
    Err(fault) => {
      eprintln!("panel-pictures: {}: {fault}", at.display());

      None
    }
  })
}

fn load_store() -> Result<BTreeMap<String, Picture>, Never> {
  let Ok(store) = pictures::store();

  let store_3 = match store {
    Some(store_2) => store_2,
    None => return Ok(BTreeMap::new()),
  };

  let bytes = match console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read(store_3),
  ) {
    Ok(bytes) => bytes,
    Err(_unreadable) => return Ok(BTreeMap::new()),
  };

  existing_pictures(&bytes)
}

fn existing_pictures(bytes: &[u8]) -> Result<BTreeMap<String, Picture>, Never> {
  let Ok(stored) = pictures::read(bytes);
  let index = match stored {
    Some(entries) => entries,
    None => return Ok(BTreeMap::new()),
  };

  Ok(
    index
      .into_iter()
      .reject(|(named, _)| {
        let Ok(source) = existing_source(named);
        source.is_none()
      })
      .flat_map(|(of, found)| {
        let Ok(available) = found.pixels(bytes);
        available.map(|pixels| (of.clone(), Picture { of, pixels }))
      })
      .collect(),
  )
}

fn existing_source(named: &str) -> Result<Option<&str>, Never> {
  let Ok(parsed) = pictures::parse_key(named);
  let source = match parsed {
    Some((of, _)) => of,
    None => return Ok(None),
  };

  Ok(match LocalFiles::run(filesystem::metadata(source)) {
    Ok(_source_is_present) => Some(source),
    Err(_source_cannot_be_read) => None,
  })
}

fn decode(of: &str, side: pictures::Side) -> Result<Option<Picture>, Never> {
  let Ok(cores) = SystemProcessorBudget::run(cores());
  let read = console_media_pictures::LocalPictureSources::run(console_media_pictures::decoded(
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

  save_serialize(pictures, &at_3, above)
}

fn save_serialize(
  pictures: &[Picture],
  at_3: &std::path::PathBuf,
  above: &Path,
) -> Result<Written, Never> {
  match LocalFiles::run(console_operating_system_atomic_writes::filesystem::create_folders(above))
  {
    Ok(_) => {}
    Err(fault) => {
      eprintln!("panel-pictures: {}: {fault}", above.display());

      return Ok(Written::No);
    }
  }

  let Ok(said) = pictures::serialize(pictures);

  Ok(
    match LocalFiles::run(console_operating_system_atomic_writes::whole(at_3, &said)) {
      Ok(()) => Written::Yes,

      Err(fault) => {
        eprintln!("panel-pictures: {}: {fault}", at_3.display());

        Written::No
      }
    },
  )
}
