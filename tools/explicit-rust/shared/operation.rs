//! A function reference and a public alias can both export an operation.
use rustc_hir::{
  Expr, ExprKind, Item, ItemKind, UseKind,
  def::{DefKind, Res},
  def_id::DefId,
};
use rustc_lint::LateContext;

pub fn reference(cx: &LateContext<'_>, expr: &Expr<'_>) -> Option<DefId> {
  match expr.kind {
    ExprKind::MethodCall(..) => cx.typeck_results().type_dependent_def_id(expr.hir_id),
    ExprKind::Path(ref path) => function(cx.qpath_res(path, expr.hir_id)),
    _ => None,
  }
}

fn function(res: Res) -> Option<DefId> {
  match res {
    Res::Def(DefKind::Fn | DefKind::AssocFn, id) => Some(id),
    _ => None,
  }
}

pub fn exported(cx: &LateContext<'_>, item: &Item<'_>) -> Option<DefId> {
  if let ItemKind::Use(path, kind) = item.kind
    && kind != UseKind::ListStem
    && cx.tcx.visibility(item.owner_id).is_public()
  {
    return path.res.iter().flatten().copied().find_map(function);
  }
  None
}
