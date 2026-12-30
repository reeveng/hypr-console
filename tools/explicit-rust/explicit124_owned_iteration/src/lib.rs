//! Repeating unit supplies no data. The step itself decides when to stop.
#![feature(rustc_private)]

extern crate rustc_hir;
extern crate rustc_middle;

#[path = "../../shared/call.rs"]
mod call;

use clippy_utils::{
  diagnostics::span_lint_and_help, higher::ForLoop, sym, ty::get_iterator_item_ty,
};
use rustc_hir::{Expr, def_id::LOCAL_CRATE};
use rustc_lint::{LateContext, LateLintPass, LintContext};
use rustc_middle::ty::{self, print::with_no_trimmed_paths};

dylint_linting::declare_late_lint! {
    /// EXPLICIT124: express repeated state transitions with `iterate`.
    pub EXPLICIT124_OWNED_ITERATION,
    Warn,
    "repeated unit drives an open-ended iteration"
}

fn source<'tcx>(cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) -> Option<&'tcx Expr<'tcx>> {
  if let Some(walk) = ForLoop::hir(expr) {
    return Some(walk.arg);
  }
  let (method, receiver, _) = call::resolve(cx, expr)?;
  let owner = cx.tcx.trait_of_assoc(method)?;
  if cx.tcx.is_diagnostic_item(sym::Iterator, owner)
    && matches!(
      cx.tcx.item_name(method).as_str(),
      "try_fold"
        | "fold"
        | "try_for_each"
        | "for_each"
        | "find_map"
        | "find"
        | "any"
        | "all"
        | "scan"
    )
  {
    return receiver;
  }
  None
}

impl<'tcx> LateLintPass<'tcx> for Explicit124OwnedIteration {
  fn check_expr(&mut self, cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) {
    if cx.tcx.crate_name(LOCAL_CRATE).as_str() == "console_core_iteration" {
      return;
    }
    let Some(input) = source(cx, expr) else {
      return;
    };
    if input.span.in_external_macro(cx.sess().source_map()) {
      return;
    }
    // Read the iterator type so a local binding still counts, while take(n),
    // repeat_n, zip and ordinary finite folds retain their own termination.
    let iter = cx.typeck_results().expr_ty(input).peel_refs();
    let ty::Adt(adt, _) = iter.kind() else {
      return;
    };
    if cx.tcx.crate_name(adt.did().krate).as_str() == "core"
      && matches!(
        with_no_trimmed_paths!(cx.tcx.def_path_str(adt.did())).as_str(),
        "std::iter::Repeat"
          | "core::iter::Repeat"
          | "std::iter::RepeatWith"
          | "core::iter::RepeatWith"
      )
      && get_iterator_item_ty(cx, iter).is_some_and(|item| item.is_unit())
    {
      span_lint_and_help(
        cx,
        EXPLICIT124_OWNED_ITERATION,
        input.span,
        "an endless repetition of `()` is driving a sequence of steps",
        None,
        "use `console_core_iteration::iterate` with `Step::Again` and `Step::Halt`. Carry the stopping condition in the state",
      );
    }
  }
}

#[test]
fn ui() {
  let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
  dylint_testing::ui_test(env!("CARGO_PKG_NAME"), fixtures);
}
