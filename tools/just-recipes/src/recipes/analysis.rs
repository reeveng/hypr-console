use super::{Program, checked, environment, output, require_file};
use console_core_iteration::reject::*;
use console_core_never::Never;
use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

fn sibling(common: &Path) -> io::Result<PathBuf> {
  common
    .parent()
    .and_then(Path::parent)
    .map(|projects| projects.join("code-analysis"))
    .ok_or_else(|| {
      io::Error::other("cannot locate the main checkout from Git's common directory")
    })
}

fn checkout() -> io::Result<PathBuf> {
  let Ok(configured) = environment("CODE_ANALYSIS_ROOT");

  match configured.reject(|path| path.is_empty()) {
    Some(root) => Ok(root.into()),
    None => {
      let Ok(mut git) = super::command(Program::Git);
      let path = output(git.args(["rev-parse", "--path-format=absolute", "--git-common-dir"]))?;
      let common = String::from_utf8(path).map_err(io::Error::other)?;
      sibling(Path::new(common.trim_end()))
    }
  }
}

struct Analysis {
  justfile: PathBuf,
  workspace: PathBuf,
}

impl Analysis {
  fn discover() -> io::Result<Self> {
    let root = checkout()?;
    let justfile = root.join("justfile");
    require_file(&justfile).map_err(|fault| {
      io::Error::other(format!(
        "Cannot use {} ({fault}). Set CODE_ANALYSIS_ROOT to the code-analysis checkout.",
        justfile.display()
      ))
    })?;
    let workspace = std::env::current_dir()?;
    Ok(Self {
      justfile,
      workspace,
    })
  }

  fn command(&self, recipe: &str) -> Result<Command, Never> {
    let Ok(mut run) = super::command(Program::Just);
    run.arg("--justfile").arg(&self.justfile).arg(recipe);
    Ok(run)
  }

  fn collector(&self) -> Result<Command, Never> {
    let Ok(mut run) = self.command("batch");
    run.arg(&self.workspace);
    Ok(run)
  }

  fn gate(&self, scope: &[impl AsRef<OsStr>]) -> io::Result<()> {
    check_allowances()?;
    let Ok(mut policy) = self.collector();
    checked(policy.arg("policy"))?;
    let Ok(mut audit) = self.collector();
    checked(audit.arg("audit").args(scope))
  }

  fn tests(&self, flags: &[String]) -> io::Result<()> {
    check_base(flags)?;
    check_allowances()?;
    let Ok(mut validate) = self.collector();
    checked(validate.arg("validate"))?;

    for suite in ["test-rules", "test-console", "test-gate"] {
      let Ok(mut test) = self.command(suite);
      checked(&mut test)?;
    }

    Ok(())
  }
}

pub(super) fn batch() -> io::Result<Command> {
  let analysis = Analysis::discover()?;
  let Ok(run) = analysis.collector();
  Ok(run)
}

pub(super) fn run(name: &str, flags: &[String]) -> io::Result<()> {
  let analysis = Analysis::discover()?;

  match name {
    "owner" => {
      let Ok(mut lookup) = analysis.command("owner");
      checked(lookup.args(flags))
    }
    "explicit-test" => analysis.tests(flags),
    "explicit-batch" => {
      match flags.first().map(String::as_str) {
        Some("policy" | "validate") => check_allowances()?,
        Some(_) | None => {}
      }
      let Ok(mut run) = analysis.collector();
      checked(run.args(flags))
    }
    "explicit-gate" => analysis.gate(flags),
    "ready-rules" | "ready-key" => {
      let Ok(baseline) = environment("EXPLICIT_BASELINE");
      let report = baseline.as_deref().reject(|path| path.is_empty());
      let Ok(arguments) = readiness_scope(report, flags);

      match name {
        "ready-key" => {
          let Ok(mut run) = analysis.collector();
          checked(run.arg("revision").args(arguments))
        }
        _ => analysis.gate(&arguments),
      }
    }
    _ => Err(io::Error::other(format!("unknown analysis recipe {name}"))),
  }
}

fn check_allowances() -> io::Result<()> {
  let Ok(mut test) = super::cargo(&[
    "test",
    "--locked",
    "--quiet",
    "--package",
    "console-repository",
    "--test",
    "explicit_allowances",
  ]);
  checked(&mut test)
}

fn readiness_scope<'a>(
  baseline: Option<&'a OsStr>,
  flags: &'a [String],
) -> Result<Vec<&'a OsStr>, Never> {
  Ok(match baseline {
    Some(report) => vec![OsStr::new("--baseline"), report],
    None => flags.iter().map(OsStr::new).collect(),
  })
}

fn check_base(flags: &[String]) -> io::Result<()> {
  let base = match flags {
    [base] => base,
    _ => return Err(io::Error::other("expected a Git base for explicit-test")),
  };

  let Ok(mut git) = super::command(Program::Git);
  output(git.args([
    "rev-parse",
    "--verify",
    "--end-of-options",
    &format!("{base}^{{commit}}"),
  ]))?;
  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn resolves_the_checkout_next_to_the_main_repository() -> io::Result<()> {
    let common = Path::new("/projects/legion-go/.git");
    let root = sibling(common)?;
    assert_eq!(root, Path::new("/projects/code-analysis"));
    Ok(())
  }

  #[test]
  fn reviewed_workspace_report_replaces_the_incremental_package_selection() {
    let flags = ["--package".to_owned(), "console-core-never".to_owned()];
    let Ok(scoped) = readiness_scope(None, &flags);
    let Ok(reviewed) = readiness_scope(Some(OsStr::new("trusted report.json")), &flags);
    assert_eq!(scoped, ["--package", "console-core-never"]);
    assert_eq!(reviewed, ["--baseline", "trusted report.json"]);
  }
}
