//! Name clamping and reversed-clock policies through the workspace traits.
#![feature(rustc_private)]

extern crate rustc_hir;
extern crate rustc_middle;
extern crate rustc_span;

#[expect(dead_code, reason = "inherent methods cannot be re-exported with use")]
#[path = "../../shared/operation.rs"]
mod operation;

use clippy_utils::{diagnostics::span_lint_and_help, is_in_const_context, sym};
use rustc_hir::{
  Expr, ExprKind,
  def_id::{DefId, LOCAL_CRATE},
};
use rustc_lint::{LateContext, LateLintPass, LintContext};
use rustc_middle::ty::{self, Ty};

dylint_linting::declare_late_lint! {
    /// EXPLICIT126: use the workspace operations for intentional saturation.
    pub EXPLICIT126_OWNED_ARITHMETIC,
    Warn,
    "saturation or elapsed time bypasses the workspace arithmetic traits"
}

fn integer(name: &str) -> Option<(&'static str, &'static str)> {
  Some(match name {
    "saturating_add" => ("WithinLimitsAdd", "within_limits_add"),
    "saturating_sub" => ("WithinLimitsSubtract", "within_limits_subtract"),
    "saturating_mul" => ("WithinLimitsMultiply", "within_limits_multiply"),
    "saturating_div" => ("WithinLimitsDivide", "within_limits_divide"),
    "saturating_pow" => ("WithinLimitsPower", "within_limits_raise_to_power"),
    "saturating_add_signed" => ("SignedChange", "within_limits_add_signed"),
    "saturating_neg" => ("SignedValue", "within_limits_reverse_sign"),
    "saturating_abs" => ("SignedValue", "within_limits_absolute_value"),
    _ => return None,
  })
}

// Constant evaluation can use only the inherent methods provided by WithinLimits.
fn constant(ty: Ty<'_>, name: &str) -> Option<&'static str> {
  use ty::{Int, IntTy::*, Uint, UintTy::*};
  match (ty.kind(), name) {
    (_, "saturating_sub") => Some("subtract"),
    (Int(I8 | I16 | I32 | I64) | Uint(U8 | U16 | U32 | U64 | Usize), "saturating_add") => {
      Some("add")
    }
    (Int(I32) | Uint(U8 | U32 | U64), "saturating_mul") => Some("multiply"),
    (Int(I8 | I64), "saturating_add_unsigned") => Some("add_unsigned"),
    (Int(I8 | I64), "saturating_sub_unsigned") => Some("subtract_unsigned"),
    _ => None,
  }
}

fn replacement(cx: &LateContext<'_>, id: DefId, name: &str) -> Option<String> {
  let implementation = cx.tcx.inherent_impl_of_assoc(id)?;
  let ty = cx
    .tcx
    .type_of(implementation)
    .instantiate_identity()
    .skip_norm_wip();
  let local = cx.tcx.crate_name(LOCAL_CRATE);
  if ty.is_integral() && local.as_str() != "console_core_arithmetic" {
    if is_in_const_context(cx) {
      let method = constant(ty, name)?;
      return Some(format!(
        "use `console_core_arithmetic::WithinLimits(value).{method}(...)` in constants"
      ));
    }
    let (api, method) = integer(name)?;
    return Some(format!(
      "for intentional saturation use `console_core_arithmetic::{api}::{method}`. Use checked arithmetic when overflow is a failure"
    ));
  }
  let adt = ty.ty_adt_def()?;
  if local.as_str() == "console_core_time" {
    return None;
  }
  if cx.tcx.is_diagnostic_item(sym::Instant, adt.did())
    && matches!(name, "duration_since" | "saturating_duration_since")
  {
    return Some(
      "use `console_core_time::ElapsedTime::time_since_or_zero` for reversed observations"
        .to_owned(),
    );
  }
  if !cx.tcx.is_diagnostic_item(sym::Duration, adt.did()) {
    return None;
  }
  if is_in_const_context(cx) {
    let method = match name {
      "saturating_add" => "add",
      "saturating_mul" => "multiply",
      _ => return None,
    };
    return Some(format!(
      "use `console_core_time::WithinLimitsDuration(value).{method}(...)` in constants"
    ));
  }
  let (_, method) = integer(name)?;
  Some(format!(
    "use `console_core_time::DurationArithmetic::{method}` for spans of time"
  ))
}

impl<'tcx> LateLintPass<'tcx> for Explicit126OwnedArithmetic {
  fn check_expr(&mut self, cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) {
    if let Some(id) = operation::reference(cx, expr)
      && matches!(cx.tcx.crate_name(id.krate).as_str(), "core" | "std")
      && let name = cx.tcx.item_name(id)
      && (name.as_str().starts_with("saturating_") || name.as_str() == "duration_since")
      && !expr.span.in_external_macro(cx.sess().source_map())
      && let Some(help) = replacement(cx, id, name.as_str())
    {
      let span = match expr.kind {
        ExprKind::MethodCall(segment, ..) => segment.ident.span,
        _ => expr.span,
      };
      span_lint_and_help(
        cx,
        EXPLICIT126_OWNED_ARITHMETIC,
        span,
        format!("`{name}` bypasses the workspace arithmetic policy"),
        None,
        help,
      );
    }
  }
}

#[test]
fn ui() {
  let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
  dylint_testing::ui_test(env!("CARGO_PKG_NAME"), fixtures);
}
