//! Select operating-system implementations through platform crates.

use console_core_arithmetic::WithinLimitsAdd;
use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::path::{Component, Path};

use console_operating_system_atomic_writes::{LocalFiles, filesystem};
use console_operating_system_directory_listing::{Descend, LocalDirectories, recursive};
use console_core_iteration::{Endless, Step, iterate};
use console_core_never::Never;
use console_repository::sources::PlatformRole;
use proc_macro2::{Delimiter, Ident, Spacing, TokenStream, TokenTree};

type Failure = Box<dyn std::error::Error>;

#[test]
fn operating_system_conditions_belong_in_platform_crates() -> Result<(), Failure> {
  let root = console_repository::LocalFiles::run(console_repository::root())?;
  let crates = root.join("crates");
  let Ok(paths) = LocalDirectories::run(recursive(&crates, |directory: &Path| {
    match directory.file_name().and_then(OsStr::to_str) {
      Some("target" | "_build" | ".git") => Descend::Past,
      Some(_) | None => Descend::Into,
    }
  }));
  let mut findings = BTreeSet::new();

  for item in paths {
    let path = item?;
    let relative = path.strip_prefix(&crates)?;
    let package = match relative.components().next() {
      Some(Component::Normal(package)) => package,
      Some(
        Component::Prefix(_) | Component::RootDir | Component::CurDir | Component::ParentDir,
      )
      | None => continue,
    };
    let package_name = package
      .to_str()
      .ok_or_else(|| std::io::Error::other(format!("non-UTF-8 crate path: {relative:?}")))?;

    match path.extension().and_then(OsStr::to_str) {
      Some("rs") => {}
      Some(_) | None => continue,
    }

    let Ok(role) = PlatformRole::of(package_name);

    let source = LocalFiles::run(filesystem::read_text(&path))?;
    let tokens = source
      .parse::<TokenStream>()
      .map_err(|fault| std::io::Error::other(format!("{}: {fault}", relative.display())))?;
    let conditions = operating_system_conditions(tokens, role)?;

    for condition in conditions {
      let _new = findings.insert(format!("crates/{}:{condition}", relative.display()));
    }
  }

  assert!(
    findings.is_empty(),
    "Move operating-system selection into a platform crate:\n{}",
    findings.into_iter().collect::<Vec<_>>().join("\n")
  );

  Ok(())
}

enum Work {
  Source(TokenStream),
  Attribute(TokenStream),
  Select(Ident, TokenStream),
  Predicate(Predicate),
}

struct Predicate {
  name: Ident,
  text: String,
  pending: Vec<TokenStream>,
}

impl Predicate {
  fn new(name: Ident, tokens: TokenStream) -> Result<Self, Never> {
    Ok(Self {
      name,
      text: tokens.to_string(),
      pending: vec![tokens],
    })
  }

  fn read(
    mut self,
    work: &mut Vec<Work>,
    findings: &mut Vec<String>,
    role: PlatformRole,
  ) -> Result<(), Never> {
    let stream = match self.pending.pop() {
      Some(stream) => stream,
      None => return Ok(()),
    };

    for token in stream {
      let name = match token {
        TokenTree::Group(group) => {
          self.pending.push(group.stream());
          continue;
        }
        TokenTree::Ident(key) => key.to_string(),
        TokenTree::Literal(value) => match syn::parse_str::<syn::LitStr>(&value.to_string()) {
          Ok(name) => name.value(),
          Err(_other_literal) => continue,
        },
        TokenTree::Punct(_) => continue,
      };

      match role.permits(&name) {
        Ok(Some(())) => {}
        Ok(None) => return self.report(findings),
      }
    }

    work.push(Work::Predicate(self));

    Ok(())
  }

  fn report(&self, findings: &mut Vec<String>) -> Result<(), Never> {
    let at = self.name.span().start();
    findings.push(format!(
      "{}:{}: {}({})",
      at.line,
      at.column.within_limits_add(1),
      self.name,
      self.text
    ));
    Ok(())
  }
}

fn operating_system_conditions(
  tokens: TokenStream,
  role: PlatformRole,
) -> Result<Vec<String>, Endless> {
  iterate(
    (vec![Work::Source(tokens)], Vec::new()),
    |(mut work, mut found)| {
      match work.pop() {
        Some(Work::Source(stream)) => {
          let Ok(()) = read_source(stream, &mut work);
        }
        Some(Work::Attribute(stream)) => {
          let Ok(()) = read_attribute(stream, &mut work);
        }
        Some(Work::Select(name, stream)) => {
          let Ok(()) = read_select(&name, stream, &mut work);
        }
        Some(Work::Predicate(predicate)) => {
          let Ok(()) = predicate.read(&mut work, &mut found, role);
        }
        None => return Ok(Step::Halt(found)),
      };

      Ok(Step::Again((work, found)))
    },
  )
}

fn read_source(stream: TokenStream, work: &mut Vec<Work>) -> Result<(), Never> {
  let sequence: Vec<_> = stream.into_iter().collect();

  work.extend(sequence.windows(2).flat_map(|pair| {
    match pair {
      [TokenTree::Punct(hash), TokenTree::Group(group)] => ((hash.as_char(), group.delimiter())
        == ('#', Delimiter::Bracket))
        .then(|| Work::Attribute(group.stream())),
      _other => None,
    }
  }));

  work.extend(sequence.windows(3).flat_map(|triple| {
    match triple {
      [
        TokenTree::Punct(hash),
        TokenTree::Punct(bang),
        TokenTree::Group(group),
      ] => ((hash.as_char(), bang.as_char(), group.delimiter())
        == ('#', '!', Delimiter::Bracket))
        .then(|| Work::Attribute(group.stream())),
      [
        TokenTree::Ident(name),
        TokenTree::Punct(bang),
        TokenTree::Group(group),
      ] => match (name.to_string().as_str(), bang.as_char()) {
        ("cfg", '!') => {
          let Ok(predicate) = Predicate::new(name.clone(), group.stream());
          Some(Work::Predicate(predicate))
        }
        ("cfg_select", '!') => Some(Work::Select(name.clone(), group.stream())),
        _other => None,
      },
      _other => None,
    }
  }));

  work.extend(sequence.into_iter().flat_map(|token| match token {
    TokenTree::Group(group) => Some(Work::Source(group.stream())),
    TokenTree::Ident(_) | TokenTree::Punct(_) | TokenTree::Literal(_) => None,
  }));

  Ok(())
}

enum Select {
  Predicate(TokenStream),
  FirstBodyToken,
  Expression,
}

enum SelectToken {
  Arrow,
  Separator,
  Block(TokenTree),
  Other(TokenTree),
}

struct SelectTokens(std::iter::Peekable<proc_macro2::token_stream::IntoIter>);

impl Iterator for SelectTokens {
  type Item = SelectToken;

  fn next(&mut self) -> Option<SelectToken> {
    let token = self.0.next()?;
    let Ok(selected) = select_token(token, self.0.peek());

    match selected {
      SelectToken::Arrow => {
        let _arrow = self.0.next();
      }
      SelectToken::Separator | SelectToken::Block(_) | SelectToken::Other(_) => {}
    }

    Some(selected)
  }
}

fn select_token(token: TokenTree, next: Option<&TokenTree>) -> Result<SelectToken, Never> {
  Ok(match &token {
    TokenTree::Punct(marker) => {
      let Ok(following) = select_token_for_punct(next);

      match (marker.as_char(), marker.spacing(), following) {
        ('=', Spacing::Joint, Some('>')) => SelectToken::Arrow,
        (',', _, _) => SelectToken::Separator,
        (_, _, _) => SelectToken::Other(token),
      }
    }
    TokenTree::Group(group) => match group.delimiter() {
      Delimiter::Brace => SelectToken::Block(token),
      Delimiter::Bracket | Delimiter::Parenthesis | Delimiter::None => SelectToken::Other(token),
    },
    TokenTree::Ident(_) | TokenTree::Literal(_) => SelectToken::Other(token),
  })
}

fn select_token_for_punct(next: Option<&TokenTree>) -> Result<Option<char>, Never> {
  Ok(next.and_then(|candidate| match candidate {
    TokenTree::Punct(punctuation) => Some(punctuation.as_char()),
    TokenTree::Group(_) | TokenTree::Ident(_) | TokenTree::Literal(_) => None,
  }))
}

fn read_select(name: &Ident, stream: TokenStream, work: &mut Vec<Work>) -> Result<(), Never> {
  let mut phase = Select::Predicate(TokenStream::new());

  for selected in SelectTokens(stream.into_iter().peekable()) {
    phase = match (phase, selected) {
      (Select::Predicate(condition), SelectToken::Arrow) => {
        let Ok(pending) = Predicate::new(name.clone(), condition);
        work.push(Work::Predicate(pending));

        Select::FirstBodyToken
      }
      (Select::Predicate(_) | Select::Expression, SelectToken::Separator)
      | (Select::FirstBodyToken, SelectToken::Block(_)) => Select::Predicate(TokenStream::new()),
      (
        Select::Predicate(mut condition),
        SelectToken::Block(token) | SelectToken::Other(token),
      ) => {
        condition.extend([token]);

        Select::Predicate(condition)
      }
      (Select::FirstBodyToken | Select::Expression, _) => Select::Expression,
    };
  }

  Ok(())
}

fn read_attribute(attribute: TokenStream, work: &mut Vec<Work>) -> Result<(), Never> {
  let mut tokens = attribute.into_iter();
  let (name, arguments) = match (tokens.next(), tokens.next()) {
    (Some(TokenTree::Ident(name)), Some(TokenTree::Group(group))) => (name, group.stream()),
    _attribute => return Ok(()),
  };

  match name.to_string().as_str() {
    "cfg" => {
      let Ok(predicate) = Predicate::new(name, arguments);
      work.push(Work::Predicate(predicate));
    }
    "cfg_attr" => {
      let syntax: Vec<_> = arguments.into_iter().collect();
      let mut parts =
        syntax.split(|token| matches!(token, TokenTree::Punct(p) if p.as_char() == ','));
      let condition = parts
        .next()
        .into_iter()
        .flatten()
        .cloned()
        .collect::<TokenStream>();
      let Ok(predicate) = Predicate::new(name, condition);
      work.push(Work::Predicate(predicate));
      work.extend(parts.map(|nested| Work::Attribute(nested.iter().cloned().collect())));
    }
    _other => {}
  };

  Ok(())
}

#[test]
fn the_lint_catches_nested_attributes_and_cfg_macros() -> Result<(), Failure> {
  let tokens = r##"
    #![cfg(not(unix))]
    #[cfg_attr(feature = "portable", cfg(any(windows, target_os = "macos")))]
    #[cfg(any(target_arch = "aarch64", feature = "unix"))]
    fn select() { let _backend = cfg!(target_family = "unix"); }
    cfg_select! {
      feature = "portable" => {}
      windows => "windows",
      target_os = "freebsd" => {}
      _ => {}
    }
    // #[cfg(windows)]
    const SAMPLE: &str = "cfg!(unix)";
  "##
    .parse::<TokenStream>()?;
  let found = operating_system_conditions(tokens, PlatformRole::Independent)?;
  assert_eq!(found.len(), 6);

  Ok(())
}

#[test]
fn distribution_features_cannot_leak_into_providers_or_contracts() -> Result<(), Failure> {
  let tokens = r##"
    #[cfg_attr(any(feature = "consoleos", test), allow(dead_code))]
    fn installed() { let _ = cfg!(feature = r"consoleos-test"); }
    cfg_select! {
      linux => {}
      target_vendor = "apple" => {}
      feature = "cachyos" => {}
      feature = "desktop-clients" => {}
    }
  "##
    .parse::<TokenStream>()?;
  let adapter = operating_system_conditions(tokens.clone(), PlatformRole::Adapter)?;
  let contract = operating_system_conditions(tokens, PlatformRole::Independent)?;
  assert_eq!(adapter.len(), 3);
  assert_eq!(contract.len(), 5);
  Ok(())
}

#[test]
fn a_package_name_alone_cannot_exempt_a_contract() {
  for package in [
    "console-application-books-linux",
    "console-core-audio-windows",
    "console-operating-system",
    "console-operating-system-battery",
    "console-operating-system-consoleos-input",
    "console-operating-system-new-local",
  ] {
    assert_eq!(PlatformRole::of(package), Ok(PlatformRole::Independent));
  }
}
