//! Keep grapheme clusters intact when shortening text.
#![feature(rustc_private)]

extern crate rustc_hir;
extern crate rustc_middle;

#[path = "../../shared/call.rs"]
mod call;

use clippy_utils::diagnostics::span_lint_and_help;
use clippy_utils::sym;
use rustc_hir::LangItem;
use rustc_hir::{Expr, def_id::LOCAL_CRATE};
use rustc_lint::{LateContext, LateLintPass, LintContext};

dylint_linting::declare_late_lint! {
    /// EXPLICIT130: Keep grapheme clusters intact when shortening text.
    pub EXPLICIT130_GRAPHEME_TRUNCATION,
    Warn,
    "Keep grapheme clusters intact when shortening text"
}

fn adapter<'tcx>(
  cx: &LateContext<'tcx>,
  expr: &'tcx Expr<'tcx>,
  name: &str,
) -> Option<&'tcx Expr<'tcx>> {
  let (id, input, _) = call::resolve(cx, expr)?;
  if cx.tcx.item_name(id).as_str() == name
    && cx
      .tcx
      .trait_of_assoc(id)
      .is_some_and(|owner| cx.tcx.is_diagnostic_item(sym::Iterator, owner))
  {
    return input;
  }
  None
}

impl<'tcx> LateLintPass<'tcx> for Explicit130GraphemeTruncation {
  fn check_expr(&mut self, cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) {
    if !expr.span.in_external_macro(cx.sess().source_map())
      && cx.tcx.crate_name(LOCAL_CRATE).as_str() != "console_core_text_boundaries"
      && let Some(selected) = adapter(cx, expr, "collect")
      && let Some(output) = cx.typeck_results().expr_ty(expr).ty_adt_def()
      && cx.tcx.is_lang_item(output.did(), LangItem::String)
      && let Some(input) = adapter(cx, selected, "take").or_else(|| adapter(cx, selected, "skip"))
      && let Some((chars, _, _)) = call::resolve(cx, input)
      && cx.tcx.is_diagnostic_item(sym::str_chars, chars)
    {
      span_lint_and_help(
        cx,
        EXPLICIT130_GRAPHEME_TRUNCATION,
        selected.span,
        "cutting a string by Unicode scalar count can split a visible character",
        None,
        "for user-visible text use `console_core_text_boundaries::UnicodeSegmentation` and `graphemes(ClusterKind::Extended)` before taking or skipping clusters",
      );
    }
  }
}

#[test]
fn ui() {
  let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
  dylint_testing::ui_test(env!("CARGO_PKG_NAME"), fixtures);
}
