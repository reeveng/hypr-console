//! Name a monotonic observation through the clock that provides it.
#![feature(rustc_private)]

extern crate rustc_errors;
extern crate rustc_hir;
extern crate rustc_span;

#[path = "../../shared/provider.rs"]
mod provider;
#[path = "../../shared/time_import.rs"]
mod time_import;

use clippy_utils::{
  diagnostics::{span_lint_and_help, span_lint_and_sugg},
  sym,
};
use rustc_errors::Applicability;
use rustc_hir::def::DefKind;
use rustc_hir::def_id::{DefId, LOCAL_CRATE};
use rustc_hir::{HirId, Item, ItemKind, Node, Path, UseKind};
use rustc_lint::{LateContext, LateLintPass, LintContext};
use rustc_span::Span;

dylint_linting::declare_late_lint! {
    /// EXPLICIT123: name a monotonic instant through its clock.
    pub EXPLICIT123_OWNED_INSTANT,
    Warn,
    "a standard-library instant is named outside the hosted clock provider"
}

fn check(cx: &LateContext<'_>, span: Span, id: DefId, import: Option<&Item<'_>>) {
  if !cx.tcx.is_diagnostic_item(sym::Instant, id)
    || cx.tcx.crate_name(LOCAL_CRATE).as_str() == "console_operating_system_waiting"
    || span.in_external_macro(cx.sess().source_map())
  {
    return;
  }

  let message = "name the instant through the clock that supplies it";
  if !span.from_expansion()
    && let Ok(source) = cx.sess().source_map().span_to_snippet(span)
    && let Some(root) = provider::dependency(cx, "console_operating_system_waiting")
    && let Some(clock) = provider::exported(cx, root, "clock", DefKind::Mod)
    && provider::exported(cx, clock, "Instant", DefKind::TyAlias).is_some()
    && let Some((replacement_span, replacement)) = (match source.as_str() {
      "std::time::Instant" | "::std::time::Instant" => {
        Some((span, "::console_operating_system_waiting::clock::Instant".to_owned()))
      }
      "Instant" => import.and_then(|item| {
        time_import::grouped_import(cx, item, "Instant", "::console_operating_system_waiting::clock")
      }),
      _ => None,
    })
  {
    span_lint_and_sugg(
      cx,
      EXPLICIT123_OWNED_INSTANT,
      replacement_span,
      message,
      "use the hosted clock's instant",
      replacement,
      Applicability::MachineApplicable,
    );
    return;
  }
  span_lint_and_help(
    cx,
    EXPLICIT123_OWNED_INSTANT,
    span,
    message,
    None,
    "use `C::Instant` for `C: console_core_time::MonotonicClock` or `console_operating_system_waiting::clock::Instant` for the hosted clock",
  );
}

impl<'tcx> LateLintPass<'tcx> for Explicit123OwnedInstant {
  fn check_path(&mut self, cx: &LateContext<'tcx>, path: &Path<'tcx>, site: HirId) {
    if !matches!(
      cx.tcx.hir_node(site),
      Node::Item(Item {
        kind: ItemKind::Use(..),
        ..
      })
    ) && let Some(id) = path.res.opt_def_id()
    {
      check(cx, path.span, id, None);
    }
  }

  fn check_item(&mut self, cx: &LateContext<'tcx>, item: &'tcx Item<'tcx>) {
    if let ItemKind::Use(path, UseKind::Single(_)) = item.kind {
      for id in path.res.iter().flatten().flat_map(|res| res.opt_def_id()) {
        check(cx, path.span, id, Some(item));
      }
    }
  }
}

#[test]
fn ui() {
  let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
  dylint_testing::ui_test(env!("CARGO_PKG_NAME"), fixtures);
}
