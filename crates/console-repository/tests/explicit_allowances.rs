//! Read attributes before configuration removes inactive branches and macro bodies.

use console_core_iteration::{Step, iterate};
use console_core_never::Never;
use console_operating_system_atomic_writes::{LocalFiles, filesystem};
use console_operating_system_directory_listing::{Descend, LocalDirectories, recursive};
use proc_macro2::{Delimiter, TokenStream, TokenTree};
use std::ffi::OsStr;
use std::path::Path;

type Failure = Box<dyn std::error::Error>;

const BOUNDARY_RULES: [&str; 5] = [
  "explicit058_contain_unsafe",
  "explicit059_no_unchecked_api",
  "explicit090_no_raw_descriptor",
  "explicit095_no_unsafe_in_a_handler",
  "explicit096_no_unchecked_memory",
];

#[test]
fn only_boundary_rules_can_be_suppressed() -> Result<(), Failure> {
  let root = LocalFiles::run(console_repository::root())?;
  let mut findings = Vec::new();

  for directory in ["crates", "forks", "generated", "tools"] {
    let Ok(paths) = LocalDirectories::run(recursive(&root.join(directory), |path: &Path| {
      match path.file_name().and_then(OsStr::to_str) {
        Some("target" | "_build" | ".git" | "node_modules") => Descend::Past,
        Some(_) | None => Descend::Into,
      }
    }));

    for item in paths {
      let path = item?;
      let relative = path.strip_prefix(&root)?;
      match path.extension().and_then(OsStr::to_str) {
        Some("rs") => {}
        Some(_) | None => continue,
      }
      let Ok(scope) = Scope::of(relative);
      match scope {
        Scope::CompilerFixture => continue,
        Scope::Source => {}
      }

      let source = LocalFiles::run(filesystem::read_text(&path))?;
      match source.find("explicit") {
        Some(_) => {}
        None => continue,
      }
      let tokens = source
        .parse::<TokenStream>()
        .map_err(|error| format!("{}: {error}", relative.display()))?;
      for finding in violations(tokens)? {
        findings.push(format!("{}:{finding}", relative.display()));
      }
    }
  }

  findings.sort();
  assert!(findings.is_empty(), "{}", findings.join("\n"));
  Ok(())
}

enum Scope {
  Source,
  CompilerFixture,
}

impl Scope {
  fn of(path: &Path) -> Result<Self, Never> {
    let rule = match path.strip_prefix("tools/explicit-rust") {
      Ok(rule) => rule,
      Err(_) => return Ok(Self::Source),
    };
    let folder = rule.components().nth(1);
    Ok(match folder.and_then(|part| part.as_os_str().to_str()) {
      Some("ui" | "examples") => Self::CompilerFixture,
      Some(name) => match name.strip_prefix("ui_") {
        Some(_) => Self::CompilerFixture,
        None => Self::Source,
      },
      None => Self::Source,
    })
  }
}

enum Work {
  Source(TokenStream),
  Attribute(TokenStream),
}

fn violations(source: TokenStream) -> Result<Vec<String>, Failure> {
  let result = iterate(
    (vec![Work::Source(source)], Vec::new()),
    |(mut pending, mut findings)| {
      match pending.pop() {
        Some(Work::Source(stream)) => {
          let Ok(()) = collect_attributes(stream, &mut pending);
        }
        Some(Work::Attribute(stream)) => {
          let Ok(()) = check_attribute(stream, &mut pending, &mut findings);
        }
        None => return Ok(Step::Halt(findings)),
      }
      Ok(Step::Again((pending, findings)))
    },
  )?;
  Ok(result)
}

fn collect_attributes(stream: TokenStream, pending: &mut Vec<Work>) -> Result<(), Never> {
  let mut after_hash = false;
  for token in stream {
    match token {
      TokenTree::Group(group) => {
        pending.push(match (after_hash, group.delimiter()) {
          (true, Delimiter::Bracket) => Work::Attribute(group.stream()),
          _other => Work::Source(group.stream()),
        });
        after_hash = false;
      }
      TokenTree::Punct(mark) => {
        after_hash = match mark.as_char() {
          '#' => true,
          '!' => after_hash,
          _other => false,
        };
      }
      TokenTree::Ident(_) | TokenTree::Literal(_) => after_hash = false,
    }
  }
  Ok(())
}

fn check_attribute(
  stream: TokenStream,
  pending: &mut Vec<Work>,
  findings: &mut Vec<String>,
) -> Result<(), Never> {
  let mut tokens = stream.into_iter();
  let (level, arguments) = match (tokens.next(), tokens.next()) {
    (Some(TokenTree::Ident(name)), Some(TokenTree::Group(group))) => (name, group.stream()),
    _other => return Ok(()),
  };
  let syntax: Vec<_> = arguments.into_iter().collect();
  let parts = syntax.split(|token| matches!(token, TokenTree::Punct(p) if p.as_char() == ','));
  match level.to_string().trim_start_matches("r#") {
    "cfg_attr" => pending.extend(
      parts
        .skip(1)
        .map(|part| Work::Attribute(part.iter().cloned().collect())),
    ),
    "allow" | "expect" => {
      let reason = parts.clone().any(|part| match part {
        [
          TokenTree::Ident(key),
          TokenTree::Punct(equal),
          TokenTree::Literal(text),
        ] => match (key.to_string().as_str(), equal.as_char()) {
          ("reason", '=') => syn::parse_str::<syn::LitStr>(&text.to_string())
            .is_ok_and(|s| !s.value().trim().is_empty()),
          _other => false,
        },
        _other => false,
      });
      for part in parts {
        let id = match part {
          [TokenTree::Ident(id)] => id,
          _other => continue,
        };
        let spelling = id.to_string();
        let name = spelling.trim_start_matches("r#");
        let line = id.span().start().line;
        let numbered = name
          .strip_prefix("explicit")
          .is_some_and(|suffix| suffix.starts_with(|c: char| c.is_ascii_digit()));
        match (numbered, BOUNDARY_RULES.contains(&name), reason) {
          (true, false, _) => findings.push(format!("{line}: remove {level} for {name}")),
          (true, true, false) => {
            findings.push(format!("{line}: explain the invariant for {name}"))
          }
          (true, true, true) | (false, _, _) => {}
        }
      }
    }
    _other => {}
  }
  Ok(())
}

#[test]
fn checks_each_lint_even_in_disabled_code_and_macros() -> Result<(), Failure> {
  let source = r#"
    #![allow(explicit049_no_recursion, reason = "small tree")]
    macro_rules! build { () => {
      #[cfg_attr(any(), cfg_attr(test, expect(explicit058_contain_unsafe,
        explicit057_no_unbounded_wait, reason = "small wait")), allow(explicit055_no_unbounded_loop))]
      fn run() {}
    }}
    #[allow(explicit096_no_unchecked_memory, reason = " ")]
  "#;
  let mut found = violations(source.parse()?)?;
  found.sort();
  assert_eq!(
    found,
    [
      "2: remove allow for explicit049_no_recursion",
      "5: remove allow for explicit055_no_unbounded_loop",
      "5: remove expect for explicit057_no_unbounded_wait",
      "8: explain the invariant for explicit096_no_unchecked_memory",
    ]
  );
  Ok(())
}

#[test]
fn preserves_boundary_checks_and_unrelated_attributes() -> Result<(), Failure> {
  let source = r##"
    #[cfg_attr(dylint_lib = "explicit058_contain_unsafe",
      expect(explicit058_contain_unsafe, reason = "the caller lends initialized memory"))]
    #[allow(clippy::manual_ok_err, reason = "keep the exhaustive match")]
    #[allow(explicit_outlives_requirements)]
    #[deny(explicit055_no_unbounded_loop)]
    // #[allow(explicit055_no_unbounded_loop)]
    const TEXT: &str = "#[expect(explicit057_no_unbounded_wait)]";
  "##;
  assert!(violations(source.parse()?)?.is_empty());
  Ok(())
}
