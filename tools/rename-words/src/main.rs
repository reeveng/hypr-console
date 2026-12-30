//! Renames the words `vocabulary.conf` retired, one definition at a time.
//!
//! ```text
//! rename-words plan  [PATH...]   write renames.plan: every place a retired
//!                                word is defined, and what it may become
//! rename-words pick            answer the open lines of renames.plan one at
//!                                a time, with the code around each on screen
//! rename-words apply [PATH...]   carry out what renames.plan settled
//! rename-words check [PATH...]   report retired definitions and identifier spellings
//! rename-words check --spelling [PATH...]   check just the spellings
//! rename-words at FILE:LINE OLD NEW [FILE:LINE OLD NEW...]
//!                                rename the one name OLD on that line, and
//!                                every use of it, whatever it is
//! ```
//!
//! Every session that renamed by hand renamed a word, not a thing. `Missing`
//! is a surface nobody drew in the compositor and a package nobody installed
//! in the engine, and a sweep that followed the table's one line for it made
//! one of them wrong; the next session read the wrong one as the house style
//! and put the old word back. So the plan is written per definition -- the
//! enum, the variant, the struct, the field -- with the table's options beside
//! it, and each settled line is handed to rust-analyzer, which renames the
//! definition and exactly the uses that refer to it.
//!
//! A lowercase word is planned the same way, as the fields and functions that
//! define it, and never as text: `down` is the `y` of a point in one file and a
//! button that is pressed in the next, and a sweep over locals renamed both. A
//! local keeps its word until somebody renames it by hand. `[*]` is still read,
//! for the rare word that really does mean one thing everywhere, and renames it
//! as text across the tree after the definitions.
//!
//! `check` is what keeps a finished rename finished: a retired word defined
//! anywhere the plan did not mark as kept, and no `[what X was]` line keeps for
//! that place, is a failure, so a session that writes
//! one back hears about it from a tool rather than from the person. A section
//! whose heading says `(walking)` is a table the tree is still walking towards,
//! the way a lint is registered warned: its words are planned and counted, and
//! `check` holds them only once the heading drops the mark.

use console_core_iteration::reject::*;

mod analyzer;
mod definitions;
mod lexing;
mod pick;
mod plan;
mod spelling;
mod vocabulary;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use definitions::{Definition, definitions};
use lexing::{blank, identifiers};
use plan::{EVERYWHERE, KEEP, PICK, Plan};
use vocabulary::Vocabulary;

fn root() -> std::io::Result<PathBuf> {
    let here = std::env::current_dir()?;

    here.ancestors()
        .find(|at| at.join("desktop.conf").is_file() && at.join("vocabulary.conf").is_file())
        .map(Path::to_path_buf)
        .ok_or_else(|| std::io::Error::other("not inside the tree: no desktop.conf above here"))
}

fn tracked(root: &Path, paths: &[String]) -> std::io::Result<Vec<String>> {
    sources(root, paths, &["--cached"])
}

fn sources(root: &Path, paths: &[String], selection: &[&str]) -> std::io::Result<Vec<String>> {
    let wanted: Vec<&str> = match paths.is_empty() {
        true => vec!["crates"],
        false => paths.iter().map(String::as_str).collect(),
    };
    let listed = Command::new("git").arg("-C").arg(root).arg("ls-files")
        .args(selection).arg("--").args(wanted).output()?;
    if !listed.status.success() {
        return Err(std::io::Error::other(String::from_utf8_lossy(&listed.stderr).into_owned()));
    }

    Ok(String::from_utf8_lossy(&listed.stdout)
        .lines()
        .reject(|file| !file.ends_with(".rs") || !root.join(file).is_file())
        .map(str::to_string)
        .collect())
}

fn named(vocabulary: &Vocabulary) -> impl Fn(&str) -> bool + '_ {
    |word: &str| vocabulary.words.contains_key(word)
}

fn plan(root: &Path, paths: &[String]) -> std::io::Result<ExitCode> {
    let vocabulary = vocabulary::read(root)?;
    let previous = plan::read(root)?;
    let files = tracked(root, paths)?;
    let mut out = vec![
        "# Written by rename-words plan and read back by it: a choice written here".to_string(),
        "# survives the next plan. `[*]` is renamed as text across the whole tree;".to_string(),
        "# every other heading is one file and the definitions in it.".to_string(),
        "#   Word kind of Owner = New          settled".to_string(),
        "#   Word kind of Owner = ? A | B      open: write a name over it".to_string(),
        "#   Word kind of Owner = -            kept on purpose".to_string(),
        String::new(),
        format!("[{EVERYWHERE}]"),
    ];
    let mut sources = Vec::new();

    for file in &files {
        sources.push((file, std::fs::read_to_string(root.join(file))?));
    }
    for (word, right) in previous.get(EVERYWHERE).into_iter().flatten() {
        out.push(format!("{word} = {right}"));
    }
    out.push(String::new());
    let mut still_open = 0;
    let wanted = named(&vocabulary);

    for (file, src) in &sources {
        let found = definitions(src, &wanted);
        let keys: Vec<String> = found.iter().map(Definition::key).collect();
        let applied: Vec<(&String, &String)> = previous
            .get(file.as_str())
            .into_iter()
            .flatten()
            .reject(|(key, right)| !plan::settled(right) || keys.contains(key))
            .collect();

        if found.is_empty() && applied.is_empty() {
            continue;
        }
        out.push(format!("[{file}]"));
        for (key, right) in applied {
            out.push(format!("{key} = {right}    # applied"));
        }
        for definition in found {
            let key = definition.key();
            let options: Vec<String> = vocabulary.words.get(&definition.word).cloned().unwrap_or_default();
            let right = previous
                .get(file.as_str())
                .and_then(|keys| keys.get(&key))
                .cloned()
                .or_else(|| match vocabulary.kept_at(&definition.word, file) {
                    true => Some(KEEP.to_string()),
                    false => None,
                })
                .or_else(|| vocabulary.site_choice(&definition.word, file).map(str::to_string))
                .unwrap_or_else(|| plan::open(&options));

            if right.starts_with(PICK) {
                still_open += 1;
            }
            let context: String = definition.context.chars().take(90).collect();

            out.push(format!("{key} = {right}    # {}: {context}", definition.line + 1));
        }
        out.push(String::new());
    }
    std::fs::write(root.join(plan::FILE), out.join("\n"))?;
    println!("{}: {still_open} definitions still to choose a name for", plan::FILE);

    Ok(ExitCode::SUCCESS)
}

fn everywhere(root: &Path, files: &[String], settled: &BTreeMap<String, String>) -> std::io::Result<()> {
    for file in files {
        let path = root.join(file);
        let src = std::fs::read_to_string(&path)?;
        let code = blank(&src);
        let mut new = src.clone();
        let mut hits: Vec<(usize, &str)> = identifiers(&code).reject(|(_, word)| !settled.contains_key(*word)).collect();

        for (old, _) in settled {
            for (at, _) in src.match_indices(&format!("{{{old}")) {
                let name = at + 1;
                let after = src.as_bytes().get(name + old.len());

                if code.as_bytes()[at] == b' ' && matches!(after, Some(b'}' | b':')) {
                    hits.push((name, old.as_str()));
                }
            }
            for (at, _) in src.match_indices(&format!("{old}$")) {
                let before = at.checked_sub(1).and_then(|n| src.as_bytes().get(n));

                if code.as_bytes()[at] == b' ' && !before.is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_') {
                    hits.push((at, old.as_str()));
                }
            }
        }
        hits.sort();

        if hits.is_empty() {
            continue;
        }
        let before: std::collections::BTreeSet<&str> = identifiers(&code).map(|(_, word)| word).collect();
        let clash: Vec<&str> = settled.iter().reject(|(old, new)| !before.contains(old.as_str()) || !before.contains(new.as_str())).map(|(_, new)| new.as_str()).collect();

        for (at, word) in hits.into_iter().rev() {
            new.replace_range(at..at + word.len(), &settled[word]);
        }
        std::fs::write(&path, new)?;
        match clash.is_empty() {
            true => println!("{file}"),
            false => println!("{file}  CLASH {}", clash.join(",")),
        }
    }

    Ok(())
}

fn apply(root: &Path, paths: &[String]) -> std::io::Result<ExitCode> {
    let mut chosen: Plan = plan::read(root)?;
    let textual: BTreeMap<String, String> = chosen.remove(EVERYWHERE).unwrap_or_default().into_iter().reject(|(_, right)| !plan::settled(right)).collect();
    let files = tracked(root, paths)?;
    let mut work: Vec<(String, String, String)> = chosen
        .into_iter()
        .reject(|(file, _)| !files.contains(file))
        .flat_map(|(file, keys)| keys.into_iter().reject(|(_, right)| !plan::settled(right)).map(move |(key, right)| (file.clone(), key, right)))
        .collect();
    let mut refused = 0;

    work.sort_by_key(|(_, key, _)| !key.contains(" of "));

    if !work.is_empty() {
        let mut analyzer = analyzer::Analyzer::start(root)?;

        loop {
            let mut missing = Vec::new();
            let mut renamed = 0;

            for (file, key, new) in work {
                let path = root.join(&file);
                let word = key.split(' ').next().unwrap_or_default();
                let src = std::fs::read_to_string(&path)?;
                let found = definitions(&src, &|candidate| candidate == word);
                let Some(definition) = found.iter().find(|definition| definition.key() == key) else {
                    missing.push((file, key, new));
                    continue;
                };

                match analyzer.rename(&path, definition, &new)? {
                    Ok(touched) => {
                        if definition.owner.is_none() {
                            plan::rekey(root, &file, &definition.word, &new)?;
                        }
                        renamed += 1;
                        println!("{file}: {key} -> {new}  ({} files)", touched.len());
                    },
                    Err(fault) => {
                        refused += 1;
                        println!("{file}: {key} -> {new}  REFUSED {fault}");
                    },
                }
            }
            if missing.is_empty() || renamed == 0 {
                for (file, key, _) in &missing {
                    println!("{file}: {key} is no longer there");
                }
                break;
            }
            work = missing;
        }
    }
    if !textual.is_empty() {
        everywhere(root, &files, &textual)?;
    }

    Ok(match refused {
        0 => ExitCode::SUCCESS,
        _ => ExitCode::FAILURE,
    })
}

fn in_impl(code: &str, offset: usize) -> bool {
    let bytes = code.as_bytes();
    let mut depth = 0i32;
    let opening = (0..offset).rev().find(|at| {
        match bytes[*at] {
            b'}' => depth += 1,
            b'{' if depth == 0 => return true,
            b'{' => depth -= 1,
            _ => {},
        }
        false
    });
    let Some(opening) = opening else { return false };
    let header_start = code[..opening].rfind([';', '}', '{']).map_or(0, |n| n + 1);
    let words: Vec<&str> = identifiers(&code[header_start..opening]).map(|(_, word)| word).collect();

    words.contains(&"impl") && !words.contains(&"fn")
}

fn pointed(src: &str, line: u32, word: &str) -> Option<Definition> {
    let code = blank(src);
    let start = code.split_inclusive('\n').take(usize::try_from(line).ok()?).map(str::len).sum::<usize>();
    let end = code[start..].find('\n').map_or(code.len(), |n| start + n);
    let (at, _) = identifiers(&code[start..end]).find(|(_, found)| *found == word)?;
    let declared = definitions(src, &|candidate| candidate == word).into_iter().find(|definition| definition.line == line);
    let declared = declared.map(|definition| match (definition.kind, in_impl(&code, start + at)) {
        ("fn", true) => Definition { kind: "method", ..definition },
        _ => definition,
    });

    Some(declared.unwrap_or(Definition {
        word: word.to_string(),
        kind: "local",
        owner: None,
        line,
        column: u32::try_from(code[start..start + at].encode_utf16().count()).unwrap_or(u32::MAX),
        context: src[start..end].trim().to_string(),
    }))
}

fn at(root: &Path, arguments: &[String]) -> std::io::Result<ExitCode> {
    if arguments.is_empty() || arguments.len() % 3 != 0 {
        eprintln!("usage: rename-words at FILE:LINE OLD NEW [FILE:LINE OLD NEW...]");
        return Ok(ExitCode::from(2));
    }
    let mut analyzer = analyzer::Analyzer::start(root)?;
    let mut refused = 0;

    for triple in arguments.chunks(3) {
        let [place, old, new] = triple else { continue };
        let Some((file, line)) = place.rsplit_once(':').and_then(|(file, line)| Some((file, line.parse::<u32>().ok()?.checked_sub(1)?))) else {
            refused += 1;
            println!("{place}: not FILE:LINE");
            continue;
        };
        let path = root.join(file);
        let src = std::fs::read_to_string(&path)?;
        let Some(definition) = pointed(&src, line, old) else {
            refused += 1;
            println!("{place}: no {old} on that line");
            continue;
        };

        match analyzer.rename(&path, &definition, new)? {
            Ok(touched) => println!("{place}: {old} -> {new}  ({} files)", touched.len()),
            Err(fault) => {
                refused += 1;
                println!("{place}: {old} -> {new}  REFUSED {fault}");
            },
        }
    }

    Ok(match refused {
        0 => ExitCode::SUCCESS,
        _ => ExitCode::FAILURE,
    })
}

fn check_spellings(root: &Path, paths: &[String], vocabulary: &Vocabulary) -> std::io::Result<usize> {
    let mut left = 0;
    let defaults = ["crates".to_string(), "forks".to_string()];
    let scan = if paths.is_empty() { &defaults[..] } else { paths };

    // Include new modules before they are staged. Definition checks still use
    // the same tracked files as the rename plan.
    for file in sources(root, scan, &["--cached", "--others", "--exclude-standard"])? {
        let src = std::fs::read_to_string(root.join(&file))?;

        for error in vocabulary.spelling_errors(&file, &src) {
            println!("{error}");
            left += 1;
        }
    }
    Ok(left)
}

fn check_definitions(root: &Path, paths: &[String], vocabulary: &Vocabulary) -> std::io::Result<usize> {
    let chosen = plan::read(root)?;
    let wanted = named(vocabulary);
    let mut left = 0;
    let mut walking = 0;

    for file in tracked(root, paths)? {
        let src = std::fs::read_to_string(root.join(&file))?;

        for definition in definitions(&src, &wanted) {
            let key = definition.key();
            let choice = chosen.get(&file).and_then(|keys| keys.get(&key));
            if choice.is_some_and(|right| right == KEEP) {
                continue;
            }
            if vocabulary.kept_at(&definition.word, &file) {
                continue;
            }
            if vocabulary.walking.contains(&definition.word) {
                walking += 1;
                continue;
            }
            let suggestion = choice.filter(|right| plan::settled(right)).cloned()
                .unwrap_or_else(|| vocabulary.suggestion(&definition.word, &file));
            let help = match suggestion.as_str() {
                "" => String::new(),
                _ => format!(". Use {suggestion}"),
            };
            println!("{file}:{}:{}: error: retired {key}{help}", definition.line + 1, definition.column + 1);
            left += 1;
        }
    }
    if walking > 0 {
        println!("{walking} definitions still hold a word from a (walking) section; `rename-words plan` lists them");
    }
    Ok(left)
}

fn check(root: &Path, paths: &[String]) -> std::io::Result<ExitCode> {
    let vocabulary = vocabulary::read(root)?;
    let left = match paths.split_first() {
        Some((flag, paths)) if flag == "--spelling" => check_spellings(root, paths, &vocabulary)?,
        _ => check_spellings(root, paths, &vocabulary)? + check_definitions(root, paths, &vocabulary)?,
    };

    Ok(match left {
        0 => ExitCode::SUCCESS,
        _ => ExitCode::FAILURE,
    })
}

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let (command, paths) = match arguments.split_first() {
        Some((command, paths)) => (command.as_str(), paths),
        None => ("", &[][..]),
    };
    let ran = root().and_then(|root| match command {
        "plan" => plan(&root, paths),
        "apply" => apply(&root, paths),
        "check" => check(&root, paths),
        "at" => at(&root, paths),
        "pick" => pick::pick(&root),
        _ => {
            eprintln!("usage: rename-words plan|pick|apply|check [PATH...] | at FILE:LINE OLD NEW...");
            Ok(ExitCode::from(2))
        },
    });

    match ran {
        Ok(code) => code,
        Err(fault) => {
            eprintln!("rename-words: {fault}");
            ExitCode::FAILURE
        },
    }
}

#[cfg(test)]
mod tests {
    use super::pointed;

    #[test]
    fn a_name_on_a_line_is_found_as_its_definition_or_as_a_local() {
        let src = "struct Size { wide: u32 }\nfn said(bytes: u64) -> String {\n    let \"said\" = said; said\n}\n";
        let field = pointed(src, 0, "wide").map(|found| found.key());
        let function = pointed(src, 1, "said").map(|found| (found.kind, found.column));
        let local = pointed(src, 1, "bytes").map(|found| (found.kind, found.column));
        let past_the_string = pointed(src, 2, "said").map(|found| found.column);

        assert_eq!(field.as_deref(), Some("wide field of Size"));
        assert_eq!(function, Some(("fn", 3)));
        assert_eq!(local, Some(("local", 8)));
        assert_eq!(past_the_string, Some(17));
        assert!(pointed(src, 0, "missing").is_none());
    }

    #[test]
    fn a_function_inside_an_impl_is_a_method_and_one_outside_is_not() {
        let src = "impl<T> Hand<T> where T: Copy {\n    pub fn asked() -> u8 { match 1 { _ => {} } 0 }\n    fn later() {}\n}\nfn asked() {}\nmod tests {\n    fn later() {}\n}\n";

        assert_eq!(pointed(src, 1, "asked").map(|found| found.kind), Some("method"));
        assert_eq!(pointed(src, 2, "later").map(|found| found.kind), Some("method"));
        assert_eq!(pointed(src, 4, "asked").map(|found| found.kind), Some("fn"));
        assert_eq!(pointed(src, 6, "later").map(|found| found.kind), Some("fn"));
    }
}
