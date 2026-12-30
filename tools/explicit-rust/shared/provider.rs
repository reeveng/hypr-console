//! Resolve an existing, directly usable provider before suggesting an edit.

use rustc_hir::{
  def::{DefKind, Res},
  def_id::{CRATE_DEF_ID, DefId},
};
use rustc_lint::{LateContext, LintContext};

pub fn dependency(cx: &LateContext<'_>, name: &str) -> Option<DefId> {
  let visible = cx
    .sess()
    .opts
    .externs
    .get(name)
    .is_some_and(|entry| entry.add_prelude)
    || cx
      .tcx
      .module_children_local(CRATE_DEF_ID)
      .iter()
      .any(|child| {
        child.ident.as_str() == name
          && matches!(child.res, Res::Def(DefKind::Mod, id) if !id.is_local()
          && cx.tcx.crate_name(id.krate).as_str() == name)
      });
  if !visible {
    return None;
  }
  let mut roots = cx
    .tcx
    .crates(())
    .iter()
    .filter(|&&id| cx.tcx.crate_name(id).as_str() == name);
  let root = roots.next()?.as_def_id();
  roots.next().is_none().then_some(root)
}

pub fn exported(cx: &LateContext<'_>, module: DefId, name: &str, kind: DefKind) -> Option<DefId> {
  cx.tcx
    .module_children(module)
    .iter()
    .find_map(|child| match child.res {
      Res::Def(found, id)
        if found == kind && child.vis.is_public() && child.ident.as_str() == name =>
      {
        Some(id)
      }
      _ => None,
    })
}
