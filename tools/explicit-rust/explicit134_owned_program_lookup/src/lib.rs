//! Resolve the running executable through console-device-internal-programs.
#![feature(rustc_private)]

extern crate rustc_hir;
extern crate rustc_middle;
extern crate rustc_span;

#[path = "../../shared/operation.rs"]
mod operation;

use clippy_utils::diagnostics::span_lint_and_help;
use rustc_hir::{
  Expr, Item,
  def_id::{DefId, LOCAL_CRATE},
};
use rustc_lint::{LateContext, LateLintPass, LintContext};
use rustc_middle::ty::print::with_no_trimmed_paths;
use rustc_span::Span;

dylint_linting::declare_late_lint! {
    /// EXPLICIT134: Resolve the running executable through console-device-internal-programs.
    pub EXPLICIT134_OWNED_PROGRAM_LOOKUP,
    Warn,
    "Resolve the running executable through console-device-internal-programs"
}

fn check(cx: &LateContext<'_>, id: DefId, span: Span) {
  if cx.tcx.crate_name(id.krate).as_str() == "std"
    && cx.tcx.item_name(id).as_str() == "current_exe"
    && !span.in_external_macro(cx.sess().source_map())
    && cx.tcx.crate_name(LOCAL_CRATE).as_str() != "console_device_internal_programs"
    && with_no_trimmed_paths!(cx.tcx.def_path_str(id)) == "std::env::current_exe"
  {
    span_lint_and_help(
      cx,
      EXPLICIT134_OWNED_PROGRAM_LOOKUP,
      span,
      "the running executable is looked up outside the program provider",
      None,
      "use `console_device_internal_programs::current_command` to relaunch, `beside_this_program` for a sibling, or the supplied `InternalPrograms::current_executable` for its path",
    );
  }
}

impl<'tcx> LateLintPass<'tcx> for Explicit134OwnedProgramLookup {
  fn check_expr(&mut self, cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) {
    if let Some(id) = operation::reference(cx, expr) {
      check(cx, id, expr.span);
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
