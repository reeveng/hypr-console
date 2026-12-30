//! Host operations enter through the workspace APIs that own them.
#![feature(rustc_private)]
#![warn(unused_extern_crates)]

extern crate rustc_errors;
extern crate rustc_hir;
extern crate rustc_middle;
extern crate rustc_span;
extern crate rustc_target;

#[path = "../../shared/ambient_randomness.rs"]
mod ambient_randomness;
mod fixes;
mod operations;

use clippy_utils::consts::{ConstEvalCtxt, Constant};
use clippy_utils::diagnostics::{span_lint_and_help, span_lint_and_sugg};
use rustc_errors::Applicability;
use clippy_utils::macros::root_macro_call_first_node;
use rustc_hir::def::{DefKind, Res};
use rustc_hir::def_id::{DefId, LOCAL_CRATE};
use rustc_hir::{Expr, ExprKind, HirId, Item, ItemKind, UseKind};
use rustc_lint::{LateContext, LateLintPass, LintContext};
use rustc_middle::ty::print::with_no_trimmed_paths;
use rustc_session::config::CrateType;
use rustc_span::Span;
use rustc_target::spec::Os;

use operations::Boundary;

dylint_linting::impl_late_lint! {
    /// EXPLICIT108: reach host services through their owning APIs or contract implementations.
    pub EXPLICIT108_OWNED_HOST_OPERATIONS,
    Deny,
    "a host operation reached outside its owning boundary",
    Explicit108OwnedHostOperations::default()
}

#[derive(Default)]
struct Explicit108OwnedHostOperations {
  package: String,
  executable: bool,
}

impl Explicit108OwnedHostOperations {
  fn report(&self, cx: &LateContext<'_>, span: Span, name: &str, boundary: Boundary) {
    if boundary.owners.contains(&self.package.as_str())
      || (boundary.executable && self.executable)
    {
      return;
    }

    span_lint_and_help(
      cx,
      EXPLICIT108_OWNED_HOST_OPERATIONS,
      span,
      format!(
        "`{name}` reaches {} outside its owning boundary",
        boundary.capability
      ),
      None,
      boundary.replacement,
    );
  }

  fn check_operation(&self, cx: &LateContext<'_>, span: Span, id: DefId, site: Option<HirId>) {
    let id = cx
      .tcx
      .opt_associated_item(id)
      .and_then(|item| item.trait_item_def_id())
      .unwrap_or(id);
    let krate = cx.tcx.crate_name(id.krate);
    if !matches!(krate.as_str(), "std" | "rustix" | "rand" | "getrandom") {
      return;
    }

    let path = with_no_trimmed_paths!(cx.tcx.def_path_str(id));
    if path.starts_with("std::os::unix::net") && cx.sess().target.os != Os::Linux {
      return;
    }
    let boundary = match cx.tcx.def_kind(id) {
      DefKind::Mod => operations::namespace_owner(&path),
      _ => operations::owner(&path),
    };
    if let Some(boundary) = boundary
      && !site
        .zip(operations::provider_method(&path))
        .is_some_and(|(site, method)| implements(cx, site, method))
    {
      if !boundary.owners.contains(&self.package.as_str())
        && !(boundary.executable && self.executable)
        && let Some(site) = site
        && let Some((replace, text)) = fixes::replacement(cx, site, &path, self.executable)
      {
        span_lint_and_sugg(
          cx,
          EXPLICIT108_OWNED_HOST_OPERATIONS,
          replace,
          format!("`{path}` reaches {} outside its owning boundary", boundary.capability),
          "use the workspace effect provider",
          text,
          Applicability::MachineApplicable,
        );
      } else {
        self.report(cx, span, &path, boundary);
      }
    }
  }
}

fn implements(cx: &LateContext<'_>, site: HirId, method: &str) -> bool {
  let mut owner = cx.tcx.hir_enclosing_body_owner(site).to_def_id();
  while matches!(cx.tcx.def_kind(owner), DefKind::Closure) {
    owner = cx.tcx.parent(owner);
  }

  cx.tcx
    .opt_associated_item(owner)
    .and_then(|item| item.trait_item_def_id())
    .is_some_and(|item| with_no_trimmed_paths!(cx.tcx.def_path_str(item)) == method)
}

fn is_authored(cx: &LateContext<'_>, span: Span) -> bool {
  !span.in_external_macro(cx.sess().source_map())
}

impl<'tcx> LateLintPass<'tcx> for Explicit108OwnedHostOperations {
  fn check_crate(&mut self, cx: &LateContext<'tcx>) {
    self.package = std::env::var("CARGO_PKG_NAME")
      .unwrap_or_else(|_| cx.tcx.crate_name(LOCAL_CRATE).as_str().replace('_', "-"));
    self.executable = cx.tcx.crate_types().contains(&CrateType::Executable);
  }

  fn check_expr(&mut self, cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) {
    if !self.executable
      && let Some(call) = root_macro_call_first_node(cx, expr)
      && cx.tcx.crate_name(call.def_id.krate).as_str() == "std"
    {
      let name = cx.tcx.item_name(call.def_id);
      if matches!(name.as_str(), "eprint" | "eprintln" | "dbg") {
        self.report(cx, call.span, name.as_str(), operations::DIAGNOSTICS);
      }
    }

    if !is_authored(cx, expr.span) {
      return;
    }

    match expr.kind {
      ExprKind::Path(ref path) => {
        if let Res::Def(DefKind::Fn | DefKind::AssocFn, id) = cx.qpath_res(path, expr.hir_id) {
          self.check_operation(cx, expr.span, id, Some(expr.hir_id));
        }
      }
      ExprKind::MethodCall(..) => {
        if let Some(id) = cx.typeck_results().type_dependent_def_id(expr.hir_id) {
          self.check_operation(cx, expr.span, id, Some(expr.hir_id));
        }
      }
      ExprKind::Call(called, [key]) => {
        if let ExprKind::Path(ref path) = called.kind
          && let Res::Def(DefKind::Fn, id) = cx.qpath_res(path, called.hir_id)
          && cx.tcx.crate_name(id.krate).as_str() == "std"
          && matches!(cx.tcx.item_name(id).as_str(), "var" | "var_os")
          && matches!(
            with_no_trimmed_paths!(cx.tcx.def_path_str(id)).as_str(),
            "std::env::var" | "std::env::var_os"
          )
          && let Some(Constant::Str(name)) = ConstEvalCtxt::new(cx).eval(key)
          && let Some(boundary) = operations::environment(&name)
        {
          self.report(cx, expr.span, &name, boundary);
        }
      }
      _ => {}
    }
  }

  fn check_item(&mut self, cx: &LateContext<'tcx>, item: &'tcx Item<'tcx>) {
    if let ItemKind::Use(path, kind) = item.kind
      && kind != UseKind::ListStem
      && cx.tcx.visibility(item.owner_id).is_public()
      && is_authored(cx, item.span)
    {
      for resolution in path.res.iter().flatten().copied() {
        if let Res::Def(DefKind::Fn | DefKind::AssocFn | DefKind::Mod, id) = resolution {
          self.check_operation(cx, item.span, id, None);
        }
      }
    }
  }
}

#[test]
fn ui() {
  let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
  dylint_testing::ui_test(env!("CARGO_PKG_NAME"), fixtures);
}
