//! Inventory the unsafe Rust syntax in every owned source file, including
//! files that are inactive for the host's feature and target configuration.

#![feature(rustc_private)]
#![forbid(unsafe_code)]

extern crate rustc_driver;
extern crate rustc_lexer;

#[path = "../crates/console-core-state-machine-contract/src/portable.rs"]
pub mod portable;

#[path = "../crates/console-core-state-machine-contract/src/scope.rs"]
mod scope;

#[path = "../crates/console-core-never/src/never.rs"]
mod never;

pub use never::Never;

use portable::Effect;
use rustc_lexer::{FrontmatterAllowed, TokenKind, tokenize};
use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::io::{self, Write};
use std::path::Path;
use std::process::{Command, ExitCode};
use std::{env, fs};

type Inventory = BTreeMap<(String, String), usize>;
type Failure = Box<dyn Error>;

const BASELINE: &str = "tools/unsafe-rust-baseline.txt";
const KERNEL_BASELINE: &str = "tools/unsafe-rust-kernel-baseline.txt";
const VULKAN_BASELINE: &str = "tools/unsafe-rust-vulkan-baseline.txt";
const VULKAN_ADAPTER: &str = "crates/console-operating-system-linux-vulkan/";

trait AuditServices {
  fn git(&mut self, arguments: &[&str]) -> io::Result<Vec<u8>>;

  fn regular_file(&mut self, at: &Path) -> bool;

  fn read_text(&mut self, at: &Path) -> io::Result<String>;
}

struct LocalAudit;

impl AuditServices for LocalAudit {
  fn git(&mut self, arguments: &[&str]) -> io::Result<Vec<u8>> {
    let output = Command::new("git").args(arguments).output()?;
    if !output.status.success() {
      return Err(io::Error::other(
        String::from_utf8_lossy(&output.stderr).into_owned(),
      ));
    }

    Ok(output.stdout)
  }

  fn regular_file(&mut self, at: &Path) -> bool {
    at.is_file()
  }

  fn read_text(&mut self, at: &Path) -> io::Result<String> {
    fs::read_to_string(at)
  }
}

fn tracked_sources(services: &mut impl AuditServices) -> Result<BTreeSet<String>, Failure> {
  let files = services.git(&[
    "ls-files",
    "-z",
    "--cached",
    "--others",
    "--exclude-standard",
  ])?;
  let files = String::from_utf8(files)?;
  Ok(
    files
      .split_terminator('\0')
      .flat_map(|path| path.ends_with(".rs").then(|| path.to_owned()))
      .collect(),
  )
}

fn kernel_source(path: &str) -> bool {
  path.starts_with("crates/console-kernel/")
    || path.starts_with("crates/console-operating-system-unified-extensible-firmware-interface/")
    || path.starts_with("tools/explicit-rust/explicit118_no_unowned_device_access/ui/")
    || path.starts_with("tools/explicit-rust/explicit120_no_unreviewed_kernel_unsafe/ui/")
}

fn sites(source: &str, kernel: bool) -> Vec<String> {
  let mut offset = 0;
  let mut lines: Vec<Vec<&str>> = vec![Vec::new()];
  let mut matches = Vec::new();
  let mut pending_attribute = false;
  let mut attribute_depth = 0usize;
  let mut previous = ("", 0);

  for token in tokenize(source, FrontmatterAllowed::Yes) {
    let start = offset;
    offset += token.len as usize;
    let spelling = &source[start..offset];
    let line = lines.len() - 1;

    if !matches!(
      token.kind,
      TokenKind::Whitespace | TokenKind::LineComment { .. } | TokenKind::BlockComment { .. }
    ) {
      match spelling {
        "#" if attribute_depth == 0 => pending_attribute = true,
        "!" if pending_attribute => {}
        "[" if pending_attribute || attribute_depth > 0 => {
          pending_attribute = false;
          attribute_depth += 1;
        }
        "]" if attribute_depth > 0 => attribute_depth -= 1,
        _ => pending_attribute = false,
      }

      if spelling == "unsafe"
        || (attribute_depth > 0
          && matches!(
            spelling,
            "no_mangle" | "export_name" | "link_section" | "naked"
          )
          && previous.0 != "(")
      {
        matches.push((line, attribute_depth > 0));
      }
      if spelling == "!"
        && (matches!(previous.0, "global_asm" | "naked_asm") || (kernel && previous.0 == "asm"))
      {
        matches.push((previous.1, false));
      }
      if kernel && matches!(spelling, "read_volatile" | "write_volatile") {
        matches.push((line, false));
      }
      previous = (spelling, line);
      lines[line].push(spelling);
    }

    lines.extend(spelling.matches('\n').map(|_| Vec::new()));
  }

  matches
    .into_iter()
    .map(|(line, attribute)| {
      let mut anchor = lines[line].join(" ");
      if kernel && !attribute {
        // Keep the entire block or assembly invocation. A change to a later
        // instruction must invalidate the entry even when its first line stays.
        let mut depth = 0i64;
        for (index, tokens) in lines.iter().enumerate().skip(line) {
          if index != line {
            anchor.push_str(" | ");
            anchor.push_str(&tokens.join(" "));
          }
          for token in tokens {
            match *token {
              "{" | "[" | "(" => depth += 1,
              "}" | "]" | ")" => depth -= 1,
              _ => {}
            }
          }
          if depth <= 0 {
            break;
          }
        }
      } else if attribute || anchor.ends_with('{') || anchor.ends_with("unsafe") {
        if let Some(next) = lines[line + 1..]
          .iter()
          .find(|tokens| !tokens.is_empty() && (!attribute || tokens.first() != Some(&"#")))
        {
          anchor.push_str(" | ");
          anchor.push_str(&next.join(" "));
        }
      }
      anchor.replace('\t', "\\t").replace('\n', "\\n")
    })
    .collect()
}

fn inventory(services: &mut impl AuditServices) -> Result<Inventory, Failure> {
  let mut found = Inventory::new();
  for file in tracked_sources(services)? {
    let at = Path::new(&file);
    if !services.regular_file(at) {
      continue;
    }
    for anchor in sites(&services.read_text(at)?, kernel_source(&file)) {
      *found.entry((file.clone(), anchor)).or_default() += 1;
    }
  }
  Ok(found)
}

fn baseline(text: &str) -> Result<Inventory, Box<dyn Error>> {
  let mut entries = Inventory::new();
  for line in text.lines() {
    if line.starts_with('#') {
      continue;
    }
    let [file, count, anchor] = line.splitn(3, '\t').collect::<Vec<_>>()[..] else {
      return Err(io::Error::other(format!("invalid baseline entry: {line}")).into());
    };
    let count = count.parse()?;
    if count == 0
      || entries
        .insert((file.to_owned(), anchor.to_owned()), count)
        .is_some()
    {
      return Err(io::Error::other(format!("invalid baseline count: {line}")).into());
    }
  }
  Ok(entries)
}

fn compare(actual: &Inventory, permitted: &Inventory, message: &str) -> bool {
  let mut equal_or_smaller = true;
  for ((file, anchor), count) in actual {
    let previous = permitted
      .get(&(file.clone(), anchor.clone()))
      .copied()
      .unwrap_or(0);
    if *count > previous {
      eprintln!("{file}: {message} ({previous} → {count}): {anchor}");
      equal_or_smaller = false;
    }
  }
  equal_or_smaller
}

fn renamed_sources(
  base: &str,
  services: &mut impl AuditServices,
) -> Result<BTreeMap<String, String>, Failure> {
  let changes = services.git(&[
    "diff",
    "--name-status",
    "-z",
    "--find-renames",
    base,
    "HEAD",
    "--",
  ])?;
  let text = std::str::from_utf8(&changes)?;
  let mut fields = text.split_terminator('\0');
  let mut renamed = BTreeMap::new();

  while let Some(status) = fields.next() {
    let from = fields
      .next()
      .ok_or_else(|| io::Error::other("missing changed path"))?;
    if status.starts_with('R') {
      let to = fields
        .next()
        .ok_or_else(|| io::Error::other("missing renamed path"))?;
      renamed.insert(from.to_owned(), to.to_owned());
    }
  }

  Ok(renamed)
}

// Match reviewed changes to surrounding syntax that leave the unsafe operation intact.
fn reviewed_anchor(file: &str, anchor: String) -> String {
  match file {
    "crates/console-operating-system-unified-extensible-firmware-interface/src/boot.rs"
      if anchor == "# [ unsafe ( no_mangle ) ] | dylint_lib = \"explicit066_no_heap_after_init\" ," =>
    {
      "# [ unsafe ( no_mangle ) ] | pub extern \"efiapi\" fn efi_main ( image : * const c_void , system : * const SystemTable ) - > Status {".into()
    }
    "crates/console-operating-system-unix-signals/src/lib.rs" => anchor.replace(
      "signal ( which . as_raw ( ) , disposition )",
      "signal ( i32 : : from ( which ) , disposition )",
    ),
    "crates/console-browser-renderer-webkit/src/wpe.rs" => match anchor.as_str() {
      "None = > unsafe { wpe_buffer_import_to_pixels ( raw , & mut failure ) } ," =>
        "BufferKind : : Imported = > unsafe { wpe_buffer_import_to_pixels ( raw , & mut failure ) } ,".into(),
      "Some ( ( ) ) = > u64 : : from ( unsafe { wpe_buffer_shm_get_stride ( raw ) } ) ," =>
        "BufferKind : : SharedMemory = > u64 : : from ( unsafe { wpe_buffer_shm_get_stride ( raw ) } ) ,".into(),
      "Some ( ( ) ) = > unsafe { wpe_buffer_shm_get_data ( raw ) } ," =>
        "BufferKind : : SharedMemory = > unsafe { wpe_buffer_shm_get_data ( raw ) } ,".into(),
      "Some ( ( ) ) = > unsafe { g_main_loop_run ( state . main_loop ) } ," =>
        "MainLoopReadiness : : Ready = > unsafe { g_main_loop_run ( state . main_loop ) } ,".into(),
      _ => anchor,
    },
    "crates/console-core-single-instruction-multiple-data-x86/src/lib.rs"
      if anchor == "unsafe { | match ( SHIFT = = 12 & & output . len ( ) < 32 ) . then_some ( ( ) ) {" =>
    {
      "unsafe { | match RowBlendKernel : : from ( SHIFT = = 12 & & output . len ( ) < 32 ) {".into()
    }
    _ => anchor,
  }
}

fn unchanged_budget(
  base: &str,
  path: &str,
  expected: &Inventory,
  renamed: &BTreeMap<String, String>,
  services: &mut impl AuditServices,
) -> Result<bool, Failure> {
  let exists = services.git(&["ls-tree", "--name-only", base, "--", path])?;
  if exists.is_empty() {
    eprintln!("Unsafe Rust inventory introduced on this branch: {path}.");
    return Ok(true);
  }

  let previous = services.git(&["show", &format!("{base}:{path}")])?;
  let previous = baseline(std::str::from_utf8(&previous)?)?;
  let previous = previous
    .into_iter()
    .map(|((file, anchor), count)| {
      let path = renamed.get(&file).cloned().unwrap_or(file);
      let anchor = reviewed_anchor(&path, anchor);
      ((path, anchor), count)
    })
    .collect();

  Ok(compare(expected, &previous, "unsafe Rust baseline grew"))
}

#[must_use]
fn run<'request, Dependency: AuditServices>(
  arguments: &'request [String],
  output: &'request mut impl Write,
) -> impl Effect<bool, Failure, Dependency> + 'request {
  move |services: &mut Dependency| audit(arguments, output, services)
}

fn audit(
  arguments: &[String],
  out: &mut impl Write,
  services: &mut impl AuditServices,
) -> Result<bool, Failure> {
  let (kernel, other): (Inventory, Inventory) = inventory(services)?
    .into_iter()
    .partition(|((file, _), _)| kernel_source(file));
  let (vulkan, general): (Inventory, Inventory) = other
    .into_iter()
    .partition(|((file, _), _)| file.starts_with(VULKAN_ADAPTER));
  match arguments {
    [mode] if matches!(mode.as_str(), "--inventory" | "--inventory-vulkan" | "--inventory-kernel") => {
      let sites = match mode.as_str() {
        "--inventory-kernel" => kernel,
        "--inventory-vulkan" => vulkan,
        _ => general,
      };
      writeln!(out, "# Unsafe Rust sites. Generated by just unsafe-rust {mode}.")?;
      writeln!(
        out,
        "# Path, occurrence count, and source anchor, separated by tabs."
      )?;
      for ((file, anchor), count) in sites {
        writeln!(out, "{file}\t{count}\t{anchor}")?;
      }
      Ok(true)
    }
    [] | [_] => {
      let expected = baseline(&services.read_text(Path::new(BASELINE))?)?;
      let expected_vulkan = baseline(&services.read_text(Path::new(VULKAN_BASELINE))?)?;
      let expected_kernel = baseline(&services.read_text(Path::new(KERNEL_BASELINE))?)?;
      let within_budget = compare(&general, &expected, "new unsafe Rust")
        & compare(&kernel, &expected_kernel, "new kernel unsafe Rust")
        & compare(&vulkan, &expected_vulkan, "new Vulkan unsafe Rust");
      let current = compare(&expected, &general, "remove stale baseline entry")
        & compare(&expected_kernel, &kernel, "remove stale kernel baseline entry")
        & compare(&expected_vulkan, &vulkan, "remove stale Vulkan baseline entry");
      let shrink_only = match arguments.first() {
        Some(base) => {
          let renamed = renamed_sources(base, services)?;
          let general_ok = unchanged_budget(base, BASELINE, &expected, &renamed, services)?;
          let vulkan_ok = unchanged_budget(base, VULKAN_BASELINE, &expected_vulkan, &renamed, services)?;
          let kernel_ok = unchanged_budget(base, KERNEL_BASELINE, &expected_kernel, &renamed, services)?;
          general_ok && vulkan_ok && kernel_ok
        }
        None => true,
      };
      if within_budget && current && shrink_only {
        let count: usize = general.values().sum();
        let vulkan_count: usize = vulkan.values().sum();
        let kernel_count: usize = kernel.values().sum();
        writeln!(out, "{count} unsafe Rust sites across {} source anchors, {vulkan_count} sites in the Linux Vulkan adapter and {kernel_count} kernel and fixture sites", general.len())?;
      }
      Ok(within_budget && current && shrink_only)
    }
    _ => Err(io::Error::other("usage: unsafe-rust [--inventory | --inventory-vulkan | --inventory-kernel | BASE-REVISION]").into()),
  }
}

fn main() -> ExitCode {
  let arguments: Vec<_> = env::args().skip(1).collect();
  match run(&arguments, &mut io::stdout().lock()).run(&mut LocalAudit) {
    Ok(true) => ExitCode::SUCCESS,
    Ok(false) => ExitCode::FAILURE,
    Err(error) => {
      eprintln!("unsafe-rust: {error}");
      ExitCode::FAILURE
    }
  }
}

#[cfg(test)]
mod tests {
  use super::sites;

  #[test]
  fn finds_inactive_items_and_raw_attributes_outside_comments_and_strings() {
    let source = r##"
            // unsafe {}
            const EXAMPLE: &str = r#"unsafe { }"#;
            #[cfg(any())]
            unsafe impl Send for Example {}
            #[unsafe(no_mangle)]
            #[cfg_attr(any(), export_name = "somewhere")]
            #[cfg_attr(any(), unsafe(link_section = ".text"))]
            extern "C" fn symbol() {}
            core::arch::global_asm!("");
        "##;

    assert_eq!(sites(source, false).len(), 5);
  }

  #[test]
  fn kernel_review_covers_later_operations_and_inactive_assembly() {
    let source = "#[cfg(any())]\nunsafe {\n first();\n p.write_volatile(1);\n asm!(\"nop\");\n}";
    let before = sites(source, true);
    assert_eq!(before.len(), 3);
    let after = sites(&source.replace("1", "2"), true);
    assert_ne!(before, after);
    assert!(
      after
        .iter()
        .any(|entry| entry.contains("first") && entry.contains("2"))
    );
  }
}
