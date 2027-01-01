//! EXPLICIT107 puts filesystem extraction behind a boundary that owns its
//! destination directory and expanded byte and entry budgets.

#![feature(rustc_private)]
#![warn(unused_extern_crates)]

extern crate rustc_ast;
extern crate rustc_hir;

use clippy_utils::{diagnostics::span_lint_and_help, expr_or_init};
use rustc_hir::def::{DefKind, Res};
use rustc_hir::{Expr, ExprKind, Node};
use rustc_lint::{LateContext, LateLintPass, LintContext};

dylint_linting::declare_late_lint! {
    /// EXPLICIT107: archive extraction uses a backend that owns confinement and budgets.
    pub EXPLICIT107_NO_UNCONFINED_ARCHIVE_EXTRACTION,
    Warn,
    "archive extraction needs a confined destination and explicit budgets"
}

#[derive(Clone, Copy)]
enum Archiver {
    Tar,
    SevenZip,
}

fn literal(expr: &Expr<'_>) -> Option<String> {
    let ExprKind::Lit(literal) = expr.kind else {
        return None;
    };
    match &literal.node {
        rustc_ast::LitKind::Str(value, _) => Some(value.to_string()),
        _ => None,
    }
}

fn program(cx: &LateContext<'_>, value: &Expr<'_>) -> Option<Archiver> {
    let value = expr_or_init(cx, value);
    let ExprKind::Path(ref qpath) = value.kind else {
        return None;
    };
    let Res::Def(DefKind::Ctor(..), constructor) = cx.qpath_res(qpath, value.hir_id) else {
        return None;
    };
    let variant = cx.tcx.parent(constructor);
    let owner = cx.tcx.parent(variant);
    if cx.tcx.crate_name(owner.krate).as_str() != "console_program_executables"
        || cx.tcx.item_name(owner).as_str() != "Program"
    {
        return None;
    }
    match cx.tcx.item_name(variant).as_str() {
        "Tar" => Some(Archiver::Tar),
        "SevenZip" => Some(Archiver::SevenZip),
        _ => None,
    }
}

fn named_program(value: &str) -> Option<Archiver> {
    match value.rsplit('/').next()? {
        "tar" | "bsdtar" | "gtar" => Some(Archiver::Tar),
        "7z" | "7za" | "7zz" => Some(Archiver::SevenZip),
        _ => None,
    }
}

fn command(cx: &LateContext<'_>, receiver: &Expr<'_>, remaining: u8) -> Option<Archiver> {
    if remaining == 0 {
        return None;
    }
    match receiver.kind {
        ExprKind::AddrOf(_, _, inner) => command(cx, inner, remaining - 1),
        ExprKind::MethodCall(_, inner, _, _) => {
            let id = cx.typeck_results().type_dependent_def_id(receiver.hir_id)?;
            let path = cx.tcx.def_path_str(id);
            if path == "console_device_external_programs::ExternalCommand::command" {
                program(cx, inner)
            } else if path.starts_with("std::process::Command::") {
                command(cx, inner, remaining - 1)
            } else {
                None
            }
        }
        ExprKind::Call(callee, [executable]) => {
            let ExprKind::Path(ref qpath) = callee.kind else {
                return None;
            };
            let Res::Def(DefKind::AssocFn, id) = cx.qpath_res(qpath, callee.hir_id) else {
                return None;
            };
            if cx.tcx.def_path_str(id) == "std::process::Command::new" {
                literal(expr_or_init(cx, executable)).as_deref().and_then(named_program)
            } else {
                None
            }
        }
        ExprKind::Path(ref qpath) => {
            let Res::Local(binding) = cx.qpath_res(qpath, receiver.hir_id) else {
                return None;
            };
            let (_, Node::LetStmt(local)) = cx
                .tcx
                .hir_parent_iter(binding)
                .find(|(_, node)| !matches!(node, Node::Pat(_)))?
            else {
                return None;
            };
            command(cx, local.init?, remaining - 1)
        }
        _ => None,
    }
}

fn extraction_flag(archiver: Archiver, word: &str) -> bool {
    match archiver {
        Archiver::SevenZip => matches!(word, "x" | "e"),
        Archiver::Tar => {
            if word.starts_with("--") {
                return matches!(word, "--extract" | "--get");
            }
            let flags = word.strip_prefix('-').unwrap_or(word);
            if !word.starts_with('-')
                && !flags.bytes().all(|letter| b"xzjJvpkmOf".contains(&letter))
            {
                return false;
            }
            flags
                .bytes()
                .take_while(|letter| !b"fCbFgHIKLNOTVWX".contains(letter))
                .any(|letter| letter == b'x')
        }
    }
}

fn extraction_arguments(
    cx: &LateContext<'_>,
    archiver: Archiver,
    method: &str,
    argument: &Expr<'_>,
) -> bool {
    let value = expr_or_init(cx, argument);
    match method {
        "std::process::Command::arg" => {
            literal(value).is_some_and(|word| extraction_flag(archiver, &word))
        }
        "std::process::Command::args" => {
            let ExprKind::Array(words) = clippy_utils::peel_hir_expr_refs(value).0.kind else {
                return false;
            };
            let mut words = words
                .iter()
                .map(|word| literal(expr_or_init(cx, word)))
                .take_while(|word| word.as_deref() != Some("--"))
                .flatten();
            match archiver {
                Archiver::Tar => words.any(|word| extraction_flag(archiver, &word)),
                Archiver::SevenZip => words
                    .find(|word| !word.starts_with('-'))
                    .is_some_and(|word| extraction_flag(archiver, &word)),
            }
        }
        _ => false,
    }
}

fn writes_archive(path: &str) -> bool {
    let (owner, method) = path.rsplit_once("::").unwrap_or_default();
    (owner.starts_with("tar::archive::Archive")
        || owner.starts_with("tar::Archive")
        || owner.starts_with("tar::entry::Entry")
        || owner.starts_with("tar::Entry"))
        && matches!(method, "unpack" | "unpack_in")
        || (owner.starts_with("zip::read::ZipArchive") || owner.starts_with("zip::ZipArchive"))
            && matches!(method, "extract" | "extract_unwrapped_root_dir")
}

impl<'tcx> LateLintPass<'tcx> for Explicit107NoUnconfinedArchiveExtraction {
    fn check_expr(&mut self, cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) {
        if expr.span.in_external_macro(cx.sess().source_map()) {
            return;
        }
        let (id, receiver, arguments) = match expr.kind {
            ExprKind::MethodCall(_, receiver, arguments, _) => {
                let Some(id) = cx.typeck_results().type_dependent_def_id(expr.hir_id) else {
                    return;
                };
                (id, receiver, arguments)
            }
            ExprKind::Call(callee, [receiver, arguments @ ..]) => {
                let ExprKind::Path(ref qpath) = callee.kind else {
                    return;
                };
                let Res::Def(DefKind::AssocFn, id) = cx.qpath_res(qpath, callee.hir_id) else {
                    return;
                };
                (id, receiver, arguments)
            }
            _ => return,
        };
        let path = cx.tcx.def_path_str(id);
        if !writes_archive(&path)
            && !(matches!(path.as_str(), "std::process::Command::arg" | "std::process::Command::args")
                && arguments.first().is_some_and(|argument| {
                    command(cx, receiver, 8)
                        .is_some_and(|archiver| extraction_arguments(cx, archiver, &path, argument))
                }))
        {
            return;
        }
        span_lint_and_help(
            cx,
            EXPLICIT107_NO_UNCONFINED_ARCHIVE_EXTRACTION,
            expr.span,
            "archive extraction crosses the filesystem boundary here",
            None,
            "use an extraction backend that confines writes to an opened destination and enforces \
             expanded byte and entry limits. At that backend's extraction site, document the \
             confinement and budgets in a local lint expectation",
        );
    }
}

#[test]
fn ui() {
    dylint_testing::ui_test(env!("CARGO_PKG_NAME"), "ui");
}
