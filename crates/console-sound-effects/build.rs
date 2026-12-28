use console_core_external_programs::command_for;
use std::{env, ffi::OsString, io, path::PathBuf};

#[cfg_attr(
  dylint_lib = "explicit026_env_read_once",
  expect(
    explicit026_env_read_once,
    reason = "the native plugin build owns its C compiler selection and Cargo assigns its output directory"
  )
)]
fn main() -> io::Result<()> {
  println!("cargo:rerun-if-changed=meter/gain.c");
  println!("cargo:rerun-if-env-changed=CC");
  let out = env::var_os("OUT_DIR").ok_or(io::ErrorKind::NotFound)?;
  let compiler = match env::var_os("CC") {
    Some(configured) => configured,
    None => OsString::from("cc"),
  };
  let path = PathBuf::from(out).join("console-playback-gain.so");
  let Ok(mut command) = command_for(compiler);
  let status = console_program_lifetime::Effect::run(
    console_program_lifetime::wait_for_exit(),
    command
      .args([
        "-std=c11",
        "-O2",
        "-Wall",
        "-Wextra",
        "-Werror",
        "-fPIC",
        "-fvisibility=hidden",
        "-shared",
        "-o",
      ])
      .arg(path)
      .arg("meter/gain.c")
      .arg("-lm"),
  )?;

  main_code(status)
}

fn main_code(status: std::process::ExitStatus) -> io::Result<()> {
  match status.code() {
    Some(0) => Ok(()),
    Some(_) | None => Err(io::Error::other("could not build the playback gain meter")),
  }
}
