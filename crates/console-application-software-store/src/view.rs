//! Software Store data and actions for the shared catalogue and dialogs.

use console_core_schema::{Identity, Schema};
use std::cmp::Ordering;
use std::convert::Infallible;

use console_core_color::palette::Wearing;
use console_device_external_programs::Installed;
use console_core_geometry::Size;
use console_core_number_conversion::fitted;
use console_panel_user_interface::storefront::{
  self, Catalogue, DetailActions, Dialog, DialogBody, Entry, Introduction, Link, Message, Search,
};
use console_panel_user_interface::ui::canvas::Interaction;
use console_panel_user_interface::ui::theme;

use crate::catalogue::{Package, Source};
use crate::maintenance::InventoryRead;
use crate::{
  Action, Availability, ChangeStatus, DetailPage, LaunchStatus, Operation, Page,
  ProfileAvailability, SearchStatus, Shop,
};

pub type Frame = storefront::Frame<Action>;

pub struct Theme {
  pub(super) colors: Wearing,
}

impl Theme {
  pub fn new() -> Result<Self, Box<dyn std::error::Error>> {
    let colors = theme::LocalPalette::run(theme::current())?;
    Ok(Self { colors })
  }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PageView {
  Browse,
  Installed,
  Search,
  InstalledSearch,
}

impl PageView {
  pub(super) fn current(shop: &Shop) -> Result<Self, Infallible> {
    let Ok(query) = shop.query();
    Ok(match (shop.page, query.trim()) {
      (Page::Browse, "") => Self::Browse,
      (Page::Browse, _) => Self::Search,
      (Page::Installed, "") => Self::Installed,
      (Page::Installed, _) => Self::InstalledSearch,
    })
  }
}

#[must_use]
pub fn draw(shop: &Shop, room: Size<u32>, theme: &Theme) -> Result<Frame, Infallible> {
  let Ok(hover) = shop.hover.target();
  let interaction = Interaction {
    focus: shop.focus,
    hover: hover.map(|(_, action)| action),
  };

  draw_catalogue(shop, room, theme, interaction)
}

fn draw_catalogue(
  shop: &Shop,
  room: Size<u32>,
  theme: &Theme,
  interaction: Interaction<Action>,
) -> Result<Frame, Infallible> {
  let Ok(page) = PageView::current(shop);
  let Ok(rows) = shop.rows();
  let details: Vec<_> = rows
    .iter()
    .map(|item| {
      let Ok(source) = item.source.label();
      let Ok(name) = item.source.name();
      let description = match item.description.as_str() {
        "" => name,
        description => description,
      };

      match item.version.as_str() {
        "" => format!("{source}, {description}"),
        version => format!("{source}, {version}, {description}"),
      }
    })
    .collect();
  let Ok(status) = catalogue_status(shop, page, &rows);
  let Ok(search) = search(shop);
  let Ok(introduction) = introduction(shop, page, &rows);
  let Ok(problem) = search_notice(shop, page);
  let advisory = (matches!(
    (shop.page, shop.nix_available),
    (Page::Browse, Installed::No)
  ))
  .then_some(Message {
    title: "Nixpkgs search is unavailable",
    detail: Some("Install Nix to enable the Nixpkgs catalogue alongside your other sources."),
  });
  let Ok(selected) = shop.page.index();
  let Ok(scroll) = shop.scroll_position();
  let view = Catalogue {
    header: console_panel_user_interface::strip::Header {
      title: "Console Store",
      tabs: &["Browse", "Installed"],
      selected,
      select: Action::SelectTab,
      previous: Action::PreviousTab,
      next: Action::NextTab,
      close: Action::Close,
    },
    search,
    notice: None,
    status: &status,
    advisory,
    problem,
    introduction,
    scroll,
  };
  let Ok(frame) = storefront::catalogue(
    &view,
    room,
    theme.colors,
    interaction,
    rows
      .iter()
      .zip(&details)
      .enumerate()
      .map(|(index, (item, detail))| {
        let Ok(position) = fitted::<_, u32>(index);
        let Ok(entry) = entry(shop, item, detail, Action::Details(position));
        entry
      }),
  );
  Ok(frame)
}

fn catalogue_status(shop: &Shop, page: PageView, rows: &[Package]) -> Result<String, Infallible> {
  match page {
    PageView::Search => search_subtitle(shop, rows),
    PageView::InstalledSearch => installed_status(rows),
    PageView::Browse | PageView::Installed => Ok(String::new()),
  }
}

fn installed_status(rows: &[Package]) -> Result<String, Infallible> {
  Ok(match rows {
    [] => String::new(),
    [_] => "1 installed package found".to_owned(),
    [_, _, ..] => format!("{} installed packages found", rows.len()),
  })
}

fn search(shop: &Shop) -> Result<Search<'_, Action>, Infallible> {
  Ok(Search {
    edit: Action::Search,
    clear: Action::ClearSearch,
    placeholder: match shop.page {
      Page::Browse => "Search for an app or package",
      Page::Installed => "Search installed packages",
    },
    field: &shop.query,
    preedit: shop.preedit.as_ref(),
  })
}

fn search_notice(
  shop: &Shop,
  page: PageView,
) -> Result<Option<storefront::Notice<'_, Action>>, Infallible> {
  let Ok(problem) =
    Identity::SCHEMA.when_equivalent(&page, &PageView::Search, || shop.search_problem.as_ref());
  Ok(problem.flatten().map(|notice| storefront::Notice {
    message: Message {
      title: &notice.title,
      detail: notice.detail.as_deref(),
    },
    details: notice.error.as_ref().map(|_| Link {
      label: "Details",
      action: Action::SearchDetails,
    }),
    retry: Some(Action::RetrySearch),
  }))
}

fn search_subtitle(shop: &Shop, rows: &[Package]) -> Result<String, Infallible> {
  let Ok(status) = shop.searching();

  match status {
    SearchStatus::Searching => return Ok("Searching package sources…".to_owned()),
    SearchStatus::Ready => {}
  }

  match (&shop.search_problem, rows) {
    (Some(_), []) => return Ok(String::new()),
    (Some(_), [_, ..]) => return Ok("Showing results from available sources.".to_owned()),
    (None, _) => {}
  }

  search_subtitle_match_count(shop, rows)
}

fn search_subtitle_match_count(shop: &Shop, rows: &[Package]) -> Result<String, Infallible> {
  let Ok(visible) = fitted::<_, u32>(rows.len());
  let Ok(total) = shop.match_count();
  Ok(match total.cmp(&visible) {
    Ordering::Greater => format!(
      "Showing {visible} of {total} packages. Use a narrower search for more specific results."
    ),
    Ordering::Equal | Ordering::Less => match (total, rows) {
      (0, []) => "Search by name or by what you want to do.".to_owned(),
      (0, _) => "Featured matches".to_owned(),
      _ => format!("{total} packages found"),
    },
  })
}

fn introduction(
  shop: &Shop,
  page: PageView,
  rows: &[Package],
) -> Result<Introduction<'static, Action>, Infallible> {
  match (page, rows) {
    (PageView::Search | PageView::Installed | PageView::InstalledSearch, []) => empty(shop, page),
    (PageView::Browse, _)
    | (PageView::Search | PageView::Installed | PageView::InstalledSearch, [_, ..]) => {
      Ok(Introduction::None)
    }
  }
}

const NO_INSTALLED_MATCHES: (&str, &str, Option<Link<'static, Action>>) = (
  "No installed packages match",
  "Try a different name or clear the search.",
  None,
);

fn empty(shop: &Shop, page: PageView) -> Result<Introduction<'static, Action>, Infallible> {
  let Ok(search) = shop.searching();
  let Ok(reading) = shop.maintenance.reading();

  let (title, detail, link) = match (
    page,
    search,
    &shop.search_problem,
    shop.installed.as_slice(),
  ) {
    (PageView::Search, SearchStatus::Searching, _, _) => (
      "Looking for packages",
      "The first search can take a little longer.",
      None,
    ),
    (PageView::Search, SearchStatus::Ready, Some(_), _) => {
      return Ok(Introduction::None);
    }
    (PageView::Search, SearchStatus::Ready, None, _) => (
      "No packages found",
      "Try a shorter name or a word like video or paint.",
      None,
    ),
    (PageView::InstalledSearch, _, _, [_, ..]) => NO_INSTALLED_MATCHES,
    (PageView::Installed | PageView::InstalledSearch | PageView::Browse, _, _, _) => {
      return empty_inventory(shop, page, reading);
    }
  };
  Ok(Introduction::Empty {
    message: Message {
      title,
      detail: Some(detail),
    },
    link,
  })
}

fn empty_inventory(
  shop: &Shop,
  page: PageView,
  reading: InventoryRead,
) -> Result<Introduction<'static, Action>, Infallible> {
  let (title, detail, link) = match (reading, shop.nix_available, shop.profile_available) {
    (InventoryRead::Pending, _, _) => (
      "Reading installed packages",
      "The store is loading your library.",
      None,
    ),
    (InventoryRead::Idle, Installed::Yes, ProfileAvailability::Unavailable) => (
      "Installed packages are unavailable",
      "Try refreshing the list.",
      Some(Link {
        label: "Refresh",
        action: Action::Refresh,
      }),
    ),
    (InventoryRead::Idle, Installed::No, _)
    | (InventoryRead::Idle, Installed::Yes, ProfileAvailability::Ready) => match page {
      PageView::InstalledSearch => NO_INSTALLED_MATCHES,
      PageView::Browse | PageView::Search | PageView::Installed => (
        "Your shelf is empty",
        "Choose an app from Browse or Search to install it.",
        Some(Link {
          label: "Browse",
          action: Action::Page(Page::Browse),
        }),
      ),
    },
  };
  Ok(Introduction::Empty {
    message: Message {
      title,
      detail: Some(detail),
    },
    link,
  })
}

fn entry<'a>(
  shop: &Shop,
  item: &'a Package,
  detail: &'a str,
  action: Action,
) -> Result<Entry<'a, Action>, Infallible> {
  let indicator = match shop.page {
    Page::Installed => "✓",
    Page::Browse => {
      let Ok(local) = shop.local(item);

      local
        .as_ref()
        .map_or(console_panel_user_interface::marks::INTO, |_| "✓")
    }
  };
  Ok(Entry {
    title: &item.title,
    detail,
    indicator,
    action,
  })
}

fn removal_message(source: &Source) -> Result<&'static str, Infallible> {
  Ok(match source {
    Source::Pacman(_) | Source::Aur(_) => {
      "Removes this package from the system. Administrator approval is required."
    }
    Source::Mise { .. } => {
      "Removes this installed version. Any project using it may need to install it again."
    }
    Source::Flatpak(_) => "Removes this app from the selected Flatpak installation.",
    Source::Nix(_) => "Removes this package from your Console Store profile.",
  })
}

pub fn draw_details(
  shop: &Shop,
  detail: &DetailPage,
  room: Size<u32>,
  theme: &Theme,
  interaction: Interaction<Action>,
) -> Result<Frame, Infallible> {
  let text;
  let body = match detail {
    DetailPage::Package(item) => {
      let Ok(source) = item.source.label();
      let Ok(name) = item.source.name();
      text = match item.version.as_str() {
        "" => format!("{source}, {name}"),
        version => format!("{source}, {name} {version}"),
      };
      let Ok((actions, feedback)) = package_actions(shop, item);
      let Ok(footprint) = shop.footprint.text();
      DialogBody::Details {
        title: &item.title,
        subtitle: &text,
        description: &item.description,
        footprint,
        actions,
        feedback,
      }
    }
    DetailPage::Remove(item) => {
      text = format!("Remove {}?", item.package.title);
      let Ok(description) = removal_message(&item.package.source);
      DialogBody::Confirmation {
        title: &text,
        description,
        confirm: Link {
          label: "Remove package",
          action: Action::ConfirmRemove,
        },
        cancel: Link {
          label: "Cancel",
          action: Action::Back,
        },
      }
    }
    DetailPage::Error {
      summary,
      text: report,
    } => DialogBody::Report {
      title: summary,
      report,
    },
  };
  let view = Dialog {
    close: Action::DismissDetails,
    body,
  };
  let Ok(frame) = storefront::dialog(&view, room, theme.colors, interaction);
  Ok(frame)
}

fn package_actions<'a>(
  shop: &'a Shop,
  item: &Package,
) -> Result<(DetailActions<'a, Action>, Option<Message<'a>>), Infallible> {
  let Ok(pending) = shop.maintenance.pending();
  let current = pending.and_then(|change| {
    let Ok(selected) =
      Identity::SCHEMA.when_equivalent(&change.package.source, &item.source, || change);
    selected
  });

  match current {
    Some(change) => {
      let message = match change.operation {
        Operation::Install => "Installing…",
        Operation::Remove => "Removing…",
      };
      return Ok((DetailActions::Message(message), None));
    }
    None => {}
  }

  package_actions_change_feedback(shop, item)
}

fn package_actions_change_feedback<'a>(
  shop: &'a Shop,
  item: &Package,
) -> Result<(DetailActions<'a, Action>, Option<Message<'a>>), Infallible> {
  let Ok(feedback) = shop.feedback_for(&item.source);
  let message = match feedback {
    Some(ChangeStatus::Synchronizing(operation)) => {
      let message = match operation {
        Operation::Install => "Installed. Updating your library…",
        Operation::Remove => "Removed. Updating your library…",
      };
      return Ok((DetailActions::Message(message), None));
    }
    Some(ChangeStatus::Failed(notice)) => Some(Message {
      title: &notice.title,
      detail: notice.detail.as_deref().or(notice.error.as_deref()),
    }),
    None => None,
  };
  let Ok(actions) = available_actions(shop, item);
  Ok((actions, message))
}

fn available_actions(
  shop: &Shop,
  item: &Package,
) -> Result<DetailActions<'static, Action>, Infallible> {
  let Ok(installed) = shop.local(item);
  let Ok(availability) = shop.can_change(&item.source);

  Ok(match (installed, availability) {
    (Some(local), permission) => return installed_actions(shop, local, permission),
    (None, Availability::Ready) => return installation_action(&item.source),
    (None, Availability::Busy) => {
      DetailActions::Message("Another package change is in progress.")
    }
    (None, Availability::Absent) => return unavailable_action(&item.source),
  })
}

fn installed_actions(
  shop: &Shop,
  local: &crate::packages::Local,
  permission: Availability,
) -> Result<DetailActions<'static, Action>, Infallible> {
  let Ok(launch) = crate::packages::LocalPrograms::run(local.launch_label());
  let primary = match shop.launching {
    LaunchStatus::Idle => launch.map(|label| Link {
      label,
      action: Action::Open,
    }),
    LaunchStatus::Opening => None,
  };
  let Ok(removable) = local.removable();
  let secondary = match (permission, removable) {
    (Availability::Ready, crate::packages::Removal::Optional) => Some(Link {
      label: "Remove",
      action: Action::Remove,
    }),
    (Availability::Busy | Availability::Absent, _) | (_, crate::packages::Removal::Required) => {
      None
    }
  };
  Ok(DetailActions::PrimaryOrStatus {
    primary,
    status: match removable {
      crate::packages::Removal::Optional => "Installed",
      crate::packages::Removal::Required => "Installed (required by Console)",
    },
    secondary,
  })
}

fn installation_action(source: &Source) -> Result<DetailActions<'static, Action>, Infallible> {
  Ok(DetailActions::WithHint {
    primary: Link {
      label: "Install",
      action: Action::Install,
    },
    hint: match source {
      Source::Nix(_) => "Installs for your user",
      Source::Pacman(_) => "Installs on the system with pacman",
      Source::Aur(_) => "Opens a terminal to review and install with yay",
      Source::Flatpak(_) => "Installs through the selected Flatpak remote",
      Source::Mise { .. } => "Installs the latest version with mise",
    },
  })
}

fn unavailable_action(source: &Source) -> Result<DetailActions<'static, Action>, Infallible> {
  Ok(DetailActions::Message(match source {
    Source::Nix(_) => "Install Nix to use this catalogue.",
    Source::Pacman(_) => "Installing system packages requires a PolicyKit authentication agent.",
    Source::Aur(_) => "Install Alacritty to review and install this AUR package.",
    Source::Flatpak(_) | Source::Mise { .. } => "This package source is unavailable.",
  }))
}
