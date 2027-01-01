use rustc_hir::{Item, ItemKind, def_id::DefId};
use rustc_lint::LateContext;
use rustc_middle::ty::AdtDef;
mod machine_contract;

pub fn implementation(cx: &LateContext<'_>, item: &Item<'_>) -> Option<DefId> {
  let ItemKind::Impl(implementation) = item.kind else {
    return None;
  };
  implementation.of_trait?;
  let id = item.owner_id.to_def_id();
  let interface = cx.tcx.impl_trait_ref(id).skip_binder().def_id;
  (machine_contract::is_owner(cx.tcx.crate_name(interface.krate).as_str())
    && matches!(
      cx.tcx.item_name(interface).as_str(),
      "SingleEffectMachine" | "MultiEffectMachine"
    ))
  .then_some(id)
}

pub fn associated<'tcx>(cx: &LateContext<'tcx>, id: DefId, name: &str) -> Option<AdtDef<'tcx>> {
  let member = cx
    .tcx
    .associated_items(id)
    .in_definition_order()
    .find(|item| {
      item
        .opt_name()
        .is_some_and(|symbol| symbol.as_str() == name)
    })?;
  cx.tcx
    .type_of(member.def_id)
    .instantiate_identity()
    .skip_normalization()
    .ty_adt_def()
}
