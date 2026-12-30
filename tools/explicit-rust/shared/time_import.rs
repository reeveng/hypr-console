//! Rewrite simple grouped imports without changing visibility or attributes.

use rustc_hir::{Item, ItemKind, Node, UseKind};
use rustc_lint::{LateContext, LintContext};
use rustc_span::Span;

// Keep the use item intact so its visibility and cfg attributes still apply
// to every member. Leave nested trees, comments, and globs for review.
pub fn grouped_import(
  cx: &LateContext<'_>,
  item: &Item<'_>,
  target: &str,
  provider: &str,
) -> Option<(Span, String)> {
  let members = cx
    .tcx
    .hir_parent_iter(item.hir_id())
    .find_map(|(_, node)| match node {
      Node::Crate(module) => Some(module.item_ids),
      Node::Item(Item {
        kind: ItemKind::Mod(_, module),
        ..
      }) => Some(module.item_ids),
      _ => None,
    })?;
  let group = members.iter().map(|&id| cx.tcx.hir_item(id)).find(|root| {
    matches!(root.kind, ItemKind::Use(_, UseKind::ListStem))
      && !root.span.from_expansion()
      && root.span.contains(item.span)
  })?;
  let source = cx.sess().source_map().span_to_snippet(group.span).ok()?;
  let (visibility, tree) = source.split_once("use ")?;
  let (prefix, list) = tree.strip_suffix("};")?.split_once("::{")?;
  if !matches!(
    prefix,
    "std::time" | "core::time" | "::std::time" | "::core::time"
  ) {
    return None;
  }
  let mut imports = Vec::new();
  let mut changed = false;
  for member in list
    .trim_end()
    .trim_end_matches(',')
    .split(',')
    .map(str::trim)
  {
    let name = member.split_whitespace().next()?;
    if name == "self"
      || !member
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | ' '))
    {
      return None;
    }
    let module = if name == target {
      changed = true;
      provider
    } else {
      prefix
    };
    imports.push(format!("{module}::{member}"));
  }
  changed.then(|| {
    (
      group.span,
      format!("{visibility}use {{{}}};", imports.join(", ")),
    )
  })
}
