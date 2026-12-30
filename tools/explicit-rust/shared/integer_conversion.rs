//! Resolve TryFrom and TryInto between primitive integers, including inferred targets.
use crate::call;
use clippy_utils::sym;
use rustc_hir::Expr;
use rustc_lint::LateContext;
use rustc_middle::ty::{self, Ty};

pub fn widths<'tcx>(
  cx: &LateContext<'tcx>,
  expr: &'tcx Expr<'tcx>,
) -> Option<(Ty<'tcx>, Ty<'tcx>)> {
  let (id, Some(input), []) = call::resolve(cx, expr)? else {
    return None;
  };
  if !matches!(cx.tcx.item_name(id).as_str(), "try_from" | "try_into")
    || cx.tcx.crate_name(id.krate).as_str() != "core"
  {
    return None;
  }
  let types = cx.typeck_results();
  let ty::Adt(result, args) = types.expr_ty(expr).kind() else {
    return None;
  };
  if !cx.tcx.is_diagnostic_item(sym::Result, result.did()) {
    return None;
  }
  let from = types.expr_ty_adjusted(input);
  let to = args.type_at(0);
  (from != to && from.is_integral() && to.is_integral()).then_some((from, to))
}
