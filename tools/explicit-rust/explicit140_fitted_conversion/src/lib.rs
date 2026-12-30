//! Recognize integer conversions which clamp an unsigned value to the target maximum.
#![feature(rustc_private)]

extern crate rustc_hir;
extern crate rustc_middle;

#[path = "../../shared/call.rs"]
mod call;
#[path = "../../shared/integer_conversion.rs"]
mod integer_conversion;

use clippy_utils::{diagnostics::span_lint_and_help, is_lang_item_or_ctor, peel_blocks};
use rustc_hir::{
  Arm, BindingMode, Expr, ExprKind, LangItem, MatchSource, PatKind,
  def::{DefKind, Res},
  def_id::LOCAL_CRATE,
};
use rustc_lint::{LateContext, LateLintPass, LintContext};
use rustc_middle::ty::{self, IntTy, UintTy};

dylint_linting::declare_late_lint! {
    /// EXPLICIT140: use fitted for conversions which clamp at the upper limit.
    pub EXPLICIT140_FITTED_CONVERSION,
    Warn,
    "an integer conversion repeats the workspace clamping policy"
}

fn returns_value(cx: &LateContext<'_>, arm: &Arm<'_>) -> bool {
  let PatKind::TupleStruct(ref ctor, [field], _) = arm.pat.kind else {
    return false;
  };
  let body = peel_blocks(arm.body);
  if arm.guard.is_none()
    && let PatKind::Binding(BindingMode::NONE, binding, _, None) = field.kind
    && let ExprKind::Path(ref path) = body.kind
    && cx.qpath_res(path, body.hir_id) == Res::Local(binding)
    && cx
      .qpath_res(ctor, arm.pat.hir_id)
      .opt_def_id()
      .is_some_and(|id| is_lang_item_or_ctor(cx, id, LangItem::ResultOk))
  {
    return true;
  }
  false
}

fn returns_maximum(cx: &LateContext<'_>, arm: &Arm<'_>) -> bool {
  let body = peel_blocks(arm.body);
  if arm.guard.is_none()
    && let PatKind::TupleStruct(ref ctor, ..) = arm.pat.kind
    && cx
      .qpath_res(ctor, arm.pat.hir_id)
      .opt_def_id()
      .is_some_and(|id| is_lang_item_or_ctor(cx, id, LangItem::ResultErr))
    && let ExprKind::Path(ref path) = body.kind
    && let Res::Def(DefKind::AssocConst { .. }, id) = cx.qpath_res(path, body.hir_id)
    && cx.tcx.crate_name(id.krate).as_str() == "core"
    && cx.tcx.item_name(id).as_str() == "MAX"
    && cx.tcx.inherent_impl_of_assoc(id).is_some()
  {
    return true;
  }
  false
}

impl<'tcx> LateLintPass<'tcx> for Explicit140FittedConversion {
  fn check_expr(&mut self, cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) {
    if let ExprKind::Match(input, [a, b], MatchSource::Normal) = expr.kind
      && !expr.span.in_external_macro(cx.sess().source_map())
      && cx.tcx.crate_name(LOCAL_CRATE).as_str() != "console_core_number_conversion"
      && let Some((from, to)) = integer_conversion::widths(cx, input)
      // A negative input would clamp to the lower limit instead.
      && matches!(from.kind(), ty::Uint(_))
      && !matches!(to.kind(), ty::Uint(UintTy::Usize) | ty::Int(IntTy::Isize))
      && ((returns_value(cx, a) && returns_maximum(cx, b))
        || (returns_value(cx, b) && returns_maximum(cx, a)))
    {
      span_lint_and_help(
        cx,
        EXPLICIT140_FITTED_CONVERSION,
        expr.span,
        format!("this conversion from `{from}` clamps at `{to}::MAX`"),
        None,
        format!(
          "use `console_core_number_conversion::fitted::<_, {to}>` and bind the infallible result with `let Ok(value) = ...;`"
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
