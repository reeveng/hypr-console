use super::tests::{metadata, mkdir, symlink};
use super::*;

type Failure = Box<dyn std::error::Error>;
const OLD: &[u8; 6] = b"CALC\x01D";
const NEW: &[u8; 6] = b"CALC\x01S";

#[test]
fn a_scoped_file_retains_its_directory_and_refuses_symlinks() -> Result<(), Failure> {
  let owner = fixture()?;
  let directory = owner.join("calculator");
  let at = directory.join("number-format");
  let mut file = LocalFiles::run(ScopedFile::open(&at))?;
  ScopedFile::replace(OLD).run(&mut file)?;
  redirect(&directory, &owner.join("moved"))?;
  check_scoped_file(file, &at)?;
  owner.remove().map_err(Failure::from)
}

fn fixture() -> Result<filesystem::TemporaryPath, Failure> {
  let temporary = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
    console_operating_system_temporary_directories::private("calculator-scope"),
  )?;
  let folder = fixture_directory(&temporary)?;
  let Ok(owner) = filesystem::TemporaryPath::directory(folder, |_, fault| eprintln!("{fault}"));
  Ok(owner)
}

fn redirect(directory: &Path, moved: &Path) -> Result<(), Failure> {
  LocalFiles::run(rename_without_overwriting(directory, moved))?;
  mkdir(directory)?;
  symlink(
    &moved.join("number-format"),
    &directory.join("number-format"),
  )?;
  Ok(())
}

fn check_scoped_file(mut file: ScopedFile, at: &Path) -> Result<(), Failure> {
  let mut other = LocalFiles::run(ScopedFile::open(at))?;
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
  let linked = metadata(at)?;
  assert_eq!(after, Some(*NEW));
  assert_eq!(FileType::from_raw_mode(linked.st_mode), FileType::Symlink);

  Ok(())
}
