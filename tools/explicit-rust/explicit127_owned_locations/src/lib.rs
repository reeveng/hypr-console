//! Resolve user directories through console-device-locations.
#![feature(rustc_private)]

extern crate rustc_hir;
extern crate rustc_middle;

#[path = "../../shared/call.rs"]
mod call;

use clippy_utils::consts::{ConstEvalCtxt, Constant};
use clippy_utils::diagnostics::span_lint_and_help;
use rustc_hir::ExprKind;
use rustc_hir::{Expr, def_id::LOCAL_CRATE};
use rustc_lint::{LateContext, LateLintPass, LintContext};
use rustc_middle::ty::print::with_no_trimmed_paths;

dylint_linting::declare_late_lint! {
    /// EXPLICIT127: Resolve user directories through console-device-locations.
    pub EXPLICIT127_OWNED_LOCATIONS,
    Warn,
    "Resolve user directories through console-device-locations"
}

fn home(expr: &Expr<'_>) -> bool {
  let name = match expr.peel_borrows().kind {
    ExprKind::Path(rustc_hir::QPath::Resolved(_, path)) => path.segments.last().map(|s| s.ident),
    ExprKind::Field(_, field) => Some(field),
    _ => return false,
  };
  name.is_some_and(|name| {
    matches!(
      name.as_str(),
      "home" | "home_dir" | "home_directory" | "user_home"
    )
  })
}

fn directory(path: &str) -> Option<(&'static str, &'static str)> {
  let mut parts = path.split('/');
  Some(match parts.next()? {
    ".config" => ("Base", "Configuration"),
    ".cache" => ("Base", "Cache"),
    ".local" => match parts.next()? {
      "share" => ("Base", "Share"),
      "state" => ("Base", "State"),
      _ => return None,
    },
    "Desktop" => ("Folder", "Desktop"),
    "Documents" => ("Folder", "Documents"),
    "Downloads" => ("Folder", "Downloads"),
    "Music" => ("Folder", "Music"),
    "Pictures" => ("Folder", "Pictures"),
    "Public" => ("Folder", "Public"),
    "Templates" => ("Folder", "Templates"),
    "Videos" => ("Folder", "Videos"),
    _ => return None,
  })
}

impl<'tcx> LateLintPass<'tcx> for Explicit127OwnedLocations {
  fn check_expr(&mut self, cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) {
    if expr.span.in_external_macro(cx.sess().source_map())
      || cx.tcx.crate_name(LOCAL_CRATE).as_str() == "console_device_locations"
    {
      return;
    }
    let Some((id, Some(base), [relative])) = call::resolve(cx, expr) else {
      return;
    };
    if cx.tcx.crate_name(id.krate).as_str() == "std"
      && home(base)
      && matches!(
        with_no_trimmed_paths!(cx.tcx.def_path_str(id)).as_str(),
        "std::path::Path::join" | "std::path::PathBuf::push"
      )
      && let Some(Constant::Str(path)) = ConstEvalCtxt::new(cx).eval(relative)
      && let Some((kind, variant)) = directory(&path)
    {
      span_lint_and_help(
        cx,
        EXPLICIT127_OWNED_LOCATIONS,
        relative.span,
        "a fixed directory under home bypasses the user's directory settings",
        None,
        format!(
          "use `console_device_locations::{kind}::{variant}.user()` or `.under(home)` for a supplied home, then append any remaining components"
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
