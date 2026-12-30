//! Require explicit authority for privileged operations.
#![feature(rustc_private)]

extern crate rustc_hir;
extern crate rustc_middle;
extern crate rustc_span;

#[path = "../../shared/operation.rs"]
mod operation;

use rustc_hir::{Expr, Item, def::DefKind, def_id::DefId};
use rustc_middle::ty::{Ty, print::with_no_trimmed_paths};
use rustc_span::Span;

use clippy_utils::diagnostics::span_lint_and_help;
use rustc_lint::{LateContext, LateLintPass, LintContext};

dylint_linting::declare_late_lint! {
    /// EXPLICIT117: Require explicit authority for privileged operations.
    pub EXPLICIT117_NO_AMBIENT_AUTHORITY,
    Warn,
    "Require explicit authority for privileged operations."
}

#[allow(deprecated, reason = "read the complete list of doc strings")]
fn privileged(cx: &LateContext<'_>, id: DefId) -> bool {
  let name = cx.tcx.item_name(id);
  match cx.tcx.crate_name(id.krate).as_str() {
    "std" | "rustix" | "libc" => matches!(
      name.as_str(),
      "chown"
        | "lchown"
        | "fchown"
        | "fchownat"
        | "chroot"
        | "setuid"
        | "setgid"
        | "setresuid"
        | "setresgid"
        | "mount"
        | "umount"
        | "reboot"
        | "pivot_root"
    ),
    _ => {
      matches!(
        name.as_str(),
        "privileged"
          | "run_as_root"
          | "map_physical"
          | "grant_access"
          | "write_privileged"
          | "privileged_write"
      ) || name.as_str().starts_with("privileged_")
        || cx.tcx.get_all_attrs(id).iter().any(|attr| {
          attr
            .doc_str()
            .is_some_and(|doc| doc.as_str().trim() == "Requires authority.")
        })
    }
  }
}

fn authority(cx: &LateContext<'_>, ty: Ty<'_>) -> bool {
  let Some(adt) = ty.peel_refs().ty_adt_def() else {
    return false;
  };
  let name = cx.tcx.item_name(adt.did());
  adt.is_struct()
    && [
      "Authority",
      "Approval",
      "Capability",
      "Permit",
      "Grant",
      "Authorization",
      "Authorized",
      "FrameMapping",
    ]
    .iter()
    .any(|suffix| name.as_str().ends_with(suffix))
    && adt.all_fields().any(|field| !field.vis.is_public())
}

fn takes_authority(cx: &LateContext<'_>, id: DefId) -> bool {
  matches!(cx.tcx.def_kind(id), DefKind::Fn | DefKind::AssocFn)
    && cx
      .tcx
      .fn_sig(id)
      .instantiate_identity()
      .skip_binder()
      .inputs()
      .iter()
      .any(|ty| authority(cx, *ty))
}

fn check(cx: &LateContext<'_>, id: DefId, caller: Option<DefId>, span: Span) {
  if !privileged(cx, id)
    || takes_authority(cx, id)
    || (matches!(
      cx.tcx.crate_name(id.krate).as_str(),
      "std" | "rustix" | "libc"
    ) && caller.is_some_and(|owner| takes_authority(cx, owner)))
  {
    return;
  }
  let path = with_no_trimmed_paths!(cx.tcx.def_path_str(id));
  span_lint_and_help(
    cx,
    EXPLICIT117_NO_AMBIENT_AUTHORITY,
    span,
    format!("privileged operation `{path}` has no explicit authority"),
    None,
    "require an opaque grant issued for this caller, operation and service instance, and consume it at the privileged effect",
  );
}

impl<'tcx> LateLintPass<'tcx> for Explicit117NoAmbientAuthority {
  fn check_expr(&mut self, cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) {
    if !expr.span.in_external_macro(cx.sess().source_map())
      && let Some(id) = operation::reference(cx, expr)
    {
      let caller = cx.tcx.hir_enclosing_body_owner(expr.hir_id).to_def_id();
      check(cx, id, Some(caller), expr.span);
    }
  }

  fn check_item(&mut self, cx: &LateContext<'tcx>, item: &'tcx Item<'tcx>) {
    if let Some(id) = operation::exported(cx, item) {
      check(cx, id, None, item.span);
    }
  }
}

#[test]
fn ui() {
  let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
  dylint_testing::ui_test(env!("CARGO_PKG_NAME"), fixtures);
}
