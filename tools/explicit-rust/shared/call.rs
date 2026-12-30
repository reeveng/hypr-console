//! Resolve methods and function syntax to the same definition and first operand.
use rustc_hir::{
  Expr, ExprKind,
  def::{DefKind, Res},
  def_id::DefId,
};
use rustc_lint::LateContext;

pub fn resolve<'tcx>(
  cx: &LateContext<'tcx>,
  expr: &'tcx Expr<'tcx>,
) -> Option<(DefId, Option<&'tcx Expr<'tcx>>, &'tcx [Expr<'tcx>])> {
  match expr.kind {
    ExprKind::MethodCall(_, receiver, args, _) => Some((
      cx.typeck_results().type_dependent_def_id(expr.hir_id)?,
      Some(receiver),
      args,
    )),
    ExprKind::Call(callee, args) => {
      let ExprKind::Path(ref path) = callee.kind else {
        return None;
      };
      let Res::Def(DefKind::Fn | DefKind::AssocFn, id) = cx.qpath_res(path, callee.hir_id) else {
        return None;
      };
      let (first, rest) = args
        .split_first()
        .map_or((None, args), |(first, rest)| (Some(first), rest));
      Some((id, first, rest))
    }
    _ => None,
  }
}
