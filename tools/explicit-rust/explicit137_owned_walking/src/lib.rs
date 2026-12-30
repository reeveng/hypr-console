//! Keep circular selection and empty-list handling in console-core-walking.
#![feature(rustc_private)]

extern crate rustc_hir;
extern crate rustc_middle;

#[path = "../../shared/call.rs"]
mod call;

use clippy_utils::{
  consts::{ConstEvalCtxt, Constant},
  diagnostics::span_lint_and_help,
  eq_expr_value, expr_or_init, is_in_const_context,
  res::MaybeResPath,
  sym,
};
use rustc_hir::{BinOpKind, Expr, ExprKind, Node, PatKind, def_id::LOCAL_CRATE};
use rustc_lint::{LateContext, LateLintPass, LintContext};

dylint_linting::declare_late_lint! {
    /// EXPLICIT137: use Ring to step around a list.
    pub EXPLICIT137_OWNED_WALKING,
    Warn,
    "circular list navigation bypasses console-core-walking"
}

fn remainder<'tcx>(
  cx: &LateContext<'tcx>,
  expr: &'tcx Expr<'tcx>,
) -> Option<(&'tcx Expr<'tcx>, &'tcx Expr<'tcx>)> {
  if let ExprKind::Binary(op, position, length) = expr.kind
    && op.node == BinOpKind::Rem
  {
    return Some((position, length));
  }
  let (id, position, [length]) = call::resolve(cx, expr)? else {
    return None;
  };
  (cx.tcx.crate_name(id.krate).as_str() == "core"
    && matches!(
      cx.tcx.item_name(id).as_str(),
      "checked_rem" | "rem_euclid" | "checked_rem_euclid"
    ))
  .then_some((position?, length))
}

fn list<'tcx>(cx: &LateContext<'tcx>, length: &'tcx Expr<'tcx>) -> Option<&'tcx Expr<'tcx>> {
  let (id, receiver, []) = call::resolve(cx, expr_or_init(cx, length))? else {
    return None;
  };
  if cx.tcx.item_name(id).as_str() != "len" {
    return None;
  }
  let owner = cx.tcx.inherent_impl_of_assoc(id)?;
  let ty = cx.tcx.type_of(owner).instantiate_identity().skip_norm_wip();
  (ty.is_slice()
    || ty
      .ty_adt_def()
      .is_some_and(|adt| cx.tcx.is_diagnostic_item(sym::Vec, adt.did())))
  .then_some(receiver?)
}

fn step<'tcx>(
  cx: &LateContext<'tcx>,
  position: &'tcx Expr<'tcx>,
  items: &'tcx Expr<'tcx>,
) -> bool {
  let one = |amount| matches!(ConstEvalCtxt::new(cx).eval(amount), Some(Constant::Int(1)));
  match position.kind {
    ExprKind::Binary(op, left, right) if op.node == BinOpKind::Add => one(left) || one(right),
    ExprKind::Binary(op, sum, amount) if op.node == BinOpKind::Sub && one(amount) => {
      // Walking back uses (position + length - 1) % length.
      let ExprKind::Binary(add, left, right) = sum.kind else {
        return false;
      };
      add.node == BinOpKind::Add
        && [left, right].into_iter().any(|part| {
          list(cx, part).is_some_and(|base| eq_expr_value(cx, items.span.ctxt(), base, items))
        })
    }
    _ => matches!(call::resolve(cx, position), Some((id, _, [amount]))
      if matches!((cx.tcx.crate_name(id.krate).as_str(), cx.tcx.item_name(id).as_str()),
        ("core", "wrapping_add" | "saturating_add") | ("console_core_arithmetic", "within_limits_add"))
      && one(amount)),
  }
}

fn selects<'tcx>(
  cx: &LateContext<'tcx>,
  expr: &'tcx Expr<'tcx>,
  items: &'tcx Expr<'tcx>,
) -> bool {
  let Node::Expr(parent) = cx.tcx.parent_hir_node(expr.hir_id) else {
    return false;
  };
  let same_list = |other| eq_expr_value(cx, items.span.ctxt(), items, other);
  match parent.kind {
    ExprKind::Index(base, index, _) => index.hir_id == expr.hir_id && same_list(base),
    ExprKind::MethodCall(method, base, [index], _) if method.ident.as_str() == "get" => {
      index.hir_id == expr.hir_id && same_list(base)
    }
    ExprKind::MethodCall(method, base, [mapper], _)
      if method.ident.as_str() == "and_then" && base.hir_id == expr.hir_id =>
    {
      let ExprKind::Closure(closure) = mapper.kind else {
        return false;
      };
      let body = cx.tcx.hir_body(closure.body);
      let [param] = body.params else {
        return false;
      };
      let PatKind::Binding(_, id, ..) = param.pat.kind else {
        return false;
      };
      matches!(body.value.kind, ExprKind::MethodCall(get, base, [index], _)
        if get.ident.as_str() == "get" && same_list(base)
        && index.res_local_id() == Some(id))
    }
    _ => false,
  }
}

impl<'tcx> LateLintPass<'tcx> for Explicit137OwnedWalking {
  fn check_expr(&mut self, cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) {
    if let Some((position, length)) = remainder(cx, expr)
      && !expr.span.in_external_macro(cx.sess().source_map())
      && !is_in_const_context(cx)
      && cx.tcx.crate_name(LOCAL_CRATE).as_str() != "console_core_walking"
      && cx.typeck_results().expr_ty(position).is_usize()
      && let Some(items) = list(cx, length)
      && (step(cx, position, items) || selects(cx, expr, items))
    {
      span_lint_and_help(
        cx,
        EXPLICIT137_OWNED_WALKING,
        expr.span,
        "a remainder implements circular list navigation",
        None,
        "for lists and positions that fit u32, use `console_core_walking::Ring::of`, handle an empty list, then use `Ring::step` or `Ring::at`",
      );
    }
  }
}

#[test]
fn ui() {
  let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
  dylint_testing::ui_test(env!("CARGO_PKG_NAME"), fixtures);
}
