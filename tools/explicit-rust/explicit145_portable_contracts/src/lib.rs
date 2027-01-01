//! Keep native handles and platform traits behind portable public contracts.
#![feature(rustc_private)]

extern crate rustc_hir;
extern crate rustc_middle;
extern crate rustc_span;

#[path = "../../shared/platform_contract.rs"]
mod platform_contract;

use clippy_utils::diagnostics::span_lint_hir_and_then;
use platform_contract::Platform;
use rustc_hir::{HirId, Mod, Path};
use rustc_lint::{LateContext, LateLintPass};
use rustc_span::Span;

dylint_linting::declare_late_lint! {
  /// EXPLICIT145: public interfaces expose platform-independent types.
  pub EXPLICIT145_PORTABLE_CONTRACTS,
  Warn,
  "platform-specific type in a public contract"
}

fn report(cx: &LateContext<'_>, site: HirId, span: Span, platform: Platform) {
  let source = match platform {
    Platform::Rustix => "Rustix",
    Platform::StandardLibrary => "std::os",
  };
  span_lint_hir_and_then(
    cx,
    EXPLICIT145_PORTABLE_CONTRACTS,
    site,
    span.source_callsite(),
    format!("public contract exposes a platform-specific definition from `{source}`"),
    |diag| {
      diag.help("expose a portable type such as `File` or `io::Error`, or wrap the native value in a private field");
    },
  );
}

impl<'tcx> LateLintPass<'tcx> for Explicit145PortableContracts {
  fn check_path(&mut self, cx: &LateContext<'tcx>, path: &Path<'tcx>, site: HirId) {
    if let Some(platform) = platform_contract::signature(cx, path, site) {
      report(cx, site, path.span, platform);
    }
  }

  fn check_mod(&mut self, cx: &LateContext<'tcx>, _: &'tcx Mod<'tcx>, module: HirId) {
    for child in cx.tcx.module_children_local(module.owner.def_id) {
      if let Some(platform) = platform_contract::reexport(cx, module, child) {
        // Attach the diagnostic to the local use, including a glob that
        // forwards a name from a private module.
        let (site, span) = child
          .reexport_chain
          .first()
          .and_then(|export| export.id()?.as_local())
          .map_or((module, child.ident.span), |id| {
            (cx.tcx.local_def_id_to_hir_id(id), cx.tcx.def_span(id))
          });
        report(cx, site, span, platform);
      }
    }
  }
}

#[cfg(all(test, unix))]
#[path = "../../shared/unix_examples.rs"]
mod unix_examples;

#[cfg(all(test, unix))]
#[test]
fn ui() -> std::io::Result<()> {
  unix_examples::run(|lint| dylint_testing::ui_test_example(lint, "contracts"))
}
