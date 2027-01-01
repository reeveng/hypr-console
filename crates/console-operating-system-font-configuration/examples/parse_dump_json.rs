//! From the workspace root, run
//! `cargo run -p console-operating-system-font-configuration --features serde --example parse_dump_json -- --fixtures`
//! to regenerate the JSON beside the included fontconfig files.

#[cfg(feature = "serde")]
mod dump {
  use console_operating_system_atomic_writes::{LocalFiles, filesystem};
  use console_operating_system_font_configuration::{ConfigPart, parse_config_parts};
  use std::ffi::OsStr;
  use std::io;
  use std::path::{Path, PathBuf};

  type Failure = Box<dyn std::error::Error>;

  fn parse(path: &Path) -> Result<Vec<ConfigPart>, Failure> {
    let text = LocalFiles::run(filesystem::read_text(path))?;
    parse_config_parts(&text).map_err(Failure::from)
  }

  fn regenerate(directory: &Path) -> Result<(), Failure> {
    let mut paths = Vec::new();

    let entries = LocalFiles::run(filesystem::read_directory(directory))?;

    for entry in entries {
      let entry_2 = entry?;
      let path = entry_2.path();

      match path.extension().cmp(&Some(OsStr::new("conf"))) {
        core::cmp::Ordering::Equal => {
          paths.push(path);
        }
        core::cmp::Ordering::Less | core::cmp::Ordering::Greater => {}
      }
    }

    paths.sort();

    regenerate_with_paths(paths)
  }

  fn regenerate_with_paths(paths: Vec<PathBuf>) -> Result<(), Failure> {
    for path in paths {
      let write = || -> Result<(), Failure> {
        let parts = parse(&path)?;
        let mut output = serde_json::to_vec_pretty(&parts)?;
        output.push(b'\n');
        let mut destination = path.as_os_str().to_os_string();
        destination.push(".json");
        LocalFiles::run(console_operating_system_atomic_writes::whole(
          Path::new(&destination),
          &output,
        ))?;
        Ok(())
      };
      write().map_err(|fault| format!("{}: {fault}", path.display()))?;
      println!("Processed {}", path.display());
    }

    Ok(())
  }

  pub fn run() -> Result<(), Failure> {
    let mut args = std::env::args_os().skip(1);
    let usage = "usage: parse_dump_json <conf file path> | --fixtures [directory]";

    match args.next() {
      Some(first) => match (first.to_str(), args.next()) {
        (Some("--fixtures"), directory) => {
          let path = directory.map_or_else(
            || Path::new(env!("CARGO_MANIFEST_DIR")).join("test-conf/conf.d"),
            PathBuf::from,
          );

          run_directory(&mut args, usage, &path)?;
        }
        (_file, None) => {
          let path = Path::new(&first);
          let parts = parse(path).map_err(|fault| format!("{}: {fault}", path.display()))?;
          serde_json::to_writer(io::stdout().lock(), &parts)?;
        }
        (_file, Some(_extra)) => return Err(Box::<dyn std::error::Error>::from(usage)),
      },
      None => eprintln!("{usage}"),
    }

    Ok(())
  }

  fn run_directory(
    args: &mut std::iter::Skip<std::env::ArgsOs>,
    usage: &str,
    path: &PathBuf,
  ) -> Result<(), Failure> {
    match args.next() {
      Some(_extra) => return Err(Box::<dyn std::error::Error>::from(usage)),
      None => regenerate(path)?,
    }

    Ok(())
  }
}

#[cfg(feature = "serde")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
  dump::run()
}

#[cfg(not(feature = "serde"))]
fn main() {}
