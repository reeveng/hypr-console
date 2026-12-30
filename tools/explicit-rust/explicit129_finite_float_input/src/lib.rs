//! Parse finite numbers through console-core-finite-numbers.
#![feature(rustc_private)]

extern crate rustc_hir;
extern crate rustc_middle;

#[path = "../../shared/call.rs"]
mod call;

use clippy_utils::diagnostics::span_lint_and_help;
use clippy_utils::sym;
use rustc_hir::{Expr, def_id::LOCAL_CRATE};
use rustc_lint::{LateContext, LateLintPass, LintContext};
use rustc_middle::ty::{self, FloatTy};

dylint_linting::declare_late_lint! {
    /// EXPLICIT129: Parse finite numbers through console-core-finite-numbers.
    pub EXPLICIT129_FINITE_FLOAT_INPUT,
    Warn,
    "Parse finite numbers through console-core-finite-numbers"
}

impl<'tcx> LateLintPass<'tcx> for Explicit129FiniteFloatInput {
  fn check_expr(&mut self, cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) {
    if expr.span.in_external_macro(cx.sess().source_map())
      || cx.tcx.crate_name(LOCAL_CRATE).as_str() == "console_core_finite_numbers"
    {
      return;
    }
    let Some((id, Some(_), [])) = call::resolve(cx, expr) else {
      return;
    };
    if cx.tcx.crate_name(id.krate).as_str() != "core"
      || !matches!(cx.tcx.item_name(id).as_str(), "parse" | "from_str")
    {
      return;
    }
    let ty::Adt(result, args) = cx.typeck_results().expr_ty(expr).kind() else {
      return;
    };
    if cx.tcx.is_diagnostic_item(sym::Result, result.did())
      && matches!(args.type_at(0).kind(), ty::Float(FloatTy::F64))
    {
      span_lint_and_help(
        cx,
        EXPLICIT129_FINITE_FLOAT_INPUT,
        expr.span,
        "parsing an f64 accepts NaN and infinity, including overflow to infinity",
        None,
        "parse `console_core_finite_numbers::FiniteF64` and handle `ParseError`. Convert with `f64::from` where arithmetic needs the primitive",
      );
    }
  }
}

#[test]
fn ui() {
  let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
  dylint_testing::ui_test(env!("CARGO_PKG_NAME"), fixtures);
}
