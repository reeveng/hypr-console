//! Keep worker budgets, supervised joins and lock recovery in their owning APIs.
#![feature(rustc_private)]

extern crate rustc_hir;
extern crate rustc_middle;
extern crate rustc_span;

#[path = "../../shared/operation.rs"]
mod operation;

use clippy_utils::diagnostics::span_lint_and_help;
use rustc_hir::{
  Expr, ExprKind, Item,
  def_id::{DefId, LOCAL_CRATE},
};
use rustc_lint::{LateContext, LateLintPass, LintContext};
use rustc_middle::ty::print::with_no_trimmed_paths;
use rustc_span::Span;

dylint_linting::declare_late_lint! {
    /// EXPLICIT125: use workspace concurrency policy at host boundaries.
    pub EXPLICIT125_OWNED_CONCURRENCY,
    Warn,
    "a standard-library operation bypasses workspace concurrency policy"
}

fn check(cx: &LateContext<'_>, id: DefId, span: Span) {
  if cx.tcx.crate_name(id.krate).as_str() != "std"
    || !matches!(
      cx.tcx.item_name(id).as_str(),
      "available_parallelism" | "join" | "into_inner"
    )
    || span.in_external_macro(cx.sess().source_map())
  {
    return;
  }
  let path = with_no_trimmed_paths!(cx.tcx.def_path_str(id));
  let Some((owner, name)) = path.rsplit_once("::") else {
    return;
  };
  let owner = owner.split_once("::<").map_or(owner, |(base, _)| base);
  let local = cx.tcx.crate_name(LOCAL_CRATE);
  let help = match (owner, name) {
    ("std::thread", "available_parallelism") if local.as_str() != "console_operating_system_workers" => {
      "request `console_operating_system_processor_budget::worker_limit` or use the supplied `console_core_concurrency::Workers::parallelism`. Pass the budget to `console_operating_system_workers::map`"
    }
    ("std::thread::ScopedJoinHandle", "join")
      if !matches!(
        local.as_str(),
        "console_program_lifetime" | "console_operating_system_workers"
      ) =>
    {
      "use `console_program_lifetime::threads::join_scoped` for supervised shutdown, or `console_operating_system_workers::map` for independent work"
    }
    ("std::sync::PoisonError", "into_inner")
      if local.as_str() != "console_core_synchronization" =>
    {
      "when the protected state is safe to reuse, use `console_core_synchronization::nonpoison::unpoison` or `try_guard` on the lock result. Otherwise handle the failure explicitly"
    }
    _ => return,
  };
  span_lint_and_help(
    cx,
    EXPLICIT125_OWNED_CONCURRENCY,
    span,
    format!("`{owner}::{name}` bypasses workspace concurrency policy"),
    None,
    help,
  );
}

impl<'tcx> LateLintPass<'tcx> for Explicit125OwnedConcurrency {
  fn check_expr(&mut self, cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) {
    if let Some(id) = operation::reference(cx, expr) {
      let span = match expr.kind {
        ExprKind::MethodCall(segment, ..) => segment.ident.span,
        _ => expr.span,
      };
      check(cx, id, span);
    }
  }

  fn check_item(&mut self, cx: &LateContext<'tcx>, item: &'tcx Item<'tcx>) {
    if let Some(id) = operation::exported(cx, item) {
      check(cx, id, item.span);
    }
  }
}

#[test]
fn ui() {
  let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
  dylint_testing::ui_test(env!("CARGO_PKG_NAME"), fixtures);
}
