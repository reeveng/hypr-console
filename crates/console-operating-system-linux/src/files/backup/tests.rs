use super::*;
use console_operating_system_temporary_directories::{LocalTemporaryDirectories, private};
use std::fs;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn with_drive(run: impl FnOnce(&Environment, &Directory, &Path) -> Result<()>) -> Result<()> {
  let temp = LocalTemporaryDirectories::run(private("drive"))?;
  let home = temp.join("home");
  let drive = temp.join("media");
  fs::create_dir_all(home.join("Documents"))?;
  fs::write(home.join("Documents/x"), b"personal")?;
  fs::create_dir(&drive)?;
  let result = run(
    &Environment::open(&home)?,
    &Directory::open(&drive)?,
    &drive,
  );
  fs::remove_dir_all(&temp)?;
  result
}

#[test]
fn a_partial_write_never_replaces_the_last_verified_generation() -> Result<()> {
  with_drive(|home, directory, path| {
    let archive = path.join("working");
    let saved = home.backup(&archive)?;
    for kind in [
      io::ErrorKind::StorageFull,
      io::ErrorKind::NotConnected,
      io::ErrorKind::Interrupted,
    ] {
      let result = write_generation(directory, Path::new("next"), |output| {
        output.write_all(b"partial bytes")?;
        Err(kind.into())
      });
      assert_eq!(result.map_err(|error| error.kind()), Err(kind));
      assert_eq!(fs::read_dir(path)?.count(), 1);
      assert_eq!(Archive::open(&archive)?.verify()?, saved);
    }
    Ok(())
  })
}

#[test]
fn scheduled_generations_are_verified_once_per_day_and_refuse_a_different_drive() -> Result<()> {
  with_drive(|home, directory, path| {
    let id = [1; 16];
    let marker = path.join(format!(".console-backup-drive-{}", documents::hex(&id)));
    assert!(home.enroll(path).is_err());
    assert!(home.daily(directory, &id, 0).is_err());
    fs::write(&marker, id)?;
    let first = home.daily(directory, &id, 0)?;
    fs::write(home.path.join("Documents/x"), b"edited")?;
    assert_eq!(home.daily(directory, &id, 86399)?, first);
    fs::write(&marker, [2; 16])?;
    assert!(home.daily(directory, &id, 86400).is_err());
    fs::write(&marker, id)?;
    let (name, second) = home.daily(directory, &id, 86400)?;
    assert_ne!(second, first.1);
    fs::write(path.join(name), b"bad")?;
    assert!(home.daily(directory, &id, 86401).is_err());
    assert_eq!(Archive::open(&path.join(first.0))?.verify()?, first.1);
    Ok(())
  })
}

#[test]
fn a_valid_checksum_does_not_authorize_an_out_of_scope_restore() -> Result<()> {
  with_drive(|home, _, drive| {
    let archive = drive.join("invalid");
    let path = b"Documents/../outside";
    let length = u16::try_from(path.len())?;
    let data = [
      b"COSHOME1".as_slice(),
      &length.to_le_bytes(),
      path,
      &1_u64.to_le_bytes(),
      b"x\0\0",
    ]
    .concat();
    store(&archive, &data)?;
    let new = home.path.with_file_name("new");
    assert!(recover(&archive, &new, Selection::FreshInstallation).is_err());
    assert!(!new.exists());
    assert!(!home.path.with_file_name("outside").exists());
    Ok(())
  })
}

#[test]
fn revoked_after_readback_or_interrupted_after_save_publication() -> Result<()> {
  with_drive(|home, directory, path| {
    let deny = || Err(io::Error::from(io::ErrorKind::PermissionDenied));
    let refused = home.capture(directory, Path::new("revoked"), &deny);
    assert_eq!(
      refused.map_err(|error| error.kind()),
      Err(io::ErrorKind::PermissionDenied)
    );
    assert_eq!(fs::read_dir(path)?.count(), 0);
    let name = Path::new("Documents/x");
    let base = home.version(name)?;
    home.checkpoint(name, &base, b"saved")?;
    assert!(home.checkpoint(name, &base, b"late edit").is_err());
    // Simulate process loss after atomic replacement and before draft retirement.
    fs::write(home.path.join(name), b"saved")?;
    let original = fs::metadata(home.path.join(name))?.ino();
    home.resume(name)?;
    assert_eq!(original, fs::metadata(home.path.join(name))?.ino());
    assert_eq!(home.read(name)?, b"saved");
    assert!(home.resume(name).is_err());
    Ok(())
  })
}

#[test]
fn revoked_writer_cannot_remove_a_replacement_at_the_staging_name() -> Result<()> {
  with_drive(|home, directory, path| {
    let replace = || {
      let entry = fs::read_dir(path)?.next().ok_or(INVALID)??;
      fs::rename(entry.path(), path.join("quarantined"))?;
      let mut other = directory.create(Path::new(&entry.file_name()))?;
      other.write_all(b"replacement")?;
      Err(io::Error::from(io::ErrorKind::PermissionDenied))
    };
    let refused = home.capture(directory, Path::new("revoked"), &replace);
    assert_eq!(
      refused.map_err(|error| error.kind()),
      Err(io::ErrorKind::PermissionDenied)
    );
    assert_eq!(fs::read_dir(path)?.count(), 2);
    assert!(!path.join("revoked").exists());
    Ok(())
  })
}

#[test]
fn edits_between_the_last_read_and_publication_survive_with_the_draft() -> Result<()> {
  for replace in [false, true] {
    with_drive(|home, _, _| {
      let name = Path::new("Documents/x");
      let live = home.path.join(name);
      let base = home.version(name)?;
      home.checkpoint(name, &base, b"draft")?;
      let result = home.resume_with(name, |history, slot, directory, leaf| {
        if replace {
          let other = live.with_extension("editor");
          fs::write(&other, b"outside")?;
          fs::rename(other, &live)?;
        } else {
          fs::write(&live, b"outside")?;
        }
        history.place(slot, directory, leaf, Placement::Exchange)
      });
      assert!(result.is_err());
      assert_eq!(home.read(name)?, b"outside");
      assert!(home.resume(name).is_err());
      assert_eq!(home.read(name)?, b"outside");
      let external = home.version(name)?;
      fs::write(&live, b"personal")?;
      home.resume(name)?;
      assert_eq!(home.read(name)?, b"draft");
      home.revert(name, &external)?;
      assert_eq!(home.read(name)?, b"outside");
      Ok(())
    })?;
  }
  Ok(())
}

#[test]
fn a_deleted_document_is_not_recreated_by_a_racing_save() -> Result<()> {
  with_drive(|home, _, _| {
    let name = Path::new("Documents/x");
    let base = home.version(name)?;
    home.checkpoint(name, &base, b"draft")?;
    let result = home.resume_with(name, |history, slot, directory, leaf| {
      fs::remove_file(home.path.join(name))?;
      history.place(slot, directory, leaf, Placement::Exchange)
    });
    assert!(result.is_err());
    assert!(!home.path.join(name).exists());
    fs::write(home.path.join(name), b"personal")?;
    home.resume(name)?;
    assert_eq!(home.read(name)?, b"draft");
    Ok(())
  })
}

#[test]
fn uncertain_exchange_retains_an_unexpected_preimage_even_when_the_draft_is_live() -> Result<()> {
  with_drive(|home, _, _| {
    let name = Path::new("Documents/x");
    let base = home.version(name)?;
    home.checkpoint(name, &base, b"draft")?;
    let result = home.resume_with(name, |history, slot, directory, leaf| {
      fs::write(home.path.join(name), b"outside")?;
      history.place(slot, directory, leaf, Placement::Exchange)?;
      Err(io::ErrorKind::Interrupted.into())
    });
    assert!(result.is_err());
    assert_eq!(home.read(name)?, b"draft");
    assert!(home.resume(name).is_err());
    let Ok(digest) = sha256::of(b"Documents/x");
    let folder = home
      .path
      .join(".local/share/console/document-history")
      .join(documents::hex(&digest));
    let saved = folder.join("exchange");
    assert_eq!(fs::read(&saved)?, b"outside");
    fs::rename(saved, home.path.join("Documents/recovered"))?;
    home.resume(name)?;
    assert_eq!(home.read(name)?, b"draft");
    Ok(())
  })
}
