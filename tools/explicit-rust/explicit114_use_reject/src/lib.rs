//! EXPLICIT114 asks predicates to name the items they discard.
#![feature(rustc_private)]

extern crate rustc_hir;

use clippy_utils::{diagnostics::span_lint_and_help, sym};
use rustc_hir::{Expr, ExprKind, def::DefKind};
use rustc_lint::{LateContext, LateLintPass, LintContext};

dylint_linting::declare_late_lint! {
    /// EXPLICIT114: express exclusions with `reject`.
    pub EXPLICIT114_USE_REJECT,
    Deny,
    "a predicate should name the items to discard"
}

impl<'tcx> LateLintPass<'tcx> for Explicit114UseReject {
  fn check_expr(&mut self, cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) {
    if expr.span.in_external_macro(cx.sess().source_map()) {
      return;
    }
    let (definition, span) = match expr.kind {
      ExprKind::MethodCall(segment, ..) => (
        cx.typeck_results().type_dependent_def_id(expr.hir_id),
        segment.ident.span,
      ),
      ExprKind::Path(ref path) => (cx.qpath_res(path, expr.hir_id).opt_def_id(), expr.span),
      _ => return,
    };
    let Some(id) = definition else { return };
    if cx.tcx.def_kind(id) != DefKind::AssocFn {
      return;
    }
    let name = cx.tcx.item_name(id);
    if !matches!(name.as_str(), "filter" | "filter_map") {
      return;
    }
    let iterator = cx
      .tcx
      .trait_of_assoc(id)
      .is_some_and(|owner| cx.tcx.is_diagnostic_item(sym::Iterator, owner));
    let option = cx.tcx.inherent_impl_of_assoc(id).is_some_and(|owner| {
      cx.tcx
        .type_of(owner)
        .instantiate_identity()
        .skip_norm_wip()
        .ty_adt_def()
        .is_some_and(|adt| cx.tcx.is_diagnostic_item(sym::Option, adt.did()))
    });
    let help = match (name.as_str(), iterator, option) {
      ("filter_map", true, _) => "use `flat_map` when mapping to an optional value",
      ("filter", true, _) => {
        "import `console_core_iteration::Reject` and use `reject` with the opposite predicate"
      }
      ("filter", _, true) => {
        "import `console_core_iteration::RejectSome` and use `reject` with the opposite predicate"
      }
      _ => return,
    };
    span_lint_and_help(
      cx,
      EXPLICIT114_USE_REJECT,
      span,
      "name the items to discard",
      None,
      help,
    );
  }
}

#[test]
fn ui() {
  let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
  dylint_testing::ui_test(env!("CARGO_PKG_NAME"), fixtures);
}
