//! Reject arithmetic that conceals quota or generation exhaustion.
#![feature(rustc_private)]

extern crate rustc_hir;
extern crate rustc_middle;

#[path = "../../shared/call.rs"]
mod call;

use rustc_hir::{Expr, ExprKind, Node, PatKind, def::Res};

use clippy_utils::diagnostics::span_lint_and_help;
use rustc_lint::{LateContext, LateLintPass, LintContext};

dylint_linting::declare_late_lint! {
    /// EXPLICIT115: Reject arithmetic that conceals quota or generation exhaustion.
    pub EXPLICIT115_NO_LOSSY_ACCOUNTING,
    Warn,
    "Reject arithmetic that conceals quota or generation exhaustion."
}

fn accounting(name: &str) -> bool {
  name.split('_').any(|word| {
    matches!(
      word,
      "quota"
        | "budget"
        | "balance"
        | "credit"
        | "credits"
        | "charged"
        | "charge"
        | "refund"
        | "reserved"
        | "reservation"
        | "accounting"
        | "generation"
        | "generations"
    )
  })
}

fn operand(cx: &LateContext<'_>, value: &Expr<'_>) -> bool {
  match value.kind {
    ExprKind::Field(base, field) => accounting(field.as_str()) || operand(cx, base),
    ExprKind::Path(ref path) => matches!(cx.qpath_res(path, value.hir_id),
      Res::Local(id) if accounting(cx.tcx.hir_name(id).as_str())),
    ExprKind::AddrOf(_, _, inner) | ExprKind::Unary(_, inner) | ExprKind::Cast(inner, _) => {
      operand(cx, inner)
    }
    ExprKind::MethodCall(method, base, ..) => {
      accounting(method.ident.as_str()) || operand(cx, base)
    }
    ExprKind::Call(_, [arg]) => operand(cx, arg),
    _ => false,
  }
}

fn context(cx: &LateContext<'_>, expr: &Expr<'_>) -> bool {
  let owner = cx.tcx.hir_enclosing_body_owner(expr.hir_id);
  if cx
    .tcx
    .def_path_str(owner)
    .split("::")
    .any(|part| accounting(&part.to_ascii_lowercase()))
  {
    return true;
  }
  for (_, parent) in cx.tcx.hir_parent_iter(expr.hir_id) {
    match parent {
      Node::Expr(Expr {
        kind: ExprKind::Assign(target, ..),
        ..
      }) => return operand(cx, target),
      Node::ExprField(field) => return accounting(field.ident.as_str()),
      Node::LetStmt(binding) => {
        return matches!(binding.pat.kind, PatKind::Binding(_, _, name, _) if accounting(name.as_str()));
      }
      Node::Expr(_) => continue,
      _ => break,
    }
  }
  false
}

impl<'tcx> LateLintPass<'tcx> for Explicit115NoLossyAccounting {
  fn check_expr(&mut self, cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) {
    if expr.span.in_external_macro(cx.sess().source_map()) {
      return;
    }
    let Some((id, Some(first), args)) = call::resolve(cx, expr) else {
      return;
    };
    let name = cx.tcx.item_name(id);
    let lossy = match cx.tcx.crate_name(id.krate).as_str() {
      "core" | "std" => {
        name.as_str().starts_with("saturating_")
          || name.as_str().starts_with("wrapping_")
          || matches!(name.as_str(), "fetch_add" | "fetch_sub")
      }
      "console_core_arithmetic" => {
        name.as_str().starts_with("within_limits_")
          || matches!(name.as_str(), "add" | "subtract" | "multiply" | "divide")
      }
      _ => false,
    };
    if lossy
      && (operand(cx, first) || args.iter().any(|arg| operand(cx, arg)) || context(cx, expr))
    {
      span_lint_and_help(
        cx,
        EXPLICIT115_NO_LOSSY_ACCOUNTING,
        expr.span,
        format!("`{name}` can hide accounting failure or reuse an identity"),
        None,
        "check arithmetic and the quota before committing the transition, and leave the reservation unchanged on failure",
      );
    }
  }
}

#[test]
fn ui() {
  let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
  dylint_testing::ui_test(env!("CARGO_PKG_NAME"), fixtures);
}
