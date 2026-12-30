//! Use the shared bounded reader when a complete input must fit.
#![feature(rustc_private)]

extern crate rustc_hir;
extern crate rustc_middle;

#[path = "../../shared/call.rs"]
mod call;

use clippy_utils::diagnostics::span_lint_and_help;
use rustc_hir::{Expr, def_id::LOCAL_CRATE};
use rustc_lint::{LateContext, LateLintPass, LintContext};
use rustc_middle::ty::print::with_no_trimmed_paths;

dylint_linting::declare_late_lint! {
    /// EXPLICIT128: Use the shared bounded reader when a complete input must fit.
    pub EXPLICIT128_OWNED_BOUNDED_READS,
    Warn,
    "Use the shared bounded reader when a complete input must fit"
}

impl<'tcx> LateLintPass<'tcx> for Explicit128OwnedBoundedReads {
  fn check_expr(&mut self, cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) {
    if expr.span.in_external_macro(cx.sess().source_map())
      || cx.tcx.crate_name(LOCAL_CRATE).as_str() == "console_core_bounded_reads"
    {
      return;
    }
    let Some((id, Some(reader), _)) = call::resolve(cx, expr) else {
      return;
    };
    if cx.tcx.crate_name(id.krate).as_str() != "std" {
      return;
    }
    let helper = match cx.tcx.item_name(id).as_str() {
      "read_to_end" => "bytes",
      "read_to_string" => "text",
      _ => return,
    };
    let ty = cx.typeck_results().expr_ty(reader).peel_refs();
    if let Some(adt) = ty.ty_adt_def()
      && with_no_trimmed_paths!(cx.tcx.def_path_str(adt.did())) == "std::io::Take"
      && matches!(
        with_no_trimmed_paths!(cx.tcx.def_path_str(id)).as_str(),
        "std::io::Read::read_to_end"
          | "std::io::Read::read_to_string"
          | "std::io::read_to_string"
      )
    {
      span_lint_and_help(
        cx,
        EXPLICIT128_OWNED_BOUNDED_READS,
        expr.span,
        "reading a capped stream to EOF can silently accept a truncated input",
        None,
        format!(
          "use `console_core_bounded_reads::{helper}(limit)` on the original reader to report `ReadError::TooLong`. Keep `take` for intentional prefixes or framed data"
        ),
      );
    }
  }
}

#[test]
fn ui() {
  let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
  dylint_testing::ui_test(env!("CARGO_PKG_NAME"), fixtures);
}
