use console_manifest_migrations::history::{CRATE, DIRECTORY};
use console_development_rename::UNSAID;

#[test]
fn no_migration_still_says_its_reason_is_unwritten() -> Result<(), Box<dyn std::error::Error>> {
  let root = console_repository::LocalFiles::run(console_repository::root())?;
  let at = root.join(CRATE).join(DIRECTORY);
  let mut unsaid: Vec<String> = Vec::new();
  let migrations = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read_directory(&at),
  )?;

  for found in migrations.flatten() {
    let path = found.path();

    let said = match console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::read_text(&path),
    ) {
      Ok(said) => said,
      Err(_it_is_a_directory_or_worse) => continue,
    };

    unsaid.extend(said.find(UNSAID).map(|_| path.display().to_string()));
  }

  assert!(
    unsaid.is_empty(),
    "console-rename wrote these and no one said why they matter: {unsaid:?}\n\
         a migration argues for itself -- what reads the old name, what a person \
         sees with two of them, what a machine that misses this is left holding",
  );

  Ok(())
}
