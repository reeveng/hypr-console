mod recipes;
mod release;

use std::process::ExitCode;

fn main() -> ExitCode {
  let words: Vec<String> = std::env::args().skip(1).collect();

  let Ok(code) = dispatch(&words);
  code
}

fn dispatch(words: &[String]) -> Result<ExitCode, console_core_never::Never> {
  let (mode, rest) = match words.split_first() {
    Some((name, rest)) => (name.as_str(), rest),
    None => ("", words),
  };

  match mode {
    "publish" => release::publish_main(rest),
    "release-tag" => release::tag_main(rest),
    _ => recipe(words),
  }
}

fn recipe(words: &[String]) -> Result<ExitCode, console_core_never::Never> {
  Ok(match recipes::run(words) {
    Ok(()) => ExitCode::SUCCESS,
    Err(fault) => {
      eprintln!("just: {fault}");
      let Ok(code) = recipes::exit_code(&fault);
      code
    }
  })
}
