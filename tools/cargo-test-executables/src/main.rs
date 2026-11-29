use std::error::Error;
use std::io::{self, BufRead, Write};
use std::process::ExitCode;

use serde::Deserialize;

#[derive(Deserialize)]
#[serde(tag = "reason", rename_all = "kebab-case")]
enum Message {
  CompilerArtifact {
    profile: Profile,
    executable: Option<String>,
  },
  CompilerMessage {
    message: Diagnostic,
  },
  #[serde(other)]
  Other,
}

#[derive(Deserialize)]
struct Profile {
  test: bool,
}

#[derive(Deserialize)]
struct Diagnostic {
  rendered: Option<String>,
}

fn extract(
  input: impl BufRead,
  mut paths: impl Write,
  mut diagnostics: impl Write,
) -> Result<(), Box<dyn Error>> {
  for line in input.lines() {
    let line = line?;
    let message = serde_json::from_str::<Message>(&line)?;

    match message {
      Message::CompilerArtifact {
        profile: Profile { test: true },
        executable: Some(path),
      } => writeln!(paths, "{path}")?,
      Message::CompilerMessage {
        message: Diagnostic {
          rendered: Some(text),
        },
      } => diagnostics.write_all(text.as_bytes())?,
      Message::CompilerArtifact { .. } | Message::CompilerMessage { .. } | Message::Other => {}
    }
  }

  paths.flush()?;
  diagnostics.flush()?;

  Ok(())
}

fn main() -> ExitCode {
  match extract(io::stdin().lock(), io::stdout().lock(), io::stderr().lock()) {
    Ok(()) => ExitCode::SUCCESS,
    Err(fault) => {
      eprintln!("console-cargo-test-executables: {fault}");
      ExitCode::FAILURE
    }
  }
}
