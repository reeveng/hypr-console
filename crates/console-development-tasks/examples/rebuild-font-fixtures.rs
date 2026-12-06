use console_core_atomic_writes::LocalFiles;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use console_concurrency::for_each;
use console_core_external_programs::Program;
use console_core_never::Never;

type Failure = Box<dyn std::error::Error + Send + Sync>;
const HELP: &str = "rebuild-font-fixtures [--venv PATH]";

fn main() -> ExitCode {
  let words: Vec<_> = std::env::args_os().skip(1).collect();
  let venv = match words.as_slice() {
    [] => None,
    [help] => match help.to_str() {
      Some("--help" | "-h") => {
        println!("{HELP}");

        return ExitCode::SUCCESS;
      }
      Some(_) | None => {
        eprintln!("{HELP}");

        return ExitCode::from(2);
      }
    },
    [option, path] => match option.to_str() {
      Some("--venv") => Some(PathBuf::from(path)),
      Some(_) | None => {
        eprintln!("{HELP}");

        return ExitCode::from(2);
      }
    },
    [_, _, _, ..] => {
      eprintln!("{HELP}");

      return ExitCode::from(2);
    }
  };

  match rebuild(venv.as_deref()) {
    Ok(()) => ExitCode::SUCCESS,
    Err(fault) => {
      eprintln!("rebuild-font-fixtures: {fault}");
      ExitCode::FAILURE
    }
  }
}

fn checked(command: &mut Command) -> Result<(), Failure> {
  let status =
    console_program_lifetime::Effect::run(console_program_lifetime::wait_for_exit(), command)?;

  match status.success().then_some(()) {
    Some(()) => Ok(()),
    None => Err(Box::new(io::Error::other(format!(
      "{command:?} exited with {status}"
    )))),
  }
}

fn prepare(venv: &Path, data: &Path) -> Result<(), Failure> {
  let python = venv.join("bin/python");
  let created = match console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::metadata(&python),
  ) {
    Ok(file) => file.is_file().then_some(()),
    Err(fault) => match (fault.kind() == io::ErrorKind::NotFound).then_some(()) {
      Some(()) => None,
      None => return Err(Box::new(fault)),
    },
  };

  match created {
    Some(()) => {}
    None => {
      let Ok(mut initializer) = Program::Python3.command();
      checked(initializer.args(["-m", "venv"]).arg(venv))?;
    }
  }

  checked(
    Command::new(python)
      .args(["-m", "pip", "install", "-r"])
      .arg(data.join("requirements.txt")),
  )
}

#[derive(Clone, Copy)]
enum Source {
  Ttx,
  Features,
}

impl Source {
  fn extension(self) -> Result<&'static str, Never> {
    Ok(match self {
      Self::Ttx => "ttx",
      Self::Features => "fea",
    })
  }
}

struct Job {
  kind: Source,
  path: PathBuf,
  output: PathBuf,
}

fn jobs(data: &Path) -> Result<Vec<Job>, Failure> {
  let mut jobs = Vec::new();

  for kind in [Source::Ttx, Source::Features] {
    let Ok(extension) = kind.extension();
    let from = match kind {
      Source::Ttx => data.join("ttx"),
      Source::Features => data.join("fea"),
    };
    let entries = console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::read_directory(from),
    )?;

    for item in entries {
      let entry = item?;
      let path = entry.path();

      match (path.extension().and_then(|suffix| suffix.to_str()) == Some(extension)).then_some(())
      {
        Some(()) => {
          let filename = path.file_name().ok_or("source has no filename")?;
          let output = Path::new(filename).with_extension("ttf");
          jobs.push(Job { kind, path, output });
        }
        None => {}
      }
    }
  }

  jobs.sort_by(|left, right| left.output.cmp(&right.output));

  for pair in jobs.windows(2) {
    match pair {
      [first, second] => match (first.output == second.output).then_some(()) {
        Some(()) => {
          return Err(Box::new(io::Error::other(
            "two font sources produce the same output name",
          )));
        }
        None => {}
      },
      _ => {}
    }
  }

  Ok(jobs)
}

#[cfg_attr(
  dylint_lib = "explicit086_no_climbing_join",
  expect(
    explicit086_no_climbing_join,
    reason = "jobs store the file name from a directory entry with a fixed ttf extension"
  )
)]
fn generate(job: &Job, data: &Path, scratch: &Path, venv: &Path) -> Result<(), Failure> {
  let output = scratch.join("ttf").join(&job.output);

  match job.kind {
    Source::Ttx => {
      checked(
        Command::new(venv.join("bin/ttx"))
          .args(["--no-recalc-timestamp", "-b", "-o"])
          .arg(&output)
          .arg(&job.path),
      )?;
      checked(
        Command::new(venv.join("bin/python"))
          .arg(data.join("extract_glyphs.py"))
          .arg(output),
      )?;
    }
    Source::Features => checked(
      Command::new(venv.join("bin/python"))
        .arg(data.join("compile_fea.py"))
        .arg(&job.path)
        .arg(output),
    )?,
  }

  Ok(())
}

#[cfg_attr(
  dylint_lib = "explicit086_no_climbing_join",
  expect(
    explicit086_no_climbing_join,
    reason = "DirEntry::file_name returns one component from the private staging directory"
  )
)]
fn publish(from: &Path, to: &Path) -> Result<(), Failure> {
  let entries = console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::read_directory(from),
  )?;

  for item in entries {
    let entry = item?;
    let bytes = console_core_atomic_writes::LocalFiles::run(
      console_core_atomic_writes::filesystem::read(entry.path()),
    )?;
    LocalFiles::run(console_core_atomic_writes::whole(
      &to.join(entry.file_name()),
      &bytes,
    ))
    .map_err(io::Error::other)?;
  }

  Ok(())
}

fn rebuild(venv: Option<&Path>) -> Result<(), Failure> {
  let Ok(workspace) = console_repository::LocalFiles::run(console_repository::above(Path::new(
    env!("CARGO_MANIFEST_DIR"),
  )));
  let root = workspace.ok_or("the fixture tool is outside the source checkout")?;
  let data = root.join("crates/console-core-font-fixtures/test_data");
  let Ok(configured) = console_core_temporary_directories::LocalTemporaryDirectories::run(
    console_core_temporary_directories::configured_root(),
  );
  let work = match configured {
    Some(path) => path.join("builds/legion-go-font-fixtures"),
    None => root.join("target/font-fixtures"),
  };
  LocalFiles::run(console_core_atomic_writes::filesystem::create_folders(
    &work,
  ))?;
  let default_venv = work.join("venv");
  let environment = match venv {
    Some(path) => path,
    None => default_venv.as_path(),
  };
  prepare(environment, &data)?;
  let scratch = console_core_temporary_directories::LocalTemporaryDirectories::run(
    console_core_temporary_directories::private_under(&work, "font-fixtures"),
  )?;
  console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::create_directory(scratch.join("ttf")),
  )?;
  console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::create_directory(scratch.join("extracted")),
  )?;
  let jobs = jobs(&data)?;
  let Ok(cores) = console_operating_system_linux::Effect::run(
    console_operating_system_linux::cpu::cores(),
    &mut console_operating_system_linux::cpu::LocalTopology,
  );
  let generated = for_each(cores, &jobs, |job| {
    generate(job, &data, &scratch, environment)
  })?;

  for result in generated {
    result?;
  }

  publish(&scratch.join("ttf"), &data.join("ttf"))?;
  publish(&scratch.join("extracted"), &data.join("extracted"))?;
  LocalFiles::run(console_core_atomic_writes::filesystem::remove_folder_tree(
    scratch,
  ))?;

  Ok(())
}
