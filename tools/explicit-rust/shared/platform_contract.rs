//! Public API checks shared by the architecture collector and EXPLICIT145.
use rustc_hir::intravisit::{self, Visitor, VisitorExt};
use rustc_hir::{HirId, ItemKind, Node, Path, def::DefKind, def_id::DefId};
use rustc_lint::LateContext;
use rustc_middle::metadata::ModChild;
use std::collections::HashSet;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Platform {
  Rustix,
  StandardLibrary,
}

fn origin(cx: &LateContext<'_>, id: DefId) -> Option<Platform> {
  match cx.tcx.crate_name(id.krate).as_str() {
    "rustix" => Some(Platform::Rustix),
    "std" => {
      let path = cx.tcx.def_path(id);
      let root = path.data.first()?.data.get_opt_name()?;
      (root.as_str() == "os").then_some(Platform::StandardLibrary)
    }
    _ => None,
  }
}

// A Rustix path can end in a re-export of a standard library type.
fn through_rustix<R>(cx: &LateContext<'_>, path: &Path<'_, R>) -> bool {
  path.segments.iter().any(|segment| {
    segment
      .res
      .opt_def_id()
      .is_some_and(|id| cx.tcx.crate_name(id.krate).as_str() == "rustix")
  })
}

// Follow local aliases in the HIR before RawFd and similar aliases become
// primitives. Do not follow fields of structs used as opaque handles.
struct Aliases<'a, 'tcx> {
  cx: &'a LateContext<'tcx>,
  pending: Vec<DefId>,
  found: Option<Platform>,
}

impl<'tcx> Visitor<'tcx> for Aliases<'_, 'tcx> {
  fn visit_path(&mut self, path: &Path<'tcx>, _: HirId) {
    if through_rustix(self.cx, path) {
      self.found = Some(Platform::Rustix);
    } else if let Some(id) = path.res.opt_def_id() {
      self.pending.push(id);
    }
    intravisit::walk_path(self, path);
  }
}

fn origin_through_alias(cx: &LateContext<'_>, id: DefId) -> Option<Platform> {
  if !matches!(cx.tcx.def_kind(id), DefKind::TyAlias) {
    return origin(cx, id);
  }

  let mut aliases = Aliases {
    cx,
    pending: vec![id],
    found: None,
  };
  let mut seen = HashSet::new();
  while let Some(next) = aliases.pending.pop() {
    if !seen.insert(next) {
      continue;
    }
    if let Some(platform) = origin(cx, next) {
      // Rustix remains a hard error in the architecture collector even when
      // the same alias also contains a standard library handle.
      if platform == Platform::Rustix {
        return Some(platform);
      }
      aliases.found.get_or_insert(platform);
    } else if matches!(cx.tcx.def_kind(next), DefKind::TyAlias) {
      if let Some(local) = next.as_local()
        && let Node::Item(item) = cx.tcx.hir_node_by_def_id(local)
        && let ItemKind::TyAlias(_, _, ty) = item.kind
      {
        aliases.visit_ty_unambig(ty);
      } else {
        // Only expanded types are available for aliases from another crate.
        let ty = cx.tcx.type_of(next).instantiate_identity().skip_norm_wip();
        aliases.pending.extend(
          ty.walk()
            .filter_map(|arg| Some(arg.as_type()?.ty_adt_def()?.did())),
        );
      }
    }
  }
  aliases.found
}

fn in_signature(cx: &LateContext<'_>, site: HirId) -> bool {
  if matches!(cx.tcx.hir_node(site), Node::Item(_) | Node::Expr(_)) {
    return false;
  }
  for (_, node) in cx.tcx.hir_parent_iter(site) {
    let owner = match node {
      Node::Expr(_) | Node::Block(_) | Node::AnonConst(_) => return false,
      Node::Field(field) => field.def_id,
      Node::Item(item) => item.owner_id.def_id,
      Node::TraitItem(item) => item.owner_id.def_id,
      Node::ImplItem(item) => item.owner_id.def_id,
      _ => continue,
    };
    return cx.effective_visibilities.is_reachable(owner);
  }
  false
}

pub fn signature(cx: &LateContext<'_>, path: &Path<'_>, site: HirId) -> Option<Platform> {
  if !in_signature(cx, site) {
    return None;
  }
  if through_rustix(cx, path) {
    return Some(Platform::Rustix);
  }
  origin_through_alias(cx, path.res.opt_def_id()?)
}

pub fn reexport(cx: &LateContext<'_>, module: HirId, child: &ModChild) -> Option<Platform> {
  if child.reexport_chain.is_empty()
    || !child.vis.is_public()
    || !cx.effective_visibilities.is_exported(module.owner.def_id)
  {
    return None;
  }
  for import in &child.reexport_chain {
    if let Some(local) = import.id().and_then(DefId::as_local)
      && let Node::Item(item) = cx.tcx.hir_node_by_def_id(local)
      && let ItemKind::Use(path, _) = item.kind
      && through_rustix(cx, path)
    {
      return Some(Platform::Rustix);
    }
  }
  origin(cx, child.res.opt_def_id()?)
}
