//! Forward may-analysis on whole locals. A future cleanup block can contain
//! a conditional drop even after a guard was moved, so backwards liveness
//! alone would report waits after an explicit release.

use rustc_index::bit_set::DenseBitSet;
use rustc_middle::mir::visit::{
  MutatingUseContext, NonMutatingUseContext, NonUseContext, PlaceContext, VisitPlacesWith,
  Visitor,
};
use rustc_middle::mir::{self, CallReturnPlaces, Local, Location, Place, TerminatorEdges};
use rustc_mir_dataflow::Analysis;

pub struct Locals;

fn transfer(state: &mut DenseBitSet<Local>, place: Place<'_>, context: PlaceContext) {
  let Some(local) = place.as_local() else {
    return;
  };
  match context {
    PlaceContext::MutatingUse(MutatingUseContext::Store) => {
      state.insert(local);
    }
    PlaceContext::NonMutatingUse(NonMutatingUseContext::Move)
    | PlaceContext::MutatingUse(MutatingUseContext::Drop)
    | PlaceContext::NonUse(NonUseContext::StorageLive | NonUseContext::StorageDead) => {
      state.remove(local);
    }
    _ => {}
  }
}

impl<'tcx> Analysis<'tcx> for Locals {
  type Domain = DenseBitSet<Local>;
  const NAME: &'static str = "initialized_locals";

  fn bottom_value(&self, body: &mir::Body<'tcx>) -> Self::Domain {
    DenseBitSet::new_empty(body.local_decls.len())
  }

  fn initialize_start_block(&self, body: &mir::Body<'tcx>, state: &mut Self::Domain) {
    for local in body.args_iter() {
      state.insert(local);
    }
  }

  fn apply_primary_statement_effect(
    &self,
    state: &mut Self::Domain,
    statement: &mir::Statement<'tcx>,
    location: Location,
  ) {
    VisitPlacesWith(|place, context| transfer(state, place, context))
      .visit_statement(statement, location);
  }

  fn apply_primary_terminator_effect<'mir>(
    &self,
    state: &mut Self::Domain,
    term: &'mir mir::Terminator<'tcx>,
    location: Location,
  ) -> TerminatorEdges<'mir, 'tcx> {
    VisitPlacesWith(|place, context| transfer(state, place, context))
      .visit_terminator(term, location);
    term.edges()
  }

  fn apply_call_return_effect(
    &self,
    state: &mut Self::Domain,
    _: mir::BasicBlock,
    places: CallReturnPlaces<'_, 'tcx>,
  ) {
    places.for_each(|place| {
      if let Some(local) = place.as_local() {
        state.insert(local);
      }
    });
  }
}
