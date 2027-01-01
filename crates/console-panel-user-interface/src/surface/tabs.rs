//! Replace and extend tabs while preserving per-page viewports.

use super::{CardModel, PageViewport, Reveal, SearchFocus, nth};
use crate::page::Beside;
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_input_text::TextField;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TabGrowth {
  Grew,
  Unchanged,
}

enum TabSelection {
  Stayed,
  Moved(u32),
  Replaced,
}

pub(super) fn update_tabs(state: &mut CardModel) -> Result<TabGrowth, Never> {
  let update = match state
    .pages
    .first()
    .and_then(|page| page.tab_updates.as_ref())
  {
    Some(update) => update,
    None => return Ok(TabGrowth::Unchanged),
  };
  let Ok(pending) = update();

  match pending {
    Some(change) => replace_tabs(state, change),
    None => Ok(TabGrowth::Unchanged),
  }
}

fn replace_tabs(
  state: &mut CardModel,
  change: crate::page::TabUpdate,
) -> Result<TabGrowth, Never> {
  let changes = change.pages;
  let former = (0_u32..)
    .zip(&changes)
    .find_map(|(slot, (_, previous))| (*previous == Some(state.here)).then_some(slot));
  let Ok(selection) = update_selection(state, former);
  let (mut pages, viewports): (Vec<_>, Vec<_>) = changes
    .into_iter()
    .map(|(page, previous)| {
      let Ok(viewport) = tab_viewport(state, previous);

      (page, viewport)
    })
    .unzip();

  match pages.first_mut() {
    Some(first) => {
      first.tab_updates = state
        .pages
        .first_mut()
        .and_then(|page| page.tab_updates.take())
    }
    None => return Ok(TabGrowth::Unchanged),
  }

  let Ok(()) = select_updated_tab(state, &viewports, selection);

  state.from_tab = 0;
  state.pages = pages;
  state.page_viewports = viewports;

  Ok(TabGrowth::Grew)
}

fn select_updated_tab(
  state: &mut CardModel,
  viewports: &[PageViewport],
  selection: TabSelection,
) -> Result<(), Never> {
  match selection {
    TabSelection::Stayed => {}
    TabSelection::Moved(next) => state.here = next,
    TabSelection::Replaced => {
      let Ok(viewport) = update_replaced(viewports);
      state.here = 0;
      state.typed = TextField::default();
      state.zoom = None;
      state.shown = None;
      state.at = viewport.at;
      state.scroll = viewport.scroll;
      state.reveal = viewport.at.map_or(Reveal::Focus, |_| Reveal::Scrolled);
      state.beside = Beside::No;
      state.selected.clear();
      let Ok(()) = state.focus_search(SearchFocus::Input);
    }
  }

  update_tabs_for_selection(state, selection)
}

fn update_selection(state: &mut CardModel, former: Option<u32>) -> Result<TabSelection, Never> {
  Ok(match former {
    Some(slot) => match slot.cmp(&state.here) {
      core::cmp::Ordering::Equal => TabSelection::Stayed,
      core::cmp::Ordering::Less | core::cmp::Ordering::Greater => TabSelection::Moved(slot),
    },
    None => TabSelection::Replaced,
  })
}

fn update_replaced(viewports: &[PageViewport]) -> Result<PageViewport, Never> {
  Ok(match viewports.first() {
    Some(home) => *home,
    None => PageViewport::default(),
  })
}

fn update_tabs_for_selection(
  state: &mut CardModel,
  selection: TabSelection,
) -> Result<(), Never> {
  match selection {
    TabSelection::Stayed => {}
    TabSelection::Moved(_) | TabSelection::Replaced => {
      state.asking = None;
      state.sure = None;
      state.pressing = None;
    }
  }

  Ok(())
}

fn tab_viewport(state: &CardModel, previous: Option<u32>) -> Result<PageViewport, Never> {
  let slot = match previous {
    Some(slot) => slot,
    None => return Ok(PageViewport::default()),
  };

  match slot.cmp(&state.here) {
    core::cmp::Ordering::Equal => Ok(PageViewport {
      at: state.at,
      scroll: state.scroll,
    }),
    core::cmp::Ordering::Less | core::cmp::Ordering::Greater => {
      let Ok(remembered) = nth(&state.page_viewports, slot);

      tab_viewport_with_remembered(remembered)
    }
  }
}

fn tab_viewport_with_remembered(
  remembered: Option<&PageViewport>,
) -> Result<PageViewport, Never> {
  Ok(match remembered {
    Some(saved) => *saved,
    None => PageViewport::default(),
  })
}

pub(super) fn extend_tabs(state: &mut CardModel, shown: Option<u32>) -> Result<TabGrowth, Never> {
  use crate::page::Neighbor;

  let selected = state.here;

  match shown.cmp(&Some(selected)) {
    std::cmp::Ordering::Equal => return Ok(TabGrowth::Unchanged),
    std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {}
  }

  let Ok(last) = fitted::<_, u32>(state.pages.len().within_limits_subtract(1));
  let edge = match (selected == 0, selected == last) {
    (true, _) => Neighbor::Before,
    (false, true) => Neighbor::After,
    (false, false) => return Ok(TabGrowth::Unchanged),
  };
  add_neighbor(state, edge)
}

fn add_neighbor(state: &mut CardModel, edge: crate::page::Neighbor) -> Result<TabGrowth, Never> {
  use crate::page::Neighbor;
  let selected = state.here;
  let Ok(selected_page) = nth(&state.pages, selected);
  let adjacent = match selected_page.and_then(|page| page.adjacent.as_ref()) {
    Some(adjacent) => adjacent,
    None => return Ok(TabGrowth::Unchanged),
  };
  let Ok(neighbor) = adjacent(edge);

  Ok(match (edge, neighbor) {
    (Neighbor::Before, Some(page)) => {
      state.pages.insert(0, page);
      state.page_viewports.insert(0, PageViewport::default());
      state.here = selected.within_limits_add(1);
      TabGrowth::Grew
    }
    (Neighbor::After, Some(page)) => {
      state.pages.push(page);
      state.page_viewports.push(PageViewport::default());
      TabGrowth::Grew
    }
    (_, None) => TabGrowth::Unchanged,
  })
}
