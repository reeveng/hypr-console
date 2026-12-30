//! Keep checked machine-width conversions at the indexing boundary.
#![feature(rustc_private)]

extern crate rustc_hir;
extern crate rustc_middle;

#[path = "../../shared/call.rs"]
mod call;
#[path = "../../shared/integer_conversion.rs"]
mod integer_conversion;

use clippy_utils::diagnostics::span_lint_and_help;
use rustc_hir::{Expr, def_id::LOCAL_CRATE};
use rustc_lint::{LateContext, LateLintPass, LintContext};
use rustc_middle::ty::{self, IntTy, UintTy};

dylint_linting::declare_late_lint! {
    /// EXPLICIT141: name checked conversions to a machine index or offset.
    pub EXPLICIT141_CHECKED_POSITIONS,
    Warn,
    "a checked conversion bypasses the workspace position helpers"
}

impl<'tcx> LateLintPass<'tcx> for Explicit141CheckedPositions {
  fn check_expr(&mut self, cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) {
    if expr.span.in_external_macro(cx.sess().source_map())
      || cx.tcx.crate_name(LOCAL_CRATE).as_str() == "console_core_number_conversion"
    {
      return;
    }
    let Some((_, to)) = integer_conversion::widths(cx, expr) else {
      return;
    };
    let helper = match to.kind() {
      ty::Uint(UintTy::Usize) => "checked_index",
      ty::Int(IntTy::Isize) => "checked_offset",
      _ => return,
    };
    span_lint_and_help(
      cx,
      EXPLICIT141_CHECKED_POSITIONS,
      expr.span,
      format!("this conversion produces a machine-sized `{to}`"),
      None,
      format!(
        "use `console_core_number_conversion::{helper}` and keep the same conversion error handling"
      ),
    );
  }
}

#[test]
fn ui() {
  let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
  dylint_testing::ui_test(env!("CARGO_PKG_NAME"), fixtures);
}
