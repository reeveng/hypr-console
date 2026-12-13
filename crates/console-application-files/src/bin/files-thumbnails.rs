//! Make the pictures one folder's listing wants, and stop.
//!
//! Off the panel and not in it. A folder of two hundred photographs takes
//! seconds to work through, and a panel that did it where it draws would show
//! nothing at all until it was done. So the listing draws with whatever the
//! store already has, this runs behind it, and the panel draws again when it
//! ends.
//!
//! Every picture wanted is made at once, one per core, through
//! `console_concurrency`. None of them reads another, each is a decode of its
//! own, and a folder's worth made one after another was a folder's worth of
//! cores waiting.
//!
//! Once per thing, ever. What is made goes into the store every desktop shares,
//! so the second visit to a folder is the listing and the pictures together.

use console_core_atomic_writes::{Effect, LocalFiles};
use console_operating_system_processor_budget_local::{SystemProcessorBudget, cores};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use console_application_files::listing::Worth;
use console_application_files::thumbnails;
use console_content_types::{MimeType, Table};
use console_core_arguments::{Command, Operands, ValidationError, read};
use console_core_never::Never;
use console_core_places::Base;
use console_core_places::LocalPlaces;
use console_film_decoding::LocalFilmFiles;
use console_pictures::LocalPictureSources;

const FOLDER: [&str; 1] = ["FOLDER"];

const COMMAND: Command = Command {
  name: "files-thumbnails",
  about: "make the pictures one folder's listing wants, and stop",
  flags: &[],
  operands: Operands::Named(&FOLDER),
};

fn folder(words: &[String]) -> Result<String, ValidationError> {
  let read = read(&COMMAND, words);
  let line = read?;
  let operands = line.exactly(FOLDER);
  let [folder] = operands?;

  Ok(folder.clone())
}

fn main() -> ExitCode {
  let words: Vec<String> = std::env::args().skip(1).collect();
  let Ok(code) =
    console_core_arguments::run_main(&COMMAND, &words, folder, |folder| make(&folder));

  code
}

fn make(folder: &str) -> Result<(), Never> {
  let Ok(cache) = LocalPlaces::run(Base::Cache.user());

  let cache_3 = match cache {
    Some(cache_2) => cache_2,
    None => {
      eprintln!("files-thumbnails: no home, so there is nowhere to keep a picture");

      return Ok(());
    }
  };

  let Ok(store) = thumbnails::store(&cache_3);

  match LocalFiles::run(console_core_atomic_writes::filesystem::create_folders(
    &store,
  )) {
    Ok(()) => {}
    Err(fault) => {
      eprintln!(
        "files-thumbnails: {}: making the store the pictures go in: {fault}",
        store.display()
      );

      return Ok(());
    }
  }

  let Ok(wanting) = wanting(Path::new(&folder), &store);

  let Ok(cores) = SystemProcessorBudget::run(cores());
  let every = console_concurrency::for_each(cores, &wanting, |(thing, kind)| {
    make_thumbnail(thing, kind, &store)
  });

  match every {
    Ok(_every_one_tried) => {}
    Err(fault) => eprintln!("files-thumbnails: {fault}"),
  }

  Ok(())
}

fn wanting(folder: &Path, store: &Path) -> Result<Vec<(PathBuf, MimeType)>, Never> {
  let kinds = match LocalFiles::run(Table::here()) {
    Ok(kinds) => kinds,
    Err(why) => {
      eprintln!("files-thumbnails: nothing says what a file is: {why}");

      Table::default()
    }
  };

  let children = match console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::read_directory(folder),
  ) {
    Ok(children) => children,
    Err(_nothing_to_walk) => return Ok(Vec::new()),
  };

  let mut wanting: Vec<(PathBuf, MimeType)> = Vec::new();

  for about in children.flatten() {
    let path = about.path();
    let Ok(detected) = console_content_types::mime_at(&kinds, &path);
    let mime = match detected {
      Some(mime) => mime,
      None => continue,
    };

    let location = match LocalFiles::run(console_core_atomic_writes::filesystem::metadata(&path))
    {
      Ok(metadata) => console_application_files::places::Is::from(metadata.is_dir()),
      Err(_unavailable) => console_application_files::places::Is::AFile,
    };

    match location {
      console_application_files::places::Is::AFolder => continue,
      console_application_files::places::Is::AFile => {}
    }

    match Worth::of_mime(mime) {
      Ok(Worth::APicture) => {}
      Ok(Worth::ItsNameAlone) => continue,
    }

    match LocalFiles::run(thumbnails::find_thumbnail(store, &path)) {
      Ok(Some(_existing_thumbnail)) => {}
      Ok(None) => wanting.push((path, mime.clone())),
    }
  }

  Ok(wanting)
}

fn make_thumbnail(thing: &Path, kind: &MimeType, store: &Path) -> Result<(), Never> {
  let Ok(address) = LocalFiles::run(thumbnails::address(thing));

  let address_3 = match address {
    Some(address_2) => address_2,
    None => return Ok(()),
  };

  let kept = thumbnails::of(store, &address_3)?;

  let kept_3 = match kept {
    Some(kept_2) => kept_2,
    None => return Ok(()),
  };

  let Ok(changed) = changed_at(thing);
  let stamp = thumbnails::Stamp {
    address: &address_3,
    changed: &changed,
  };
  let Ok(cores) = console_concurrency::Cores::one();
  let made = thumbnails::drawn(cores, thing, kind, Some(stamp));
  let png = match made.run(&mut (LocalFilmFiles, LocalPictureSources)) {
    Ok(Some(png)) => png,
    Ok(None) => return Ok(()),
    Err(fault) => {
      eprintln!("files-thumbnails: {}: {fault}", thing.display());

      return Ok(());
    }
  };

  match LocalFiles::run(console_core_atomic_writes::whole(&kept_3, &png)) {
    Ok(()) => {}
    Err(fault) => eprintln!(
      "files-thumbnails: {}: writing the picture: {fault}",
      kept_3.display()
    ),
  }

  Ok(())
}

fn changed_at(thing: &Path) -> Result<String, Never> {
  let about = match LocalFiles::run(console_core_atomic_writes::filesystem::metadata(&thing)) {
    Ok(about) => about,
    Err(_unreadable) => return Ok(String::new()),
  };

  let when = match about.modified() {
    Ok(when) => when,
    Err(_unstamped) => return Ok(String::new()),
  };

  let since = match when.duration_since(std::time::UNIX_EPOCH) {
    Ok(since) => since,
    Err(_the_clock_is_before_the_epoch) => return Ok(String::new()),
  };

  Ok(since.as_secs().to_string())
}
