//! Share lowercase substring searches across applications.
#![feature(rustc_private)]

extern crate rustc_hir;
extern crate rustc_middle;

#[path = "../../shared/call.rs"]
mod call;

use clippy_utils::diagnostics::span_lint_and_help;
use rustc_hir::{Expr, LangItem, def_id::LOCAL_CRATE};
use rustc_lint::{LateContext, LateLintPass, LintContext};

dylint_linting::declare_late_lint! {
    /// EXPLICIT139: use the same search policy for queries and names.
    pub EXPLICIT139_OWNED_SEARCH,
    Warn,
    "a lowercase substring search duplicates workspace text matching"
}

fn string_method<'tcx>(
  cx: &LateContext<'tcx>,
  expr: &'tcx Expr<'tcx>,
  name: &str,
) -> Option<(&'tcx Expr<'tcx>, &'tcx [Expr<'tcx>])> {
  let (id, Some(input), args) = call::resolve(cx, expr)? else {
    return None;
  };
  if cx.tcx.item_name(id).as_str() == name
    && matches!(cx.tcx.crate_name(id.krate).as_str(), "core" | "alloc")
    && let Some(owner) = cx.tcx.inherent_impl_of_assoc(id)
    && cx
      .tcx
      .type_of(owner)
      .instantiate_identity()
      .skip_norm_wip()
      .is_str()
  {
    return Some((input, args));
  }
  None
}

impl<'tcx> LateLintPass<'tcx> for Explicit139OwnedSearch {
  fn check_expr(&mut self, cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) {
    if !expr.span.in_external_macro(cx.sess().source_map())
      && cx.tcx.crate_name(LOCAL_CRATE).as_str() != "console_core_search"
      && let Some((text, [needle])) = string_method(cx, expr, "contains")
      && let Some((_, [])) = string_method(cx, text.peel_borrows(), "to_lowercase")
      && let pattern = cx.typeck_results().expr_ty(needle).peel_refs()
      && (pattern.is_str()
        || pattern
          .ty_adt_def()
          .is_some_and(|adt| cx.tcx.is_lang_item(adt.did(), LangItem::String)))
    {
      span_lint_and_help(
        cx,
        EXPLICIT139_OWNED_SEARCH,
        expr.span,
        "this substring search lowercases text at the point of comparison",
        None,
        "for case-insensitive search prepare `console_core_search::Query` once and use `matches_text`, or cache `Term` values and call `matches`. This lowercases both sides",
      );
    }
  }
}

#[test]
fn ui() {
  let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
  dylint_testing::ui_test(env!("CARGO_PKG_NAME"), fixtures);
}
