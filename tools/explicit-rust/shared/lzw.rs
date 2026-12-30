use rustc_hir::{Expr, ExprKind};
use rustc_lint::LateContext;
use rustc_middle::ty;
fn is_lzw_parameters(cx: &LateContext<'_>, value: &Expr<'_>) -> bool {
  matches!(cx.typeck_results().expr_ty(value).peel_refs().kind(), ty::Adt(adt, _) if
        cx.tcx.crate_name(adt.did().krate).as_str() == "console_core_lempel_ziv_welch"
        && matches!(cx.tcx.def_path_str(adt.did()).as_str(),
            "Parameters" | "console_core_lempel_ziv_welch::Parameters"))
}

pub fn lzw_output_limit<'tcx>(
  cx: &LateContext<'tcx>,
  expr: &'tcx Expr<'tcx>,
) -> Option<&'tcx Expr<'tcx>> {
  match expr.kind {
    ExprKind::Struct(_, fields, _) if is_lzw_parameters(cx, expr) => fields
      .iter()
      .find(|field| field.ident.name.as_str() == "output_limit")
      .map(|field| field.expr),
    ExprKind::Assign(field, value, _) => match field.kind {
      ExprKind::Field(owner, name)
        if name.name.as_str() == "output_limit" && is_lzw_parameters(cx, owner) =>
      {
        Some(value)
      }
      _ => None,
    },
    _ => None,
  }
}
