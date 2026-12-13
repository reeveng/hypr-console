//! Workspace code exchanges durations through console-core-time.
#![feature(rustc_private)]

extern crate rustc_hir;
extern crate rustc_span;

use clippy_utils::{diagnostics::span_lint_and_help, sym};
use rustc_hir::def_id::{DefId, LOCAL_CRATE};
use rustc_hir::{HirId, Item, ItemKind, Path, UseKind};
use rustc_lint::{LateContext, LateLintPass, LintContext};
use rustc_span::Span;

dylint_linting::impl_late_lint! {
    /// EXPLICIT109: use `console_core_time::Duration` for spans of time.
    pub EXPLICIT109_OWNED_DURATION,
    Deny,
    "a standard-library duration is named outside console-core-time",
    Explicit109OwnedDuration::default()
}

#[derive(Default)]
struct Explicit109OwnedDuration {
  owns_duration: bool,
}

impl Explicit109OwnedDuration {
  fn check(&self, cx: &LateContext<'_>, span: Span, id: DefId) {
    if self.owns_duration
      || span.in_external_macro(cx.sess().source_map())
      || !cx.tcx.is_diagnostic_item(sym::Duration, id)
    {
      return;
    }

    span_lint_and_help(
      cx,
      EXPLICIT109_OWNED_DURATION,
      span,
      "use `console_core_time::Duration` for spans of time",
      None,
      "import the duration through `console_core_time`",
    );
  }
}

impl<'tcx> LateLintPass<'tcx> for Explicit109OwnedDuration {
  fn check_crate(&mut self, cx: &LateContext<'tcx>) {
    self.owns_duration = cx.tcx.crate_name(LOCAL_CRATE).as_str() == "console_core_time";
  }

  fn check_path(&mut self, cx: &LateContext<'tcx>, path: &Path<'tcx>, _: HirId) {
    if let Some(id) = path.res.opt_def_id() {
      self.check(cx, path.span, id);
    }
  }

  fn check_item(&mut self, cx: &LateContext<'tcx>, item: &'tcx Item<'tcx>) {
    if let ItemKind::Use(path, kind) = item.kind
      && kind != UseKind::ListStem
    {
      for id in path.res.iter().flatten().filter_map(|res| res.opt_def_id()) {
        self.check(cx, path.span, id);
      }
    }
  }
}

#[test]
fn ui() {
  let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
  dylint_testing::ui_test(env!("CARGO_PKG_NAME"), fixtures);
}
