//! EXPLICIT087: a read says how much it is willing to be handed.
//!
//! A read to EOF or a delimiter can keep consuming bytes as long as the stream
//! produces them. A read that collects those bytes can grow its buffer for as
//! long as that takes. A stream copy can grow its destination, and process
//! output capture can grow both stdout and stderr buffers.
//! A socket somebody else holds, the output of a program, an entry in an
//! archive that says it is small and inflates to whatever its maker liked --
//! each is a heap the size of somebody else's choosing, on a handheld with
//! one user and no swap to speak of. EXPLICIT055 and EXPLICIT057 ask a loop
//! and a wait for their end; this is the same question asked of a buffer.
//!
//! EXPLICIT064 asks it of a serde type, at the door. This rule asks it one
//! step earlier, where the bytes come in, and the spelling is the standard
//! library's own: `reader.take(limit)` is a reader that ends, so a
//! read over one is a read whose size is written at the site, and
//! what the limit is becomes a `const` with a name somebody had to choose.
//!
//! A whole-file read of a runtime path also needs a byte budget. Fixed paths
//! cover local files the program names directly, such as a sysfs attribute.
//! Child output needs a byte budget for both pipes and a separate deadline.
//!
//! It arrives `Warn`.
#![feature(rustc_private)]
#![warn(unused_extern_crates)]

extern crate rustc_hir;
extern crate rustc_middle;

use clippy_utils::diagnostics::span_lint_and_help;
use rustc_hir::def::{DefKind, Res};
use rustc_hir::{Expr, ExprKind, Mutability, Node, PatKind};
use rustc_lint::{LateContext, LateLintPass, LintContext};
use rustc_middle::ty;

dylint_linting::declare_late_lint! {
    /// EXPLICIT087: reads to EOF or a delimiter, whole-file reads of runtime
    /// paths, and subprocess output capture need a byte budget.
    pub EXPLICIT087_NO_UNBOUNDED_READ,
    Warn,
    "a read or subprocess capture must have an explicit byte limit"
}

fn reads_without_a_limit(path: &str) -> bool {
    matches!(
        path,
        "std::io::Read::read_to_end"
            | "std::io::Read::read_to_string"
            | "std::io::read_to_string"
            | "std::io::copy"
            | "std::io::BufRead::read_line"
            | "std::io::BufRead::read_until"
            | "std::io::BufRead::skip_until"
            | "std::io::BufRead::lines"
            | "std::io::BufRead::split"
    )
}

fn ends(cx: &LateContext<'_>, reader: &Expr<'_>) -> bool {
    match cx.typeck_results().expr_ty_adjusted(reader).peel_refs().kind() {
        ty::Adt(made, _) => cx.tcx.def_path_str(made.did()) == "std::io::Take",
        _ => false,
    }
}

fn fixed_path(cx: &LateContext<'_>, path: &Expr<'_>, remaining: u8) -> bool {
    match path.kind {
        ExprKind::Lit(_) => true,
        ExprKind::AddrOf(_, _, value) => fixed_path(cx, value, remaining),
        ExprKind::Path(ref qpath) => match cx.qpath_res(qpath, path.hir_id) {
            Res::Def(DefKind::Const { .. } | DefKind::AssocConst { .. }, _) => true,
            Res::Local(binding) if remaining > 0 => match cx.tcx.parent_hir_node(binding) {
                Node::LetStmt(local)
                    if matches!(local.pat.kind, PatKind::Binding(mode, ..) if mode.1 == Mutability::Not) =>
                {
                    local.init.is_some_and(|value| fixed_path(cx, value, remaining - 1))
                }
                _ => false,
            },
            _ => false,
        },
        ExprKind::Call(callee, [argument]) => {
            let ExprKind::Path(ref qpath) = callee.kind else {
                return false;
            };
            let Res::Def(DefKind::AssocFn, id) = cx.qpath_res(qpath, callee.hir_id) else {
                return false;
            };
            cx.tcx.def_path_str(id) == "std::path::Path::new" && fixed_path(cx, argument, remaining)
        }
        _ => false,
    }
}

impl<'tcx> LateLintPass<'tcx> for Explicit087NoUnboundedRead {
    fn check_expr(&mut self, cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) {
        if expr.span.in_external_macro(cx.sess().source_map()) {
            return;
        }

        let (id, reader) = match expr.kind {
            ExprKind::MethodCall(_, receiver, _, _) => {
                let Some(id) = cx.typeck_results().type_dependent_def_id(expr.hir_id) else {
                    return;
                };

                (id, receiver)
            }
            ExprKind::Call(called, [reader, ..]) => {
                let ExprKind::Path(ref qpath) = called.kind else {
                    return;
                };

                let Res::Def(DefKind::Fn | DefKind::AssocFn, id) = cx.qpath_res(qpath, called.hir_id)
                else {
                    return;
                };

                (id, reader)
            }
            _ => return,
        };

        let definition = cx
            .tcx
            .opt_associated_item(id)
            .and_then(|item| item.trait_item_def_id())
            .unwrap_or(id);
        let named = cx.tcx.def_path_str(definition);

        let (message, help) = match named.as_str() {
            "std::fs::read" | "std::fs::read_to_string" if !fixed_path(cx, reader, 4) => (
                format!("`{named}` reads a runtime path with no byte limit"),
                "open the file and enforce a byte budget while reading it. Handle reaching the \
                 budget as a distinct outcome. A metadata size check alone leaves the read unbounded",
            ),
            "std::process::Command::output" | "std::process::Child::wait_with_output" => (
                format!("`{named}` waits and captures subprocess output without limits"),
                "use a subprocess runner that drains both pipes with a shared byte budget and \
                 enforces a deadline, including cleanup when either limit is reached",
            ),
            named if reads_without_a_limit(named) && !ends(cx, reader) => (
                format!("`{named}` reads for as long as the other end goes on writing"),
                "read through `take(LIMIT)`, with the limit a `const` whose name says what it is the \
                 most of, and decide what a stream that reached it means. Where the other end is this \
                 desktop's own and what it sends is already bounded, allow this rule here and let the \
                 reason say by what",
            ),
            _ => return,
        };

        span_lint_and_help(
            cx,
            EXPLICIT087_NO_UNBOUNDED_READ,
            expr.span,
            message,
            None,
            help,
        );
    }
}

#[test]
fn ui() {
    dylint_testing::ui_test_example(env!("CARGO_PKG_NAME"), "main");
}
