//! Check even the attributes that rustc removes before a lint pass can see them.

use super::{Outcome, batch, libraries, metadata};
use proc_macro2::{TokenStream, TokenTree};
use std::{collections::BTreeSet, fs, path::Path};
use syn::{Expr, Lit, Meta, Token, parse::Parser, punctuated::Punctuated};

type Arguments = Punctuated<Meta, Token![,]>;

fn repository() -> Outcome<std::path::PathBuf> {
    Ok(Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()?)
}

#[test]
fn every_workspace_member_inherits_the_lints() -> Outcome<()> {
    let root = repository()?;
    let inventory = metadata(&root, Some("Cargo.toml"))?;
    let packages = inventory["packages"].as_array().ok_or("missing packages")?;
    assert!(!packages.is_empty(), "Cargo returned an empty workspace");
    let mut missing = Vec::new();
    for package in packages {
        let path = Path::new(
            package["manifest_path"]
                .as_str()
                .ok_or("missing manifest")?,
        );
        let manifest = fs::read_to_string(path)?.parse::<toml::Table>()?;
        let inherited = manifest
            .get("lints")
            .and_then(|lints| lints.get("workspace"))
            .and_then(toml::Value::as_bool);
        if inherited != Some(true) {
            missing.push(path.strip_prefix(&root)?.display().to_string());
        }
    }
    assert!(
        missing.is_empty(),
        "Set lints.workspace = true in these manifests\n{}",
        missing.join("\n")
    );
    Ok(())
}

fn gates(predicate: &Meta, names: &mut Vec<String>) -> syn::Result<()> {
    match predicate {
        Meta::List(list) => {
            for inner in list.parse_args_with(Arguments::parse_terminated)? {
                gates(&inner, names)?;
            }
        }
        Meta::NameValue(pair) if pair.path.is_ident("dylint_lib") => {
            if let Expr::Lit(value) = &pair.value
                && let Lit::Str(name) = &value.lit
            {
                names.push(name.value());
            } else {
                return Err(syn::Error::new_spanned(
                    pair,
                    "expected a Dylint library name",
                ));
            }
        }
        _ => {}
    }
    Ok(())
}

fn inspect(
    tokens: TokenStream,
    known: &BTreeSet<String>,
    problems: &mut Vec<String>,
) -> Outcome<()> {
    let mut tokens = tokens.into_iter().peekable();
    while let Some(token) = tokens.next() {
        match token {
            TokenTree::Group(group) => inspect(group.stream(), known, problems)?,
            TokenTree::Ident(key) if key == "cfg_attr" || key == "cfg" => {
                if matches!(tokens.peek(), Some(TokenTree::Punct(p)) if p.as_char() == '!') {
                    tokens.next();
                }
                let Some(TokenTree::Group(group)) = tokens.peek() else {
                    continue;
                };
                if !group.stream().to_string().contains("dylint_lib") {
                    continue;
                }
                let args = Arguments::parse_terminated.parse2(group.stream())?;
                let Some(predicate) = args.first() else {
                    continue;
                };
                let mut names = Vec::new();
                gates(predicate, &mut names)?;
                let line = key.span().start().line;
                for name in &names {
                    if !known.contains(name) {
                        problems.push(format!("{line}: unknown Dylint library `{name}`"));
                    }
                }
                if names.is_empty() {
                    continue;
                }
                for attr in args.iter().skip(1) {
                    let Meta::List(level) = attr else { continue };
                    if !level.path.is_ident("allow") && !level.path.is_ident("expect") {
                        continue;
                    }
                    for lint in level.parse_args_with(Arguments::parse_terminated)? {
                        if let Meta::Path(path) = lint
                            && let Some(id) = path.get_ident()
                            && id.to_string().starts_with("explicit")
                            && !names.contains(&id.to_string())
                        {
                            problems.push(format!("{line}: `{id}` is gated by {names:?}"));
                        }
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}

#[test]
fn attributes_refer_to_registered_rules() -> Outcome<()> {
    let root = repository()?;
    let known = libraries(&root)?.into_iter().collect();
    let mut files = BTreeSet::new();
    for directory in ["crates", "forks", "generated", "tools"] {
        batch::walk(&root.join(directory), &mut files)?;
    }
    let mut failures = Vec::new();
    for file in files {
        let source = fs::read_to_string(&file)?;
        if !source.contains("dylint_lib") {
            continue;
        }
        let path = file.strip_prefix(&root)?.display();
        let mut problems = Vec::new();
        let tokens = source.parse().map_err(|error| format!("{path}: {error}"))?;
        inspect(tokens, &known, &mut problems).map_err(|error| format!("{path}: {error}"))?;
        failures.extend(problems.iter().map(|message| format!("{path}:{message}")));
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    Ok(())
}

#[test]
fn disabled_branches_are_checked_but_comments_and_strings_are_not() -> Outcome<()> {
    let tokens = r##"
        // #[cfg(dylint_lib = "missing")]
        const TEXT: &str = r#"#[cfg(dylint_lib = "missing")]"#;
        #[cfg_attr(all(not(test), dylint_lib = "explicit_one"), expect(explicit_one, reason = "ok"))]
        #[cfg_attr(dylint_lib = "explicit_one", allow(explicit_two))]
        #[cfg_attr(dylint_lib = "clippy", allow(clippy::large_enum_variant))]
        fn f() { let _ = cfg!(dylint_lib = "missing"); }
    "##.parse()?;
    let known = BTreeSet::from(["explicit_one".into(), "explicit_two".into()]);
    let mut findings = Vec::new();
    inspect(tokens, &known, &mut findings)?;
    assert_eq!(
        findings,
        [
            "5: `explicit_two` is gated by [\"explicit_one\"]",
            "6: unknown Dylint library `clippy`",
            "7: unknown Dylint library `missing`",
        ]
    );
    Ok(())
}
