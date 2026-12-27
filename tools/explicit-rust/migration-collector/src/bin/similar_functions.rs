//! Rank repeated syntax in EXPLICIT113 findings for manual review.
//! The caller still needs to check types, ownership and side effects.

use console_core_iteration::reject::*;

#[path = "../edits.rs"]
pub mod edits;
use edits::{Outcome, fingerprint};
use proc_macro2::{TokenStream, TokenTree};
use quote::ToTokens;
use serde_json::Value;
use std::{
  collections::BTreeMap,
  env, fs,
  io::{self, Write},
  path::Path,
};
use syn::{
  Expr, ImplItemFn,
  spanned::Spanned,
  visit::{self, Visit},
};

fn normalize(stream: TokenStream, names: &mut BTreeMap<String, usize>) -> String {
  let mut result = String::new();
  for token in stream {
    match token {
      TokenTree::Group(group) => {
        let (open, close) = match group.delimiter() {
          proc_macro2::Delimiter::Brace => ('{', '}'),
          proc_macro2::Delimiter::Bracket => ('[', ']'),
          proc_macro2::Delimiter::Parenthesis => ('(', ')'),
          proc_macro2::Delimiter::None => ('<', '>'),
        };
        result.push(open);
        result.push_str(&normalize(group.stream(), names));
        result.push(close);
      }
      TokenTree::Ident(ident) => {
        let name = ident.to_string();
        match name.as_str() {
          "if" | "else" | "for" | "while" | "loop" | "match" | "return" | "let" | "mut"
          | "ref" | "in" | "as" | "break" | "continue" | "move" | "async" | "await"
          | "unsafe" | "fn" | "self" | "Ok" | "Err" | "Some" | "None" | "true" | "false"
          | "_" => result.push_str(&name),
          _ => {
            let next = names.len();
            let index = names.entry(name).or_insert(next);
            result.push_str(&format!("#{index}"));
          }
        }
      }
      TokenTree::Literal(_) => result.push('$'),
      TokenTree::Punct(p) => result.push(p.as_char()),
    }
    result.push(' ');
  }
  result
}

#[derive(Default)]
struct Group {
  example: String,
  sites: BTreeMap<String, Vec<usize>>,
}

type Groups = BTreeMap<(&'static str, String), Group>;

struct Decisions<'a> {
  groups: &'a mut Groups,
  function: String,
  offset: usize,
}

fn callee(attempt: &syn::ExprTry) -> Option<TokenStream> {
  match &*attempt.expr {
    Expr::MethodCall(call) => Some(call.method.to_token_stream()),
    Expr::Call(call) if matches!(*call.func, Expr::Path(_)) => Some(call.func.to_token_stream()),
    _ => None,
  }
}

fn fallible_statement(statement: &syn::Stmt) -> Option<TokenStream> {
  let expr = match statement {
    syn::Stmt::Local(local) => &*local.init.as_ref()?.expr,
    syn::Stmt::Expr(expr, _) => expr,
    _ => return None,
  };
  let Expr::Try(attempt) = expr else {
    return None;
  };
  callee(attempt)
}

impl Decisions<'_> {
  fn record(&mut self, kind: &'static str, node: &(impl ToTokens + Spanned)) {
    let tokens = node.to_token_stream();
    let key = if kind == "identical" || kind == "try" {
      tokens.to_string()
    } else {
      normalize(tokens.clone(), &mut BTreeMap::new())
    };
    self.insert(kind, key, node.span().start().line, tokens);
  }

  fn insert(&mut self, kind: &'static str, key: String, line: usize, tokens: TokenStream) {
    let group = self.groups.entry((kind, key)).or_insert_with(|| Group {
      example: tokens.to_string(),
      ..Group::default()
    });
    group
      .sites
      .entry(self.function.clone())
      .or_default()
      .push(self.offset + line);
  }
}

impl<'ast> Visit<'ast> for Decisions<'_> {
  fn visit_item(&mut self, _: &'ast syn::Item) {}

  fn visit_block(&mut self, block: &'ast syn::Block) {
    for pair in block.stmts.windows(2) {
      let (Some(first), Some(second)) =
        (fallible_statement(&pair[0]), fallible_statement(&pair[1]))
      else {
        continue;
      };
      let key = format!("{first} then {second}");
      let example = pair.iter().map(ToTokens::to_token_stream).collect();
      self.insert("pair", key, pair[0].span().start().line, example);
    }
    visit::visit_block(self, block);
  }

  fn visit_expr(&mut self, expr: &'ast Expr) {
    match expr {
      Expr::Match(_) => self.record("match", expr),
      Expr::Try(attempt) => {
        if let Some(name) = callee(attempt) {
          self.record("try", &name);
        }
      }
      Expr::ForLoop(_) => self.record("for", expr),
      Expr::Binary(b) if matches!(b.op, syn::BinOp::And(_) | syn::BinOp::Or(_)) => {
        self.record("condition", expr);
      }
      _ => {}
    }
    visit::visit_expr(self, expr);
  }
}

// Use the compiler's complete primary span, including the last line. This also
// lets us read individual methods in files containing syntax syn cannot parse.
fn function(lines: &[&str], anchor: &str) -> Outcome<ImplItemFn> {
  let mut trimmed = String::new();
  for (index, line) in lines.iter().enumerate() {
    if index != 0 {
      trimmed.push('\n');
    }
    trimmed.push_str(line.trim());
    if line.contains('}') && fingerprint(trimmed.as_bytes()) == anchor {
      return Ok(syn::parse_str(&lines[..=index].join("\n"))?);
    }
  }
  Err("source changed, refresh the audit".into())
}

fn compare(inventory: &Value, root: &Path) -> Outcome<Groups> {
  let mut files = BTreeMap::<&str, BTreeMap<usize, &str>>::new();
  let findings = inventory["findings"].as_array().ok_or("missing findings")?;
  if inventory["total"].as_u64() != Some(findings.len().try_into()?) {
    return Err("finding count does not match the report".into());
  }
  for finding in findings {
    if finding["rule"] == "explicit113_function_size" {
      let file = finding["file"].as_str().ok_or("missing file")?;
      let line = usize::try_from(finding["line"].as_u64().ok_or("missing line")?)?;
      let anchor = finding["anchor"].as_str().ok_or("missing source anchor")?;
      if let Some(other) = files.entry(file).or_default().insert(line, anchor)
        && other != anchor
      {
        return Err(format!("conflicting findings at {file}:{line}").into());
      }
    }
  }
  let mut groups = Groups::new();
  let mut count = 0;
  for (file, sites) in files {
    let path = root.join(file).canonicalize()?;
    path.strip_prefix(root)?;
    let source = fs::read_to_string(path)?;
    let lines: Vec<_> = source.lines().collect();
    count += sites.len();
    for (line, anchor) in sites {
      let offset = line.checked_sub(1).ok_or("invalid line number")?;
      let remaining = lines
        .get(offset..)
        .ok_or_else(|| format!("{file}:{line} out of range"))?;
      let item =
        function(remaining, anchor).map_err(|error| format!("{file}:{line}: {error}"))?;
      let mut decisions = Decisions {
        groups: &mut groups,
        function: format!("{file}:{line} {}", item.sig.ident),
        offset,
      };
      decisions.record("identical", &item.block);
      decisions.record("similar", &item.block);
      decisions.visit_block(&item.block);
    }
  }
  eprintln!("Compared {count} functions");
  Ok(groups)
}

fn main() -> Outcome<()> {
  let report = env::args_os()
    .nth(1)
    .ok_or("expected a remaining.json path")?;
  let inventory: Value = serde_json::from_slice(&fs::read(report)?)?;
  let groups = compare(&inventory, &env::current_dir()?.canonicalize()?)?;
  let mut repeated: Vec<_> = groups
    .into_iter()
    .reject(|(_, group)| !(group.sites.len() > 1))
    .collect();
  repeated.sort_by_key(|((kind, _), group)| (*kind, std::cmp::Reverse(group.sites.len())));
  let mut out = io::BufWriter::new(io::stdout().lock());
  for ((kind, key), group) in repeated {
    let mut row = serde_json::json!({
      "kind": kind,
      "functions": group.sites.len(),
      "example": group.example,
      "sites": group.sites,
    });
    if kind == "pair" {
      row["calls"] = Value::String(key);
    }
    writeln!(out, "{row}")?;
  }
  out.flush()?;
  Ok(())
}

#[cfg(test)]
mod tests {
  use console_core_iteration::reject::*;
  use super::*;
  use quote::quote;

  #[test]
  fn names_and_literal_values_can_differ_but_binding_reuse_matters() {
    let shape = |tokens| normalize(tokens, &mut BTreeMap::new());
    let left = shape(quote!(match x {
      Some(y) => y,
      None => 0,
    }));
    assert_eq!(
      left,
      shape(quote!(match a {
        Some(b) => b,
        None => 1,
      }))
    );
    assert_ne!(
      left,
      shape(quote!(match a {
        Some(b) => a,
        None => 1,
      }))
    );
    assert_ne!(
      left,
      shape(quote!(match a {
        Ok(b) => b,
        Err => 1,
      }))
    );
  }

  #[test]
  fn source_anchor_must_cover_the_current_function() {
    let anchor = fingerprint(b"fn f() {\nread();\n}");
    assert!(function(&["  fn f() {", "    read();", "  }", "fn g() {}"], &anchor).is_ok());
    assert!(function(&["fn f() {", "write();", "}"], &anchor).is_err());
  }

  #[test]
  fn decisions_use_file_lines_and_exclude_nested_functions() {
    let block = syn::parse_str::<syn::Block>(
      "{\n fn inner() { hidden()?; }\n reader.read()?;\n reader.read()?;\n}",
    )
    .unwrap();
    let mut groups = Groups::new();
    Decisions {
      groups: &mut groups,
      function: "test".into(),
      offset: 10,
    }
    .visit_block(&block);
    assert_eq!(groups.len(), 2);
    assert_eq!(
      groups[&("pair", "read then read".to_string())].sites["test"],
      [13]
    );
    assert_eq!(groups[&("try", "read".to_string())].sites["test"], [13, 14]);
  }

  #[test]
  fn pairs_are_consecutive_and_stay_inside_their_block() {
    let block = syn::parse_str::<syn::Block>(
      "{ let mut client = Client::connect(&server)?; let w = client.window(name)?; \
       log(w); close()?; { flush()?; } done()?; }",
    )
    .unwrap();
    let mut groups = Groups::new();
    Decisions {
      groups: &mut groups,
      function: "case".into(),
      offset: 0,
    }
    .visit_block(&block);
    let pairs: Vec<_> = groups.keys().reject(|(kind, _)| *kind != "pair").collect();
    assert_eq!(pairs.len(), 1);
    assert_eq!(pairs[0].1, "Client :: connect then window");
  }
}
