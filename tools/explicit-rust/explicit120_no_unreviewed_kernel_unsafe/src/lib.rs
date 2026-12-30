//! Require explicit review of kernel unsafe operations.
#![feature(rustc_private)]

extern crate rustc_hir;
extern crate rustc_span;

use rustc_hir::{
  Block, BlockCheckMode, HeaderSafety, ImplItem, ImplItemKind, Item, ItemKind, Safety, TraitItem,
  TraitItemKind, UnsafeSource, def_id::LOCAL_CRATE,
};
use rustc_span::{Span, hygiene::{ExpnKind, MacroKind}, sym};

use clippy_utils::diagnostics::span_lint_and_help;
use rustc_lint::{LateContext, LateLintPass, LintContext};

dylint_linting::declare_late_lint! {
    /// EXPLICIT120: Require explicit review of kernel unsafe operations.
    pub EXPLICIT120_NO_UNREVIEWED_KERNEL_UNSAFE,
    Warn,
    "Require explicit review of kernel unsafe operations."
}

fn kernel(cx: &LateContext<'_>) -> bool {
  let name = cx.tcx.crate_name(LOCAL_CRATE);
  name.as_str() == "console_kernel"
    || name.as_str().starts_with("console_kernel_")
    || name.as_str() == "console_operating_system_unified_extensible_firmware_interface"
    || std::env::var("CARGO_PKG_NAME").is_ok_and(|package| {
      package == "console-kernel"
        || package.starts_with("console-kernel-")
        || package == "console-operating-system-unified-extensible-firmware-interface"
    })
}

fn reviewed(cx: &LateContext<'_>, span: Span) -> bool {
  let loc = cx.sess().source_map().lookup_char_pos(span.lo());
  let mut lines = (0..loc.line.saturating_sub(1)).rev().take_while(|&index| {
    loc
      .file
      .get_line(index)
      .is_some_and(|line| line.trim_start().starts_with("//"))
  });
  lines.any(|index| {
    let Some(line) = loc.file.get_line(index) else {
      return false;
    };
    line
      .trim()
      .strip_prefix("// SAFETY REVIEW:")
      .is_some_and(|record| {
        let mut fields = record.split('|');
        ["owner", "bounds", "lifetime", "synchronization"]
          .iter()
          .all(|key| {
            fields
              .next()
              .and_then(|field| field.trim().split_once('='))
              .is_some_and(|(name, value)| name == *key && !value.trim().is_empty())
          })
          && fields.next().is_none()
      })
  })
}

fn check(cx: &LateContext<'_>, span: Span) {
  // The compiler derives an unsafe marker impl alongside Clone. Only core's
  // own derives are trusted here. Local macros still require a site review.
  if span.macro_backtrace().any(|expansion| {
    matches!(expansion.kind, ExpnKind::Macro(MacroKind::Derive, _))
      && expansion.macro_def_id.is_some_and(|id| cx.tcx.crate_name(id.krate) == sym::core)
  }) {
    return;
  }
  let span = span.source_callsite();
  if kernel(cx) && !reviewed(cx, span) {
    span_lint_and_help(
      cx,
      EXPLICIT120_NO_UNREVIEWED_KERNEL_UNSAFE,
      span,
      "kernel unsafe operation lacks a local review record",
      None,
      "review the owner, bounds, lifetime and synchronization at this site and record them in the adjacent SAFETY REVIEW comment",
    );
  }
}

impl<'tcx> LateLintPass<'tcx> for Explicit120NoUnreviewedKernelUnsafe {
  fn check_block(&mut self, cx: &LateContext<'tcx>, block: &'tcx Block<'tcx>) {
    if matches!(
      block.rules,
      BlockCheckMode::UnsafeBlock(UnsafeSource::UserProvided)
    ) {
      check(cx, block.span);
    }
  }

  fn check_item(&mut self, cx: &LateContext<'tcx>, item: &'tcx Item<'tcx>) {
    let requires_review = match item.kind {
      ItemKind::Fn { sig, .. } => sig.header.safety == HeaderSafety::Normal(Safety::Unsafe),
      ItemKind::Impl(implementation) => implementation
        .of_trait
        .is_some_and(|header| header.safety == Safety::Unsafe),
      ItemKind::Trait { safety, .. } => safety == Safety::Unsafe,
      ItemKind::ForeignMod { .. } | ItemKind::GlobalAsm { .. } => true,
      _ => false,
    };
    if requires_review {
      check(cx, item.span);
    }
  }

  fn check_impl_item(&mut self, cx: &LateContext<'tcx>, item: &'tcx ImplItem<'tcx>) {
    if let ImplItemKind::Fn(sig, _) = item.kind
      && sig.header.safety == HeaderSafety::Normal(Safety::Unsafe)
    {
      check(cx, item.span);
    }
  }

  fn check_trait_item(&mut self, cx: &LateContext<'tcx>, item: &'tcx TraitItem<'tcx>) {
    if let TraitItemKind::Fn(sig, _) = item.kind
      && sig.header.safety == HeaderSafety::Normal(Safety::Unsafe)
    {
      check(cx, item.span);
    }
  }
}

#[test]
fn ui() {
  let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
  dylint_testing::ui_test(env!("CARGO_PKG_NAME"), fixtures);
}
