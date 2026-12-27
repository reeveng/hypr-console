//! The browser's native downloads view. Search uses the current snapshot
//! while a replacement catalog is built on the scanner thread.

use console_core_arithmetic::{
  SignedChange, WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract,
};
use std::io;
use std::path::PathBuf;

use console_core_color::palette::Wearing;
use console_core_fonts::Font;
use console_core_geometry::{Point, Rectangle, Size};
use console_core_highlight::under;
use console_core_never::Never;
use console_core_number_conversion::{fixed_index, index, toward_zero_u32};
use console_input_key_symbols::Keysym;
use console_input_text::{TextField, Typed};
use console_panel_user_interface::field::menu;
use console_panel_user_interface::ui::painting::{self, Frame};
use console_panel_user_interface::ui::shapes::{Clip, Edge, Line, Shape};
use console_panel_user_interface::ui::surface::KeyPress;

use crate::download_catalog::{Catalog, FileAction, Matches, Record};
use crate::downloads::{self, Id};
use crate::settings::{Alignment, label_at};
use crate::toolbar::{self, CONTROL, CONTROL_SHIFT, SHIFT, edit_press, measured, panel, words};

const SEARCH_LIMIT: u64 = 256;
const ROW_TOP: i32 = 119;
const ROW_HEIGHT: i32 = 56;

pub(crate) enum Action {
  Handled,
  Dismiss,
  Refresh,
  Open(Target),
  File { id: Id, action: FileAction },
}

pub(crate) enum Target {
  Folder,
  File(Id),
}

struct RowMenu {
  id: Id,
  anchor: i32,
  focus: FileAction,
  drawn: Option<[Rectangle<i32>; 2]>,
}

#[derive(Default)]
enum FileActivity {
  #[default]
  Idle,
  Working,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Focus {
  #[default]
  Search,
  Rows,
  Folder,
  Refresh,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Visibility {
  Hidden,
  Visible,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Drawing {
  Pending,
  Current,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Availability {
  Ready,
  Pending,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum FileProgress {
  Working,
  Idle,
}

#[derive(Default)]
enum Window {
  #[default]
  Hidden,
  Visible(Drawing),
}

type CatalogState = console_core_state_machine::observation::Observation<Catalog, &'static str>;

#[derive(Default)]
pub(crate) struct View {
  window: Window,
  catalog: CatalogState,
  matches: Matches,
  search: TextField,
  focus: Focus,
  selected: u64,
  first: u64,
  layout: Option<Layout>,
  drawn_rows: Vec<Id>,
  menu: Option<RowMenu>,
  file_activity: FileActivity,
}

impl Focus {
  fn next(self) -> Result<Self, Never> {
    Ok(match self {
      Self::Search => Self::Rows,
      Self::Rows => Self::Folder,
      Self::Folder => Self::Refresh,
      Self::Refresh => Self::Search,
    })
  }

  fn previous(self) -> Result<Self, Never> {
    Ok(match self {
      Self::Search => Self::Refresh,
      Self::Rows => Self::Search,
      Self::Folder => Self::Rows,
      Self::Refresh => Self::Folder,
    })
  }
}

impl View {
  pub(crate) fn open(&mut self) -> Result<(), Never> {
    self.window = Window::Visible(Drawing::Pending);
    self.focus = Focus::Search;
    let Ok(caret) = self.search.caret();
    let Ok(_) = self.search.moved_to(caret);
    self.layout = None;
    self.drawn_rows.clear();
    self.menu = None;

    Ok(())
  }

  pub(crate) fn begin(&mut self) -> Result<(), Never> {
    let Ok(()) = self.catalog.begin();
    let Ok(()) = self.invalidate();

    Ok(())
  }

  pub(crate) fn replace(
    &mut self,
    catalog: Catalog,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let Ok(previous) = self.catalog.snapshot();
      let selected = previous
        .and_then(|old| {
          let Ok(row) = old.row(&self.matches, self.selected);

          row
        })
        .map(|record| record.id.clone());
      let Ok(()) = self.catalog.resolve(Ok(catalog));
      let Ok(()) = self.find();
      let Ok(current) = self.catalog.snapshot();
      let position = selected.as_ref().and_then(|id| {
        let recorded = current?;
        let Ok(catalog_position) = recorded.position(&self.matches, id);

        catalog_position
      });

      match (position, self.focus) {
        (Some(position_2), _) => {
          self.selected = position_2;
          let Ok(()) = self.reveal();
        }
        (None, Focus::Rows) => self.focus = Focus::Search,
        (None, Focus::Search | Focus::Folder | Focus::Refresh) => {}
      }
    };

    Ok(())
  }

  pub(crate) fn report(&mut self, message: &'static str) -> Result<(), Never> {
    let Ok(()) = self.catalog.resolve(Err(message));
    let Ok(()) = self.invalidate();

    Ok(())
  }

  #[must_use]
  pub(crate) fn file_busy(&self) -> Result<FileProgress, Never> {
    Ok(match self.file_activity {
      FileActivity::Working => FileProgress::Working,
      FileActivity::Idle => FileProgress::Idle,
    })
  }

  pub(crate) fn file_started(&mut self, action: FileAction) -> Result<(), Never> {
    self.file_activity = FileActivity::Working;
    let message = match action {
      FileAction::Reveal => "Opening file location…",
      FileAction::Trash => "Moving to Trash…",
    };
    let Ok(()) = console_notifications_client::LocalNotifications::run(console_notifications_client::notify(
      console_notifications_client::Application("Browser"),
      message,
      None,
    ));

    let Ok(()) = self.invalidate();

    Ok(())
  }

  pub(crate) fn file_finished(&mut self, message: Option<&'static str>) -> Result<(), Never> {
    self.file_activity = FileActivity::Idle;

    match message {
      Some(notice) => {
        let Ok(()) =
          console_notifications_client::LocalNotifications::run(console_notifications_client::notify(
            console_notifications_client::Application("Browser"),
            notice,
            None,
          ));
      }
      None => {}
    }

    let Ok(()) = self.invalidate();

    Ok(())
  }

  pub(crate) fn file(&self, id: &Id) -> io::Result<PathBuf> {
    let Ok(current) = self.catalog.snapshot();

    match current {
      Some(catalog) => Self::catalog_file(catalog, id),
      None => {
        let root = downloads::LocalDownloads::run(downloads::folder())?;
        downloads::LocalDownloads::run(downloads::locate(&root, id))
      }
    }
  }

  fn catalog_file(catalog: &Catalog, id: &Id) -> io::Result<PathBuf> {
    match console_core_atomic_writes::LocalFiles::run(catalog.file(id)) {
      Ok(path) => Ok(path),
      Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
        std::cmp::Ordering::Equal => {
          downloads::LocalDownloads::run(downloads::locate(&catalog.root, id))
        }
        std::cmp::Ordering::Less | std::cmp::Ordering::Greater => Err(fault),
      },
    }
  }

  #[must_use]
  pub(crate) fn availability(&self) -> Result<Availability, Never> {
    Ok(match self.catalog {
      CatalogState::Ready(_)
      | CatalogState::Failed {
        previous: Some(_), ..
      } => Availability::Ready,
      CatalogState::Empty
      | CatalogState::Reading(_)
      | CatalogState::Failed { previous: None, .. } => Availability::Pending,
    })
  }

  pub(crate) fn visibility(&self) -> Result<Visibility, Never> {
    Ok(match self.window {
      Window::Hidden => Visibility::Hidden,
      Window::Visible(_) => Visibility::Visible,
    })
  }

  pub(crate) fn drawing(&self) -> Result<Drawing, Never> {
    Ok(match self.window {
      Window::Hidden => Drawing::Current,
      Window::Visible(drawing) => drawing,
    })
  }

  pub(crate) fn close(&mut self) -> Result<(), Never> {
    self.window = Window::Hidden;
    Ok(())
  }

  fn invalidate(&mut self) -> Result<(), Never> {
    match self.window {
      Window::Hidden => {}
      Window::Visible(_) => self.window = Window::Visible(Drawing::Pending),
    }

    Ok(())
  }

  pub(crate) fn key(&mut self, key: Keysym, mods: u32) -> Result<Action, Never> {
    let Ok(()) = self.invalidate();

    match (mods, key) {
      (0, Keysym::Escape) => self.escape(),
      (0, Keysym::F6 | Keysym::F18 | Keysym::XF86Launch9) | (CONTROL, Keysym::j | Keysym::w) => {
        Ok(Action::Dismiss)
      }
      (CONTROL, Keysym::r) | (0, Keysym::F5) => Ok(Action::Refresh),
      _ => self.focused_key(key, mods),
    }
  }

  fn escape(&mut self) -> Result<Action, Never> {
    Ok(match (self.menu.take(), self.focus) {
      (Some(_menu), _) => Action::Handled,
      (None, Focus::Search) => {
        self.focus = Focus::Rows;
        let Ok(caret) = self.search.caret();
        let Ok(_) = self.search.moved_to(caret);
        Action::Handled
      }
      (None, _) => Action::Dismiss,
    })
  }

  fn focused_key(&mut self, key: Keysym, mods: u32) -> Result<Action, Never> {
    match (self.menu.as_ref(), mods, key) {
      (Some(menu), _, _) => self.menu_key(key, mods, menu.focus),
      (None, 0, Keysym::Tab) => {
        let Ok(next) = self.focus.next();
        self.focus = next;
        Ok(Action::Handled)
      }
      (None, SHIFT, Keysym::Tab | Keysym::ISO_Left_Tab) => {
        let Ok(previous) = self.focus.previous();
        self.focus = previous;
        Ok(Action::Handled)
      }
      (None, 0, Keysym::Return | Keysym::KP_Enter) => self.activate(),
      (None, _, _) => self.row_key(key, mods),
    }
  }

  fn row_key(&mut self, key: Keysym, mods: u32) -> Result<Action, Never> {
    match (self.focus, mods, key, self.selected) {
      (Focus::Rows, SHIFT, Keysym::F10, _)
      | (Focus::Rows, 0, Keysym::Menu | Keysym::Right, _) => self.selected_menu(),
      (Focus::Rows, 0, Keysym::Up, 0) => {
        self.focus = Focus::Search;
        Ok(Action::Handled)
      }
      (_, 0, Keysym::Down | Keysym::Up | Keysym::Page_Down | Keysym::Page_Up, _) => {
        self.move_by_key(key)
      }
      (Focus::Search, _, _, _) => self.search_key(key, mods),
      _ => Ok(Action::Handled),
    }
  }

  fn move_by_key(&mut self, key: Keysym) -> Result<Action, Never> {
    let Ok(page) = self.page_rows();

    match key {
      Keysym::Down => self.move_rows(1),
      Keysym::Up => self.move_rows(-1),
      Keysym::Page_Down => self.move_rows(page),
      Keysym::Page_Up => self.move_rows(page.wrapping_neg()),
      _ => Ok(Action::Handled),
    }
  }

  fn search_key(&mut self, key: Keysym, mods: u32) -> Result<Action, Never> {
    match (mods, key) {
      (CONTROL, Keysym::a) => {
        let Ok(press) = edit_press(key, mods);
        let Ok(_) = self.search.typed_press(press);
      }
      (0 | SHIFT, _) | (CONTROL | CONTROL_SHIFT, Keysym::BackSpace) => {
        let Ok(press) = edit_press(key, mods);
        let Ok(()) = self.edit(press);
      }
      _ => {}
    }

    Ok(Action::Handled)
  }

  fn activate(&mut self) -> Result<Action, Never> {
    match self.focus {
      Focus::Search => self.open_search(),
      Focus::Rows => self.open_row(self.selected),
      Focus::Folder => Ok(Action::Open(Target::Folder)),
      Focus::Refresh => Ok(Action::Refresh),
    }
  }

  fn open_search(&mut self) -> Result<Action, Never> {
    let Ok(search) = self.search.text();

    Ok(match Id::parse(search.trim()) {
      Ok(id) => Action::Open(Target::File(id)),
      Err(console_browser_downloads::InvalidId) => {
        self.focus = Focus::Rows;
        Action::Handled
      }
    })
  }

  fn menu_key(&mut self, key: Keysym, mods: u32, focused: FileAction) -> Result<Action, Never> {
    match (mods, key) {
      (0, Keysym::Return | Keysym::KP_Enter | Keysym::space) => self.choose_file_action(focused),
      (0, Keysym::Up) | (SHIFT, Keysym::Tab | Keysym::ISO_Left_Tab) => {
        self.focus_action(FileAction::Reveal)
      }
      (0, Keysym::Down | Keysym::Tab) => self.focus_action(FileAction::Trash),
      (0, Keysym::Left) => {
        self.menu = None;
        Ok(Action::Handled)
      }
      _ => Ok(Action::Handled),
    }
  }

  fn focus_action(&mut self, action: FileAction) -> Result<Action, Never> {
    match &mut self.menu {
      Some(menu) => menu.focus = action,
      None => {}
    }

    Ok(Action::Handled)
  }

  fn selected_menu(&mut self) -> core::result::Result<Action, console_core_never::Never> {
    let layout = match self.layout {
      Some(matched_layout) => matched_layout,
      ::core::option::Option::None => return Ok(Action::Handled),
    };

    let Ok(snapshot) = self.catalog.snapshot();
    let record = match snapshot.and_then(|catalog| {
      let Ok(row) = catalog.row(&self.matches, self.selected);

      row
    }) {
      Some(record) => record,
      None => return Ok(Action::Handled),
    };

    let Ok(offset) = console_core_number_conversion::fitted::<_, i32>(
      self.selected.within_limits_subtract(self.first),
    );
    self.menu = Some(RowMenu {
      id: record.id.clone(),
      anchor: layout
        .rows
        .origin
        .y
        .within_limits_add(offset.within_limits_multiply(ROW_HEIGHT)),
      focus: FileAction::Reveal,
      drawn: None,
    });

    Ok(Action::Handled)
  }

  fn choose_file_action(
    &mut self,
    action: FileAction,
  ) -> core::result::Result<Action, console_core_never::Never> {
    let Ok(()) = self.invalidate();

    Ok(
      self
        .menu
        .take()
        .map_or(Action::Handled, |menu| Action::File {
          id: menu.id,
          action,
        }),
    )
  }

  pub(crate) fn context_search(&mut self, at: Point<i32>) -> Result<Option<()>, Never> {
    let area = match self.layout {
      Some(layout) => layout.search,
      None => return Ok(None),
    };
    let Ok(hit) = under(at, &[area]);

    match hit {
      Some(0) => {
        self.menu = None;
        self.focus = Focus::Search;
        let Ok(()) = self.invalidate();
        Ok(Some(()))
      }
      Some(_) | None => Ok(None),
    }
  }

  pub(crate) fn menu_place(&self) -> Result<Option<Point<i32>>, Never> {
    Ok(match (self.focus, self.layout) {
      (Focus::Search, Some(layout)) => Some(layout.search.origin),
      _ => None,
    })
  }

  pub(crate) fn menu_action(&mut self, input: menu::Effect) -> Result<toolbar::Action, Never> {
    let Ok((action, typed)) = toolbar::edit_command(&mut self.search, input);
    let Ok(()) = match typed {
      Typed::Edited => self.find(),
      Typed::Moved | Typed::None => self.invalidate(),
    };
    Ok(action)
  }

  pub(crate) fn paste(&mut self, text: &str) -> Result<(), Never> {
    let Ok(current) = self.search.text();
    let Ok(selection) = self.search.selected_text();
    let Ok(kept) = fixed_index(
      current
        .len()
        .within_limits_subtract(selection.map_or(0, str::len)),
    );
    let Ok(limit) = index(SEARCH_LIMIT.within_limits_subtract(kept));
    let clipped = match text.get(..text.floor_char_boundary(limit)) {
      Some(clipped) => clipped,
      None => return Ok(()),
    };
    let Ok(typed) = self.search.paste(clipped);

    match typed {
      Typed::Edited => self.find(),
      Typed::Moved | Typed::None => Ok(()),
    }
  }

  fn edit(&mut self, press: KeyPress) -> Result<(), Never> {
    let Ok(letter) = press.key.char();
    let Ok(current) = self.search.text();
    let Ok(selected) = self.search.selection();

    let Ok(length) = fixed_index(current.len());

    match SearchInput::from(
      selected.is_none() && letter.is_some_and(|ch| !ch.is_control()) && length >= SEARCH_LIMIT,
    ) {
      SearchInput::Full => return Ok(()),
      SearchInput::Accepting => {}
    }

    let Ok(edited) = self.search.typed_press(press);
    self.after_edit(edited)
  }

  fn after_edit(&mut self, edited: Typed) -> Result<(), Never> {
    match edited {
      Typed::Edited => self.find(),
      Typed::None | Typed::Moved => Ok(()),
    }
  }

  fn find(&mut self) -> core::result::Result<(), console_core_never::Never> {
    {
      let Ok(query) = self.search.text();
      let Ok(snapshot) = self.catalog.snapshot();
      self.matches = snapshot.map_or(Matches::All, |index| {
        let Ok(search) = index.search(query);

        search
      });
      self.selected = 0;
      self.first = 0;
      let Ok(()) = self.invalidate();
    };

    Ok(())
  }

  pub(crate) fn click(&mut self, at: Point<i32>) -> Result<Action, Never> {
    let layout = match self.layout {
      Some(layout) => layout,
      None => return Ok(Action::Handled),
    };

    match &self.menu {
      Some(menu) => return self.menu_click(at, menu.drawn),
      None => {}
    }

    self.control_click(at, layout)
  }

  fn control_click(&mut self, at: Point<i32>, layout: Layout) -> Result<Action, Never> {
    let Ok(control) = under(at, &[layout.search, layout.folder, layout.refresh]);

    match control {
      Some(0) => {
        self.focus = Focus::Search;
        let Ok(()) = self.invalidate();
        Ok(Action::Handled)
      }
      Some(1) => Ok(Action::Open(Target::Folder)),
      Some(2) => Ok(Action::Refresh),
      Some(_) | None => self.row_click(at, layout),
    }
  }

  fn menu_click(
    &mut self,
    at: Point<i32>,
    drawn: Option<[Rectangle<i32>; 2]>,
  ) -> Result<Action, Never> {
    let actions = match drawn {
      Some(actions) => actions,
      None => return Ok(Action::Handled),
    };
    let Ok(hit) = under(at, &actions);

    match hit {
      Some(0) => self.choose_file_action(FileAction::Reveal),
      Some(1) => self.choose_file_action(FileAction::Trash),
      Some(_) | None => {
        self.menu = None;
        let Ok(()) = self.invalidate();
        Ok(Action::Handled)
      }
    }
  }

  fn row_click(&mut self, at: Point<i32>, layout: Layout) -> Result<Action, Never> {
    let Ok(in_rows) = under(at, &[layout.rows]);

    match RowHit::from(in_rows.is_some()) {
      RowHit::Inside => {}
      RowHit::Outside => return Ok(Action::Handled),
    }

    let delta = at.y.within_limits_subtract(ROW_TOP).div_euclid(ROW_HEIGHT);
    let position = match u32::try_from(delta) {
      Ok(position) => position,
      Err(_above_rows) => return Ok(Action::Handled),
    };
    let Ok(index) = console_core_number_conversion::index(position);
    let y = ROW_TOP.within_limits_add(delta.within_limits_multiply(ROW_HEIGHT));
    self.drawn_click(self.drawn_rows.get(index).cloned(), at, layout, y)
  }

  fn drawn_click(
    &mut self,
    drawn: Option<Id>,
    at: Point<i32>,
    layout: Layout,
    y: i32,
  ) -> Result<Action, Never> {
    let id = match drawn {
      Some(id) => id,
      None => return Ok(Action::Handled),
    };
    let Ok(row) = layout.row(y);
    let Ok(action) = actions_button(row);
    let Ok(on_actions) = under(at, &[action]);

    match RowPart::from(on_actions.is_some()) {
      RowPart::Actions => self.show_row_menu(id, y),
      RowPart::File => Ok(Action::Open(Target::File(id))),
    }
  }

  fn show_row_menu(&mut self, id: Id, y: i32) -> Result<Action, Never> {
    let Ok(snapshot) = self.catalog.snapshot();
    let position = snapshot.and_then(|catalog| {
      let Ok(visible_row) = catalog.position(&self.matches, &id);
      visible_row
    });

    match position {
      Some(visible_row) => self.selected = visible_row,
      None => {}
    }

    self.focus = Focus::Rows;
    self.menu = Some(RowMenu {
      id,
      anchor: y,
      focus: FileAction::Reveal,
      drawn: None,
    });
    let Ok(()) = self.invalidate();
    Ok(Action::Handled)
  }

  #[must_use]
  fn open_row(&self, row: u64) -> core::result::Result<Action, console_core_never::Never> {
    let Ok(snapshot) = self.catalog.snapshot();
    Ok(
      snapshot
        .and_then(|catalog| {
          let Ok(catalog_row) = catalog.row(&self.matches, row);

          catalog_row
        })
        .map_or(Action::Handled, |record| {
          Action::Open(Target::File(record.id.clone()))
        }),
    )
  }

  #[must_use]
  pub(crate) fn count(&self) -> core::result::Result<u64, console_core_never::Never> {
    let Ok(snapshot) = self.catalog.snapshot();
    Ok(
      snapshot.map_or(0, |catalog| match catalog.count(&self.matches) {
        ::core::result::Result::Ok(count) => count,
      }),
    )
  }

  #[must_use]
  fn page_rows(&self) -> core::result::Result<i64, console_core_never::Never> {
    Ok(match self.layout {
      Some(layout) => {
        let Ok(rows) = layout.visible_rows();
        i64::from(rows)
      }
      None => 1,
    })
  }

  fn move_rows(&mut self, step: i64) -> core::result::Result<Action, console_core_never::Never> {
    match self.focus {
      Focus::Rows => {
        let Ok(count) = self.count();
        self.selected = self
          .selected
          .within_limits_add_signed(step)
          .min(count.within_limits_subtract(1));
      }
      Focus::Search | Focus::Folder | Focus::Refresh => {
        self.focus = Focus::Rows;
        self.selected = self.first;
      }
    }

    let Ok(()) = self.reveal();
    Ok(Action::Handled)
  }

  fn reveal(&mut self) -> core::result::Result<(), console_core_never::Never> {
    let Ok(rows) = self.page_rows();
    let Ok(count) = self.count();
    let page = rows.unsigned_abs().max(1);
    let first_visible = self
      .selected
      .within_limits_add(1)
      .within_limits_subtract(page);
    self.first = self.first.min(self.selected).max(first_visible);
    self.first = self.first.min(count.within_limits_subtract(page));
    Ok(())
  }

  pub(crate) fn scroll(
    &mut self,
    console_panel_user_interface::scrolling::LogicalPixels(by): console_panel_user_interface::scrolling::LogicalPixels,
  ) -> core::result::Result<(), console_core_never::Never> {
    self.menu = None;
    let Ok(steps) = toward_zero_u32((by.abs() / f64::from(ROW_HEIGHT)).ceil());
    let step = u64::from(steps);
    let Ok(count) = self.count();
    let Ok(page) = self.page_rows();
    let maximum = count.within_limits_subtract(page.unsigned_abs().max(1));
    self.first = match by.partial_cmp(&0.0) {
      Some(std::cmp::Ordering::Greater) => self.first.within_limits_add(step),
      Some(std::cmp::Ordering::Less) | Some(std::cmp::Ordering::Equal) | None => {
        self.first.within_limits_subtract(step)
      }
    }
    .min(maximum);
    let last = self
      .first
      .within_limits_add(page.unsigned_abs().within_limits_subtract(1));
    self.selected = self.selected.clamp(self.first, last);
    let Ok(()) = self.invalidate();
    Ok(())
  }

  pub(crate) fn paint(
    &mut self,
    pixels: &mut [u8],
    frame: Frame,
    palette: &Wearing,
    font: &Font,
  ) -> Result<(), painting::Cannot> {
    let Ok(width) = console_core_number_conversion::fitted::<_, i32>(frame.points.width);
    let Ok(height) = console_core_number_conversion::fitted::<_, i32>(frame.points.height);
    let Ok(layout) = Layout::new(Size { width, height });
    self.layout = Some(layout);
    let Ok(()) = self.reveal();

    let Ok(backdrop) = panel(
      Rectangle {
        origin: Point { x: 0, y: 0 },
        size: Size { width, height },
      },
      0,
      palette.ground,
      Edge::None,
    );
    let mut shapes = vec![backdrop];
    let title_font = Font {
      family: font.family.clone(),
      height: 22,
    };
    let Ok(()) = label_at(
      &mut shapes,
      layout.title,
      "Downloads",
      (&title_font, palette.text),
      Alignment::Start,
    );
    let style = crate::settings::Style { palette, font };
    let Ok(()) = self.paint_controls(&mut shapes, layout, style);
    let Ok(()) = self.paint_search(&mut shapes, layout.search, palette, font);
    let Ok(()) = self.paint_rows(&mut shapes, layout, palette, font);
    let Ok(()) = self.paint_menu(&mut shapes, layout, palette, font);

    painting::onto(pixels, frame, &shapes)?;

    match self.window {
      Window::Hidden => {}
      Window::Visible(_) => self.window = Window::Visible(Drawing::Current),
    }

    Ok(())
  }

  fn paint_controls(
    &self,
    shapes: &mut Vec<Shape>,
    layout: Layout,
    crate::settings::Style { palette, font }: crate::settings::Style<'_>,
  ) -> Result<(), Never> {
    for (area, name, focus) in [
      (layout.folder, "Open folder", Focus::Folder),
      (layout.refresh, "Refresh", Focus::Refresh),
    ] {
      let Ok(border) = edge(Highlight::from(self.focus == focus), palette);
      let Ok(background) = panel(area, 6, palette.fill, border);
      shapes.push(background);
      let Ok(()) = label_at(shapes, area, name, (font, palette.text), Alignment::Center);
    }

    Ok(())
  }

  fn search_selection(&self) -> Result<(SelectionPaint, CaretPaint), Never> {
    let focused = self.focus == Focus::Search;
    let Ok(query) = self.search.text();
    let Ok(selected) = self.search.selection();
    Ok((
      SelectionPaint::from(focused && selected.is_some() && !query.is_empty()),
      CaretPaint::from(focused && selected.is_none()),
    ))
  }

  fn paint_search(
    &self,
    shapes: &mut Vec<Shape>,
    area: Rectangle<i32>,
    palette: &Wearing,
    font: &Font,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let focused = self.focus == Focus::Search;
      let Ok(field) = panel(area, 8, palette.night, {
        let Ok(explicit_value) = edge(Highlight::from(focused), palette);
        explicit_value
      });
      shapes.push(field);
      let Ok(query) = self.search.text();
      let Ok((selection_paint, caret_paint)) = self.search_selection();
      let Ok(before) = self.search.before_caret();
      let Ok(measured_prefix) = measured(before, font);
      let Ok(caret) = console_core_number_conversion::fitted::<_, i32>(measured_prefix.width);
      let text_width = area.size.width.within_limits_subtract(18).max(1);
      let x = area.origin.x.within_limits_add(9);
      let overflow = caret
        .within_limits_subtract(text_width.within_limits_subtract(1))
        .max(0);
      let Ok((label, ink)) = search_label(query, palette);
      let Ok(metrics) = measured(label, font);
      let Ok(line_height) = console_core_number_conversion::fitted::<_, i32>(metrics.height);
      let y = area.origin.y.within_limits_add(
        area
          .size
          .height
          .within_limits_subtract(line_height)
          .div_euclid(2),
      );
      shapes.push(Shape::Clip(Clip::To {
        at: Point {
          x,
          y: area.origin.y,
        },
        size: Size {
          width: text_width.unsigned_abs(),
          height: area.size.height.unsigned_abs(),
        },
      }));

      match selection_paint {
        SelectionPaint::Highlight => {
          let Ok(selection) = panel(
            Rectangle {
              origin: Point { x, y },
              size: Size {
                width: caret.min(text_width),
                height: line_height,
              },
            },
            0,
            palette.fill,
            Edge::None,
          );
          shapes.push(selection);
        }
        SelectionPaint::Plain => {}
      }

      let Ok(line) = words(
        label,
        font,
        Point {
          x: x.within_limits_subtract(overflow),
          y,
        },
        metrics.width.within_limits_add(4),
        ink,
      );
      shapes.push(line);

      match caret_paint {
        CaretPaint::Visible => {
          let at = x.within_limits_add(caret.within_limits_subtract(overflow));
          shapes.push(Shape::Line(Line {
            from: Point { x: at, y },
            to: Point {
              x: at,
              y: y.within_limits_add(line_height),
            },
            width: 1,
            color: palette.pink,
          }));
        }
        CaretPaint::Hidden => {}
      }

      shapes.push(Shape::Clip(Clip::Lifted));
    };

    Ok(())
  }

  fn paint_catalog_status(
    &self,
    shapes: &mut Vec<Shape>,
    area: Rectangle<i32>,
    palette: &Wearing,
    font: &Font,
  ) -> Result<(), Never> {
    let Ok(count) = self.count();
    let Ok(query) = self.search.text();
    let status = match &self.catalog {
      CatalogState::Failed { error: message, .. } => String::from(*message),
      CatalogState::Reading(_) => String::from("Indexing downloads…"),
      CatalogState::Empty | CatalogState::Ready(_) => {
        let Ok(summary) = result_count(count, query);
        summary
      }
    };

    label_at(
      shapes,
      area,
      &status,
      (font, palette.soft),
      Alignment::Start,
    )
  }

  fn paint_rows(
    &mut self,
    shapes: &mut Vec<Shape>,
    layout: Layout,
    palette: &Wearing,
    font: &Font,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      self.drawn_rows.clear();
      let Ok(()) = self.paint_catalog_status(shapes, layout.status, palette, font);

      let catalog = {
        let Ok(optional_catalog) = self.catalog.snapshot();

        match optional_catalog {
          Some(matched_catalog) => matched_catalog,
          ::core::option::Option::None => return Ok(()),
        }
      };

      let subtitle = Font {
        family: font.family.clone(),
        height: 12,
      };
      let mut y = ROW_TOP;

      let Ok(visible_rows) = layout.visible_rows();
      let last = self.first.within_limits_add(u64::from(visible_rows));

      let selected_row = (self.focus == Focus::Rows).then_some(self.selected);

      for position in self.first..last {
        let record = {
          let Ok(optional_record) = catalog.row(&self.matches, position);

          match optional_record {
            Some(matched_record) => matched_record,
            ::core::option::Option::None => break,
          }
        };

        self.drawn_rows.push(record.id.clone());
        let focused = selected_row == Some(position);
        let Ok(row) = layout.row(y);
        let style = DownloadRow {
          palette,
          font,
          subtitle: &subtitle,
          highlight: Highlight::from(focused),
        };
        let Ok(()) = paint_download(shapes, row, record, style);
        y = y.within_limits_add(ROW_HEIGHT);
      }
    };

    Ok(())
  }

  fn paint_menu(
    &mut self,
    shapes: &mut Vec<Shape>,
    layout: Layout,
    palette: &Wearing,
    font: &Font,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let menu = match &mut self.menu {
        Some(matched_menu) => matched_menu,
        ::core::option::Option::None => return Ok(()),
      };

      let Ok((bounds, [reveal, trash])) = layout.menu(menu.anchor);
      menu.drawn = Some([reveal, trash]);
      let Ok(background) = panel(bounds, 7, palette.night, {
        let Ok(explicit_value) = edge(Highlight::Normal, palette);
        explicit_value
      });
      shapes.push(background);

      for (area, action, label, ink) in [
        (reveal, FileAction::Reveal, "Reveal in Folder", palette.text),
        (trash, FileAction::Trash, "Move to Trash", palette.coral),
      ] {
        match MenuRow::from(menu.focus == action) {
          MenuRow::Focused => {
            let Ok(selected) = panel(area, 5, palette.fill, {
              let Ok(explicit_value) = edge(Highlight::Focused, palette);
              explicit_value
            });
            shapes.push(selected);
          }
          MenuRow::Ready => {}
        }

        let Ok(()) = label_at(shapes, area, label, (font, ink), Alignment::Start);
      }
    };

    Ok(())
  }
}

#[derive(Clone, Copy)]
struct Layout {
  title: Rectangle<i32>,
  folder: Rectangle<i32>,
  refresh: Rectangle<i32>,
  search: Rectangle<i32>,
  status: Rectangle<i32>,
  rows: Rectangle<i32>,
}

impl Layout {
  #[must_use]
  fn new(size: Size<i32>) -> Result<Self, Never> {
    let Size { width, height } = size;
    let content = width.within_limits_subtract(24).clamp(1, 900);
    let left = width.within_limits_subtract(content).div_euclid(2);
    let refresh = content.div_euclid(4).min(88);
    let folder = content.div_euclid(3).min(110);
    let title = content
      .within_limits_subtract(folder)
      .within_limits_subtract(refresh)
      .within_limits_subtract(16)
      .max(1);
    let right = left.within_limits_add(content);

    Ok(Self {
      title: (Rectangle {
        origin: Point { x: left, y: 15 },
        size: Size {
          width: title,
          height: 34,
        },
      }),
      folder: (Rectangle {
        origin: Point {
          x: right
            .within_limits_subtract(refresh)
            .within_limits_subtract(8)
            .within_limits_subtract(folder),
          y: 15,
        },
        size: Size {
          width: folder,
          height: 34,
        },
      }),
      refresh: (Rectangle {
        origin: Point {
          x: right.within_limits_subtract(refresh),
          y: 15,
        },
        size: Size {
          width: refresh,
          height: 34,
        },
      }),
      search: (Rectangle {
        origin: Point { x: left, y: 58 },
        size: Size {
          width: content,
          height: 34,
        },
      }),
      status: (Rectangle {
        origin: Point { x: left, y: 93 },
        size: Size {
          width: content,
          height: 24,
        },
      }),
      rows: (Rectangle {
        origin: Point {
          x: left,
          y: ROW_TOP,
        },
        size: Size {
          width: content,
          height: height.within_limits_subtract(ROW_TOP).max(0),
        },
      }),
    })
  }

  #[must_use]
  fn visible_rows(self) -> core::result::Result<u32, console_core_never::Never> {
    console_core_number_conversion::fitted(self.rows.size.height.div_euclid(ROW_HEIGHT).max(0))
  }

  #[must_use]
  fn row(self, y: i32) -> core::result::Result<Rectangle<i32>, console_core_never::Never> {
    Ok(Rectangle {
      origin: Point {
        x: self.rows.origin.x,
        y,
      },
      size: Size {
        width: self.rows.size.width,
        height: ROW_HEIGHT.within_limits_subtract(4),
      },
    })
  }

  #[must_use]
  fn menu(
    self,
    anchor: i32,
  ) -> core::result::Result<(Rectangle<i32>, [Rectangle<i32>; 2]), console_core_never::Never> {
    let height = 76;
    let width = self.rows.size.width.min(188);
    let max_top = self
      .rows
      .origin
      .y
      .within_limits_add(self.rows.size.height)
      .within_limits_subtract(height)
      .max(0);
    let top = anchor.within_limits_add(ROW_HEIGHT).min(max_top);
    let x = self
      .rows
      .origin
      .x
      .within_limits_add(self.rows.size.width.within_limits_subtract(width));
    let action = |y| Rectangle {
      origin: Point {
        x: x.within_limits_add(4),
        y,
      },
      size: Size {
        width: width.within_limits_subtract(8),
        height: 32,
      },
    };

    Ok((
      (Rectangle {
        origin: Point { x, y: top },
        size: Size { width, height },
      }),
      [
        action(top.within_limits_add(4)),
        action(top.within_limits_add(40)),
      ],
    ))
  }
}

#[must_use]
fn actions_button(
  row: Rectangle<i32>,
) -> core::result::Result<Rectangle<i32>, console_core_never::Never> {
  let width = row.size.width.within_limits_subtract(16).clamp(0, 38);
  let left = row.origin.x.within_limits_add(
    row
      .size
      .width
      .within_limits_subtract(width)
      .within_limits_subtract(8),
  );

  Ok(Rectangle {
    origin: Point {
      x: left,
      y: row.origin.y.within_limits_add(10),
    },
    size: Size { width, height: 32 },
  })
}

struct DownloadRow<'a> {
  palette: &'a Wearing,
  font: &'a Font,
  subtitle: &'a Font,
  highlight: Highlight,
}

fn download_summary(record: &Record) -> Result<String, Never> {
  let Ok(id_text) = record.id.as_str();
  let short_id = match id_text.split_once('-') {
    Some((prefix, _suffix)) => prefix,
    None => id_text,
  };
  let summary = [
    record.site.as_deref(),
    record.date.as_deref(),
    Some(short_id),
  ]
  .into_iter()
  .flatten()
  .collect::<Vec<_>>()
  .join(", ");
  Ok(summary)
}

fn paint_download(
  shapes: &mut Vec<Shape>,
  row: Rectangle<i32>,
  record: &Record,
  style: DownloadRow<'_>,
) -> Result<(), Never> {
  let DownloadRow {
    palette,
    font,
    subtitle,
    highlight,
  } = style;
  let Point { x, y } = row.origin;
  let Ok(actions) = actions_button(row);
  let label_width = actions
    .origin
    .x
    .within_limits_subtract(x)
    .within_limits_subtract(12);
  let Ok(background) = panel(row, 7, palette.panel, {
    let Ok(explicit_value) = edge(highlight, palette);
    explicit_value
  });
  shapes.push(background);
  let Ok(action_background) = panel(actions, 5, palette.fill, Edge::None);
  shapes.push(action_background);
  let Ok(()) = label_at(
    shapes,
    actions,
    "⋯",
    (font, palette.text),
    Alignment::Center,
  );
  let Ok(()) = label_at(
    shapes,
    Rectangle {
      origin: Point {
        x: x.within_limits_add(6),
        y,
      },
      size: Size {
        width: label_width,
        height: 29,
      },
    },
    &record.label,
    (font, palette.text),
    Alignment::Start,
  );
  let Ok(summary) = download_summary(record);
  let Ok(()) = label_at(
    shapes,
    Rectangle {
      origin: Point {
        x: x.within_limits_add(6),
        y: y.within_limits_add(27),
      },
      size: Size {
        width: label_width,
        height: 20,
      },
    },
    &summary,
    (subtitle, palette.soft),
    Alignment::Start,
  );

  Ok(())
}

#[derive(Clone, Copy)]
enum Highlight {
  Focused,
  Normal,
}

impl From<bool> for Highlight {
  fn from(focused: bool) -> Self {
    match focused {
      true => Self::Focused,
      false => Self::Normal,
    }
  }
}

#[must_use]
fn edge(
  highlight: Highlight,
  palette: &Wearing,
) -> core::result::Result<Edge, console_core_never::Never> {
  Ok(Edge::Of {
    wide: 1,
    color: match highlight {
      Highlight::Focused => palette.pink,
      Highlight::Normal => palette.edge,
    },
  })
}

enum SearchInput {
  Full,
  Accepting,
}

impl From<bool> for SearchInput {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Full,
      false => Self::Accepting,
    }
  }
}

enum RowHit {
  Inside,
  Outside,
}

impl From<bool> for RowHit {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Inside,
      false => Self::Outside,
    }
  }
}

enum RowPart {
  Actions,
  File,
}

impl From<bool> for RowPart {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Actions,
      false => Self::File,
    }
  }
}

fn search_label<'a>(
  query: &'a str,
  palette: &Wearing,
) -> Result<(&'a str, console_core_color::Oklch), Never> {
  Ok(match query {
    "" => ("Search by name, site, date, or ID", palette.soft),
    label => (label, palette.text),
  })
}

fn result_count(count: u64, query: &str) -> Result<String, Never> {
  Ok(match (count, query.trim().is_empty()) {
    (0, true) => String::from("No downloads yet"),
    (0, false) => String::from("No matching downloads"),
    (1, _) => String::from("1 download"),
    (_, _) => format!("{count} downloads"),
  })
}

enum SelectionPaint {
  Highlight,
  Plain,
}

impl From<bool> for SelectionPaint {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Highlight,
      false => Self::Plain,
    }
  }
}

enum CaretPaint {
  Visible,
  Hidden,
}

impl From<bool> for CaretPaint {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Visible,
      false => Self::Hidden,
    }
  }
}

enum MenuRow {
  Focused,
  Ready,
}

impl From<bool> for MenuRow {
  fn from(value: bool) -> Self {
    match value {
      true => Self::Focused,
      false => Self::Ready,
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_download_search_menu_targets_only_the_search_box() {
    let mut view = View::default();
    let Ok(()) = view.open();
    let Ok(layout) = Layout::new(Size {
      width: 900,
      height: 600,
    });
    view.layout = Some(layout);
    assert_eq!(view.context_search(layout.folder.origin), Ok(None));
    assert_eq!(view.context_search(layout.search.origin), Ok(Some(())));
    let Ok(()) = view.paste("report");
    let Ok(_) = view.key(Keysym::a, CONTROL);
    assert_eq!(
      view.menu_action(menu::Effect::Cut),
      Ok(toolbar::Action::Edit(toolbar::Edit::Copy(
        "report".to_owned()
      )))
    );
    assert_eq!(view.search.text(), Ok(""));
    let Ok(_) = view.menu_action(menu::Effect::Edit(menu::Edit::Undo));
    assert_eq!(view.search.text(), Ok("report"));
    let Ok(()) = view.paste(&"é".repeat(200));
    assert_eq!(view.search.text().map(str::len), Ok(256));
  }

  #[test]
  fn escape_leaves_the_download_search_before_dismissing_the_view() {
    let mut view = View::default();
    let Ok(()) = view.open();
    let Ok(query) = TextField::holding("report");
    view.search = query;

    assert!(matches!(view.key(Keysym::Escape, 0), Ok(Action::Handled)));
    assert_eq!(view.search.text(), Ok("report"));
    assert!(matches!(view.key(Keysym::Escape, 0), Ok(Action::Dismiss)));
  }
}
