use super::tests::{metadata, mkdir, symlink};
use super::*;

type Failure = Box<dyn std::error::Error>;
const OLD: &[u8; 6] = b"CALC\x01D";
const NEW: &[u8; 6] = b"CALC\x01S";

#[test]
fn a_scoped_file_retains_its_directory_and_refuses_symlinks() -> Result<(), Failure> {
  let temporary = console_core_temporary_directories::LocalTemporaryDirectories::run(
    console_core_temporary_directories::private("calculator-scope"),
  )?;
  let folder = fixture_directory(&temporary)?;
  let directory = folder.join("calculator");
  let at = directory.join("number-format");
  let mut file = LocalFiles::run(ScopedFile::open(&at))?;
  ScopedFile::replace(OLD).run(&mut file)?;
  let moved = folder.join("moved");
  LocalFiles::run(rename_without_overwriting(&directory, &moved))?;
  mkdir(&directory)?;
  let original = moved.join("number-format");
  symlink(&original, &at)?;
  let mut other = LocalFiles::run(ScopedFile::open(&at))?;
  assert!(matches!(
    ScopedFile::read::<6>().run(&mut other),
    Err(_symlink)
  ));
  assert!(matches!(
    ScopedFile::replace(NEW).run(&mut other),
    Err(Unwritten::Keeping(..))
  ));
  let before = ScopedFile::read().run(&mut file)?;
  assert_eq!(before, Some(*OLD));

  ScopedFile::replace(NEW).run(&mut file)?;
  let after = ScopedFile::read().run(&mut file)?;
  let linked = metadata(&at)?;
  assert_eq!(after, Some(*NEW));
  assert_eq!(FileType::from_raw_mode(linked.st_mode), FileType::Symlink);

  LocalFiles::run(gone(&at))?;
  LocalFiles::run(gone(&original))?;
  remove_directory(&directory)?;
  remove_directory(&moved)?;
  remove_directory(&folder)?;
  Ok(())
}

fn remove_directory(at: &Path) -> io::Result<()> {
  let target = Location::new(at)?;

  rustix::fs::unlinkat(
    &target.directory,
    &target.name,
    rustix::fs::AtFlags::REMOVEDIR,
  )
  .map_err(io::Error::from)
}
