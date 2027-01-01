//! Dylint discovers examples in the current package. Build the lint first,
//! then run its fixtures from the Unix provider that owns the Rustix dependency.
//! Each lint runs these examples together in a single test process.
pub fn run(examples: impl FnOnce(&str)) -> std::io::Result<()> {
  let lint = env!("CARGO_PKG_NAME");
  let status = std::process::Command::new(env!("CARGO"))
    .args(["build", "--package", lint])
    .status()?;
  assert!(status.success(), "failed to build {lint}");
  let original = std::env::current_dir()?;
  std::env::set_current_dir("../unix-descriptor-examples")?;
  examples(lint);
  std::env::set_current_dir(original)
}
