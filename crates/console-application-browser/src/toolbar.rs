//! The controls above the page share placement for painting, tapping and
//! directional navigation. The engine occupies the space below this row.

#![forbid(unsafe_code)]

use console_core_arithmetic::{
  WithinLimitsAdd, WithinLimitsDivide, WithinLimitsMultiply, WithinLimitsSubtract,
};
use console_core_color::{
  Oklch,
  palette::{self, Wearing},
};
use console_core_fonts::{Font, TextStyle, Weight};
use console_core_geometry::{Point, Rectangle, Size};
use console_core_highlight::{Actions, Heading, Press, Resolution, under};
use console_core_iteration::RejectSome;
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_core_web_engine::DownloadState;
use console_input_key_symbols::Keysym;
use console_input_text::{InputDeletion, TextField, Typed};
use console_panel_user_interface::field::menu;
use console_panel_user_interface::keys::{self, TabMotion};
use console_panel_user_interface::strip::{TabFace, Tabs};
use console_panel_user_interface::ui::painting::{self, Frame, Run};
use console_panel_user_interface::ui::shapes::{
  Edge, Line, Panel, Round, Shape, Text, hover_indicator,
};
use console_panel_user_interface::ui::surface::{
  Composition, Hover, InputContent, KeyPress, PhysicalKeyPress, PointerCursor, RepaintHover,
  Surrounding, TextInputChange, TextInputState,
};
use console_panel_user_interface::ui::{field, marks, strip, theme};

use crate::reader::{Mode, TextSize};
use crate::renderer::Renderer;
use crate::settings::{self, Alignment, Settings, label_at};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Control {
  Button(Button),
  Address,
  Close,
  Tab(TabButton),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Button {
  Arrow(Direction),
  Reload,
  Settings,
  Downloads,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TabButton {
  Select(u32),
  Step(Direction),
  New,
  Close,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HoverTarget {
  Chrome(Control, Rectangle<i32>),
  Settings(Rectangle<i32>),
}

const CONTROLS: [Control; 6] = [
  Control::Button(Button::Arrow(Direction::Previous)),
  Control::Button(Button::Arrow(Direction::Next)),
  Control::Button(Button::Reload),
  Control::Address,
  Control::Button(Button::Settings),
  Control::Close,
];
const ADDRESS: u32 = 3;
const CORNER_RADIUS: u32 = 5;
const TAB_TOP: i32 = strip::WINDOW_TOP;
const ADDRESS_TOP: i32 = strip::CONTENT_TOP;
const ADDRESS_HEIGHT: i32 = field::HEIGHT;
const BROWSER_MARGIN: i32 = strip::WINDOW_INSET;
pub(crate) const HEIGHT: u32 = (ADDRESS_TOP + ADDRESS_HEIGHT + 6).unsigned_abs();
pub(crate) const MAX_TABS: u64 = 6;
pub(crate) const CONTROL: u32 = 1;
pub(crate) const SHIFT: u32 = 2;
const ALT: u32 = 4;
pub(crate) const CONTROL_SHIFT: u32 = CONTROL | SHIFT;

pub(crate) fn modifiers(press: KeyPress) -> Result<u32, Never> {
  const XKB_SHIFT: u32 = 1;
  const XKB_ALT: u32 = 1 << 3;
  const XKB_SUPER: u32 = 1 << 6;
  let control = u32::from(press.modifiers & KeyPress::CONTROL != 0);
  let shift = (press.modifiers & XKB_SHIFT).wrapping_shl(1);
  let alt = (press.modifiers & XKB_ALT).wrapping_shr(1);
  let super_key = (press.modifiers & XKB_SUPER).wrapping_shr(3);

  Ok(control | shift | alt | super_key)
}

pub(crate) fn edit_press(key: Keysym, mods: u32) -> Result<KeyPress, Never> {
  let modifiers = u32::from(mods & CONTROL != 0).within_limits_multiply(KeyPress::CONTROL);

  KeyPress::with_modifiers(key, modifiers)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NewTab {
  Inherit,
  Private,
}

#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
pub(crate) enum Action {
  Pass,
  Handled,
  Window(WindowCommand),
  Page(Navigation),
  View(PageTool),
  Edit(Edit),
}

#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
pub(crate) enum WindowCommand {
  Close,
  CloseTab,
  NewTab(NewTab),
  SelectTab(u32),
  CycleTab(Direction),
}

#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
pub(crate) enum Navigation {
  History(Direction),
  Reload,
  Stop,
  Open(String),
  Switch(Renderer),
}

#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
pub(crate) enum PageTool {
  Downloads,
  Reader(Mode),
  PageView,
  ReaderText(TextSize),
  SettingsChanged,
}

#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
pub(crate) enum Edit {
  Compose,
  FocusPage,
  Copy(String),
  Paste,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Direction {
  Previous,
  Next,
}

#[derive(PartialEq, Eq)]
pub(crate) struct TabLabel {
  pub id: u32,
  pub title: String,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum PageLoad {
  #[default]
  Ready,
  Loading,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum ButtonAvailability {
  #[default]
  Disabled,
  Enabled,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ToolbarChange {
  Unchanged,
  Different,
}

impl Direction {
  fn step(self) -> Result<i32, Never> {
    Ok(match self {
      Self::Previous => -1,
      Self::Next => 1,
    })
  }
}

impl From<bool> for ToolbarChange {
  fn from(changed: bool) -> Self {
    match changed {
      true => Self::Different,
      false => Self::Unchanged,
    }
  }
}

enum FocusMark {
  Focused,
  Passive,
}

impl From<bool> for FocusMark {
  fn from(focused: bool) -> Self {
    match focused {
      true => Self::Focused,
      false => Self::Passive,
    }
  }
}

#[derive(Default, PartialEq, Eq)]
pub(crate) struct Status {
  pub(crate) loading: PageLoad,
  pub(crate) back: ButtonAvailability,
  pub(crate) forward: ButtonAvailability,
  pub(crate) renderer: Renderer,
  pub(crate) progress: u32,
  pub(crate) reader: Option<Mode>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Editing {
  Inactive,
  Draft,
  Selected,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum DownloadsPanel {
  Closed,
  Open,
}

pub(crate) struct TextPrompt<'a> {
  pub(crate) placeholder: &'static str,
  pub(crate) value: &'a str,
}

pub(crate) enum EntryMode {
  Address,
  Prompt,
}

pub struct Toolbar {
  palette: Wearing,
  font: Font,
  renderers: Vec<Renderer>,
  address: TextField,
  pub(crate) edit_menu: menu::Menu,
  preedit: Option<Composition>,
  layout: [Rectangle<i32>; CONTROLS.len()],
  tabs: Vec<TabLabel>,
  tab_controls: Vec<Control>,
  tab_layout: Vec<Rectangle<i32>>,
  active_tab: u32,
  download_status: Option<DownloadState>,
  download_tooltip: String,
  downloads_open: DownloadsPanel,
  status: Status,
  focus: Option<u32>,
  editing: Editing,
  prompt: Option<&'static str>,
  settings: Settings,
  pointer: Option<Point<i32>>,
  hover: Hover<HoverTarget>,
}

impl Toolbar {
  pub fn with_renderers(renderers: &[Renderer]) -> Result<Self, palette::PaletteError> {
    let wearing = theme::LocalPalette::run(theme::current())?;
    let Ok(toolbar) = Self::with_palette(renderers, wearing);

    Ok(toolbar)
  }

  #[must_use]
  pub(crate) fn with_palette(
    renderers: &[Renderer],
    wearing: Wearing,
  ) -> core::result::Result<Self, console_core_never::Never> {
    let Ok(font) = TextStyle::Footnote.font();
    let Ok(placement) = layout(Size {
      width: 1100,
      height: HEIGHT,
    });

    Ok(Self {
      palette: wearing,
      font,
      renderers: renderers.to_vec(),
      address: TextField::default(),
      edit_menu: menu::Menu::default(),
      preedit: None,
      layout: placement,
      tabs: Vec::new(),
      tab_controls: Vec::new(),
      tab_layout: Vec::new(),
      active_tab: 0,
      download_status: None,
      download_tooltip: "Downloads".to_owned(),
      downloads_open: DownloadsPanel::Closed,
      status: Status::default(),
      focus: None,
      editing: Editing::Inactive,
      prompt: None,
      settings: Settings::default(),
      pointer: None,
      hover: Hover::default(),
    })
  }

  pub(crate) fn tabs(
    &mut self,
    tabs: Vec<TabLabel>,
    active: u32,
  ) -> core::result::Result<ToolbarChange, console_core_never::Never> {
    match ToolbarChange::from(self.tabs != tabs || self.active_tab != active) {
      ToolbarChange::Unchanged => return Ok(ToolbarChange::Unchanged),
      ToolbarChange::Different => {}
    }

    self.tabs = tabs;
    self.active_tab = active;

    Ok(ToolbarChange::Different)
  }

  #[must_use]
  pub(crate) fn reader_colors(
    &self,
  ) -> core::result::Result<(Oklch, Oklch), console_core_never::Never> {
    Ok((self.palette.ground, self.palette.text))
  }

  pub(crate) fn refresh_palette(&mut self) -> Result<(), Never> {
    match theme::LocalPalette::run(theme::current()) {
      Ok(palette) => self.palette = palette,
      Err(fault) => console_core_logging::debug!("Keeping the previous browser palette: {fault}"),
    }

    Ok(())
  }

  pub fn status(&mut self, next: Status) -> Result<ToolbarChange, Never> {
    let status = Status {
      progress: next.progress.min(1000),
      ..next
    };
    let change = ToolbarChange::from(self.status != status);

    match change {
      ToolbarChange::Different => self.status = status,
      ToolbarChange::Unchanged => {}
    }

    Ok(change)
  }

  pub(crate) fn download_notice(
    &mut self,
    notice: Option<(DownloadState, &str)>,
  ) -> core::result::Result<ToolbarChange, console_core_never::Never> {
    let state = notice.map(|(state, _)| state);
    let Ok(label) = Self::notice_label(notice);
    let change =
      ToolbarChange::from(self.download_status != state || self.download_tooltip != label);
    self.download_status = state;
    self.download_tooltip = label;

    Ok(change)
  }

  fn notice_label(notice: Option<(DownloadState, &str)>) -> Result<String, Never> {
    Ok(match notice {
      Some((DownloadState::Started, name)) => format!("Downloading {name}"),
      Some((DownloadState::Saved, name)) => format!("Saved {name}"),
      Some((DownloadState::Failed, "")) => "Downloads unavailable".to_owned(),
      Some((DownloadState::Failed, name)) => format!("Couldn’t save {name}"),
      None => "Downloads".to_owned(),
    })
  }

  pub(crate) fn downloads_open(&mut self, open: DownloadsPanel) -> Result<(), Never> {
    self.downloads_open = open;

    Ok(())
  }

  pub fn address(&mut self, address: &str) -> Result<ToolbarChange, Never> {
    let Ok(current) = self.address.text();
    let change = ToolbarChange::from(self.editing == Editing::Inactive && current != address);

    match change {
      ToolbarChange::Different => {
        let Ok(field) = TextField::holding(address);
        self.address = field;
      }
      ToolbarChange::Unchanged => {}
    }

    Ok(change)
  }

  pub fn blur(&mut self, committed: &str) -> Result<(), Never> {
    let Ok(()) = self.edit_menu.close();
    self.focus = None;
    self.editing = Editing::Inactive;
    self.preedit = None;
    self.prompt = None;
    let Ok(_) = self.address(committed);

    Ok(())
  }

  pub(crate) fn focus(&mut self) -> Result<(), Never> {
    self.focus.get_or_insert(ADDRESS);

    Ok(())
  }

  pub(crate) fn edit(&mut self) -> Result<(), Never> {
    self.focus = Some(ADDRESS);
    let Ok(press) = edit_press(Keysym::a, CONTROL);
    let Ok(_) = self.address.typed_press(press);
    self.editing = Editing::Selected;
    self.preedit = None;

    Ok(())
  }

  pub(crate) fn context_address(&mut self, at: Point<i32>) -> Result<Option<()>, Never> {
    let Ok(address) = self.at(Control::Address);
    let Ok(hit) = under(at, &[address]);

    match (hit, self.editing) {
      (None, _) => return Ok(None),
      (Some(_), Editing::Inactive) => {
        let Ok(()) = self.edit();
      }
      (Some(_), Editing::Draft | Editing::Selected) => {}
    }

    Ok(Some(()))
  }

  pub(crate) fn menu_place(&self) -> Result<Option<Point<i32>>, Never> {
    let Ok(address) = self.at(Control::Address);
    Ok((self.editing != Editing::Inactive).then_some(address.origin))
  }

  pub(crate) fn menu_action(&mut self, input: menu::Effect) -> Result<Action, Never> {
    let Ok((action, _)) = edit_command(&mut self.address, input);
    let Ok(selected) = self.address.selected_text();
    self.editing = selected.map_or(Editing::Draft, |_| Editing::Selected);
    self.preedit = None;
    Ok(action)
  }

  pub(crate) fn prompt(
    &mut self,
    TextPrompt { placeholder, value }: TextPrompt<'_>,
  ) -> Result<(), Never> {
    let Ok(field) = TextField::holding(value);
    self.address = field;
    self.prompt = Some(placeholder);
    self.edit()
  }

  #[must_use]
  pub(crate) fn entry_mode(&self) -> Result<EntryMode, Never> {
    Ok(
      self
        .prompt
        .as_ref()
        .map_or(EntryMode::Address, |_| EntryMode::Prompt),
    )
  }

  pub(crate) fn settings_visibility(&self) -> Result<settings::Visibility, Never> {
    self.settings.visibility()
  }

  pub(crate) fn dismiss_settings(&mut self) -> Result<(), Never> {
    let Ok(_closed) = self.settings.close();

    Ok(())
  }

  #[must_use]
  pub(crate) fn style(
    &self,
  ) -> core::result::Result<(&Wearing, &Font), console_core_never::Never> {
    Ok((&self.palette, &self.font))
  }

  pub fn hover(
    &mut self,
    point: Option<Point<i32>>,
  ) -> core::result::Result<ToolbarChange, console_core_never::Never> {
    self.pointer = point;
    let Ok(target) = self.hover_target();
    let Ok(feedback) = self.hover.observe(target);

    Ok(match feedback {
      Some(RepaintHover) => ToolbarChange::Different,
      None => ToolbarChange::Unchanged,
    })
  }

  fn hover_target(&self) -> Result<Option<HoverTarget>, Never> {
    let point = match self.pointer {
      Some(point) => point,
      None => return Ok(None),
    };
    let Ok(settings) = self.settings.visibility();

    match settings {
      settings::Visibility::Visible => {
        let Ok(area) = self.settings.hover_area(point);

        return Ok(area.map(HoverTarget::Settings));
      }
      settings::Visibility::Hidden => {}
    }

    self.chrome_target(point)
  }

  fn chrome_target(&self, point: Point<i32>) -> Result<Option<HoverTarget>, Never> {
    let Ok(tab) = under(point, &self.tab_layout);
    let (targets, index) = match tab {
      Some(index) => (self.tab_controls.as_slice(), Some(index)),
      None => {
        let Ok(index) = under(point, &self.layout);

        (CONTROLS.as_slice(), index)
      }
    };
    Ok(index.and_then(|number| {
      let Ok(position) = console_core_number_conversion::index(number);
      let control = targets.get(position).copied()?;
      let Ok(availability) = self.availability(control);
      let Ok(area) = self.at(control);
      (availability == ButtonAvailability::Enabled).then_some(HoverTarget::Chrome(control, area))
    }))
  }

  pub(crate) fn pointer_cursor(&self) -> Result<PointerCursor, Never> {
    let Ok(target) = self.hover_target();

    Ok(match target {
      Some(HoverTarget::Chrome(Control::Address, _)) => PointerCursor::Text,
      Some(HoverTarget::Chrome(_, _) | HoverTarget::Settings(_)) => PointerCursor::Hand,
      None => PointerCursor::Default,
    })
  }

  pub fn paint_settings(&mut self, pixels: &mut [u8], frame: Frame) -> Result<(), Never> {
    match self.edit_menu.is_open() {
      Ok(Some(())) => return self.paint_edit_menu(pixels, frame),
      Ok(None) => {}
    }

    match self.settings.paint(
      pixels,
      frame,
      settings::Style {
        palette: &self.palette,
        font: &self.font,
      },
      settings::MenuState {
        status: &self.status,
        renderers: &self.renderers,
        pointer: self.pointer,
      },
    ) {
      Ok(()) => {}
      Err(fault) => console_core_logging::error!("could not paint browser settings: {fault}"),
    }

    Ok(())
  }

  fn paint_edit_menu(&self, pixels: &mut [u8], frame: Frame) -> Result<(), Never> {
    let mut shapes = Vec::new();
    let Ok(()) = self.edit_menu.paint(&mut shapes, &self.palette);

    match painting::over(pixels, frame, &shapes) {
      Ok(()) => {}
      Err(fault) => console_core_logging::error!("could not paint edit menu: {fault}"),
    }

    Ok(())
  }

  fn at(&self, control: Control) -> Result<Rectangle<i32>, Never> {
    let found = CONTROLS
      .iter()
      .zip(&self.layout)
      .chain(self.tab_controls.iter().zip(&self.tab_layout))
      .find_map(|(target, frame)| (*target == control).then_some(*frame));

    match found {
      Some(frame) => Ok(frame),
      None => tab_button(TabPlacement { x: 0, width: 0 }),
    }
  }

  fn availability(&self, control: Control) -> Result<ButtonAvailability, Never> {
    Ok(match control {
      Control::Button(Button::Arrow(Direction::Previous)) => self.status.back,
      Control::Button(Button::Arrow(Direction::Next)) => self.status.forward,
      Control::Button(Button::Reload | Button::Settings | Button::Downloads)
      | Control::Address
      | Control::Close
      | Control::Tab(_) => ButtonAvailability::Enabled,
    })
  }

  fn activate(&mut self, control: Control) -> Result<Action, Never> {
    match control {
      Control::Button(button) => self.button_action(button),
      Control::Address => self.address_action(),
      Control::Close => Ok(Action::Window(WindowCommand::Close)),
      Control::Tab(button) => self.tab_action(button),
    }
  }

  fn button_action(&mut self, button: Button) -> Result<Action, Never> {
    let Ok(availability) = self.availability(Control::Button(button));

    Ok(match (button, availability) {
      (Button::Arrow(_), ButtonAvailability::Disabled) => Action::Handled,
      (Button::Arrow(direction), ButtonAvailability::Enabled) => {
        Action::Page(Navigation::History(direction))
      }
      (Button::Reload, _) => {
        let Ok(navigation) = Self::reload_action(self.status.loading);
        Action::Page(navigation)
      }
      (Button::Settings, _) => {
        let Ok(()) = self.settings.open();
        Action::View(PageTool::SettingsChanged)
      }
      (Button::Downloads, _) => Action::View(PageTool::Downloads),
    })
  }

  fn reload_action(loading: PageLoad) -> Result<Navigation, Never> {
    Ok(match loading {
      PageLoad::Loading => Navigation::Stop,
      PageLoad::Ready => Navigation::Reload,
    })
  }

  fn tab_action(&self, button: TabButton) -> Result<Action, Never> {
    match button {
      TabButton::Select(id) => Ok(Action::Window(WindowCommand::SelectTab(id))),
      TabButton::Step(direction) => self.step_tab(direction),
      TabButton::New => self.new_tab(),
      TabButton::Close => Ok(Action::Window(WindowCommand::CloseTab)),
    }
  }

  fn new_tab(&self) -> Result<Action, Never> {
    let Ok(count) = self.tab_count();

    Ok(match count.cmp(&MAX_TABS) {
      std::cmp::Ordering::Less => Action::Window(WindowCommand::NewTab(NewTab::Inherit)),
      std::cmp::Ordering::Equal | std::cmp::Ordering::Greater => Action::Handled,
    })
  }

  fn address_action(&mut self) -> Result<Action, Never> {
    Ok(match self.editing {
      Editing::Draft | Editing::Selected => {
        let Ok(address) = self.address.text();
        Action::Page(Navigation::Open(address.to_owned()))
      }
      Editing::Inactive => {
        let Ok(()) = self.edit();
        Action::Handled
      }
    })
  }

  pub fn tap(&mut self, at: Point<i32>, committed: &str) -> Result<Action, Never> {
    match self.settings.visibility() {
      Ok(settings::Visibility::Visible) => {
        let Ok(tap) = self.settings.tap(at, &self.status);

        return Ok(tap);
      }
      Ok(settings::Visibility::Hidden) => {}
    }

    self.tap_control(at, committed)
  }

  fn tap_control(&mut self, at: Point<i32>, committed: &str) -> Result<Action, Never> {
    let press = Press::Tap(at);
    let Ok(resolved) = self.resolve(press);
    let (target, action) = match resolved {
      Resolution::Activate { target, action } => (target, action),
      Resolution::Focus(_) | Resolution::Pass => return Ok(Action::Pass),
    };

    match AddressTap::from(action == Control::Address && self.editing != Editing::Inactive) {
      AddressTap::AlreadyEditing => return Ok(Action::Handled),
      AddressTap::Handle => {}
    }

    let Ok(()) = self.blur(committed);
    self.focus = Some(target);
    self.activate(action)
  }

  fn resolve(&self, press: Press) -> Result<Resolution<Control>, Never> {
    let mut frames = self.layout.to_vec();
    frames.extend_from_slice(&self.tab_layout);
    let mut controls = CONTROLS.to_vec();
    controls.extend_from_slice(&self.tab_controls);

    match Actions::new(&frames, &controls) {
      Ok(actions) => actions.resolve(press, self.focus),
      Err(fault) => {
        console_core_logging::error!(
          "browser toolbar layout has no matching controls: {fault:?}"
        );

        Ok(Resolution::Pass)
      }
    }
  }

  pub(crate) fn text_input_state(&self) -> Result<Option<TextInputState>, Never> {
    match self.editing {
      Editing::Inactive => return Ok(None),
      Editing::Draft | Editing::Selected => {}
    }

    let Ok((before, after)) = self.address_parts();
    let Ok(cursor) = fitted::<_, u32>(before.len());
    let Ok(draft) = field::Draft::new(field::TextParts { before, after }, self.preedit.as_ref());
    let Ok(input) = self.address_field(field::Content::Value(&draft.text), draft.editing);
    let Ok(caret) = input.caret();
    Ok(Some(TextInputState {
      content: InputContent::Plain(Some(Surrounding {
        text: format!("{before}{after}"),
        cursor,
      })),
      cursor: caret,
      identity: self.prompt.as_ref().map_or(1, |_| 2),
    }))
  }

  pub(crate) fn text_input(&mut self, change: TextInputChange) -> Result<(), Never> {
    let committed = change.commit.as_deref().map_or("", core::convert::identity);

    match (self.editing, committed) {
      (Editing::Inactive, _) => return Ok(()),
      (Editing::Selected, "") => {
        self.preedit = change.preedit;
        return Ok(());
      }
      (Editing::Draft, _) => {}
      (Editing::Selected, _) => {
        self.editing = Editing::Draft;
      }
    }

    self.preedit = change.preedit;
    let Ok(_) = self.address.apply_input(
      InputDeletion {
        before: change.delete_before,
        after: change.delete_after,
      },
      committed,
    );
    Ok(())
  }

  fn address_parts(&self) -> Result<(&str, &str), Never> {
    match self.editing {
      Editing::Selected => Ok(("", "")),
      Editing::Draft | Editing::Inactive => {
        let Ok(text) = self.address.text();
        let Ok(before) = self.address.before_caret();
        let after = match text.get(before.len()..) {
          Some(after) => after,
          None => "",
        };
        Ok((before, after))
      }
    }
  }

  pub fn text(&mut self, text: &str) -> Result<(), Never> {
    match self.editing {
      Editing::Inactive => return Ok(()),
      Editing::Draft | Editing::Selected => {}
    }

    self.preedit = None;
    let Ok(changed) = self.address.paste(text);

    match changed {
      Typed::Edited => self.editing = Editing::Draft,
      Typed::Moved | Typed::None => {}
    }

    Ok(())
  }

  pub(crate) fn tab_shortcut(&self, press: PhysicalKeyPress) -> Result<Option<Action>, Never> {
    let Ok(settings) = self.settings.visibility();
    let Ok(motion) = keys::tab_shortcut(press);

    Ok(match (self.focus, self.editing, settings, motion) {
      (Some(_), Editing::Inactive, settings::Visibility::Hidden, Some(TabMotion::Next)) => {
        Some(Action::Window(WindowCommand::CycleTab(Direction::Next)))
      }
      (
        Some(_),
        Editing::Inactive,
        settings::Visibility::Hidden,
        Some(TabMotion::Previous(_)),
      ) => Some(Action::Window(WindowCommand::CycleTab(Direction::Previous))),
      _ => None,
    })
  }

  pub fn key(&mut self, key: Keysym, mods: u32, committed: &str) -> Result<Action, Never> {
    let Ok(settings) = self.settings.visibility();

    match (mods, key, settings) {
      (CONTROL, Keysym::j, _) => Ok(Action::View(PageTool::Downloads)),
      (CONTROL_SHIFT, Keysym::p | Keysym::P, _) => {
        let Ok(()) = self.dismiss_settings();
        Ok(Action::Window(WindowCommand::NewTab(NewTab::Private)))
      }
      (_, _, settings::Visibility::Visible) => self.settings.key(key, mods, &self.status),
      (_, _, settings::Visibility::Hidden) => self.shortcut(key, mods, committed),
    }
  }

  fn shortcut(&mut self, key: Keysym, mods: u32, committed: &str) -> Result<Action, Never> {
    match (mods, key) {
      (0, Keysym::F6 | Keysym::F18 | Keysym::XF86Launch9) => self.toggle_focus(committed),
      (CONTROL, Keysym::l) => {
        let Ok(()) = self.edit();
        Ok(Action::Handled)
      }
      (ALT, Keysym::Left) => Ok(Action::Page(Navigation::History(Direction::Previous))),
      (ALT, Keysym::Right) => Ok(Action::Page(Navigation::History(Direction::Next))),
      _ => self.tab_key(key, mods, committed),
    }
  }

  fn tab_key(&mut self, key: Keysym, mods: u32, committed: &str) -> Result<Action, Never> {
    match (mods, key) {
      (CONTROL, Keysym::w) => Ok(Action::Window(WindowCommand::CloseTab)),
      (CONTROL, Keysym::t) => self.new_tab(),
      (CONTROL, Keysym::Tab) => Ok(Action::Window(WindowCommand::CycleTab(Direction::Next))),
      (CONTROL_SHIFT, Keysym::Tab | Keysym::ISO_Left_Tab) => {
        Ok(Action::Window(WindowCommand::CycleTab(Direction::Previous)))
      }
      _ => self.focused_key(key, mods, committed),
    }
  }

  fn toggle_focus(&mut self, committed: &str) -> Result<Action, Never> {
    Ok(match FocusMark::from(self.focus.is_some()) {
      FocusMark::Focused => {
        let Ok(()) = self.blur(committed);
        Action::Edit(Edit::FocusPage)
      }
      FocusMark::Passive => {
        let Ok(()) = self.focus();
        Action::Handled
      }
    })
  }

  fn focused_key(&mut self, key: Keysym, mods: u32, committed: &str) -> Result<Action, Never> {
    match (mods, self.focus, key) {
      (CONTROL, _, Keysym::r) => Ok(Action::Page(Navigation::Reload)),
      (_, None, _) => Ok(Action::Pass),
      (_, Some(_), Keysym::Escape) => self.toggle_focus(committed),
      (_, Some(_), Keysym::Return | Keysym::KP_Enter) => self.select(),
      (_, Some(_), _) => self.focus_navigation(key, mods, committed),
    }
  }

  fn focus_navigation(
    &mut self,
    key: Keysym,
    mods: u32,
    committed: &str,
  ) -> Result<Action, Never> {
    match (key, mods & SHIFT) {
      (Keysym::Page_Up, _) => self.step_tab(Direction::Previous),
      (Keysym::Page_Down, _) => self.step_tab(Direction::Next),
      (Keysym::ISO_Left_Tab, _) | (Keysym::Tab, SHIFT) => {
        self.move_focus(Heading::Previous, committed)
      }
      (Keysym::Tab, _) => self.move_focus(Heading::Next, committed),
      _ => self.field_key(key, mods, committed),
    }
  }

  fn field_key(&mut self, key: Keysym, mods: u32, committed: &str) -> Result<Action, Never> {
    let Ok(arrow) = settings::arrow(key);

    match (self.editing, key, arrow) {
      (Editing::Draft | Editing::Selected, _, _) => self.edit_key(key, mods),
      (Editing::Inactive, Keysym::space, _) => self.select(),
      (Editing::Inactive, _, Some(heading)) => self.move_focus(heading, committed),
      (Editing::Inactive, _, None) => Ok(Action::Handled),
    }
  }

  fn select(&mut self) -> Result<Action, Never> {
    let Ok(selected) = self.resolve(Press::Select);

    match selected {
      Resolution::Activate { action, .. } => self.activate(action),
      Resolution::Focus(_) | Resolution::Pass => Ok(Action::Pass),
    }
  }

  fn move_focus(&mut self, heading: Heading, committed: &str) -> Result<Action, Never> {
    let Ok(resolved) = self.resolve(Press::Toward(heading));

    Ok(match (resolved, heading) {
      (Resolution::Focus(next), _) => {
        let Ok(()) = self.blur(committed);
        self.focus = Some(next);
        Action::Handled
      }
      (
        Resolution::Activate { .. } | Resolution::Pass,
        Heading::Previous | Heading::Next | Heading::Down,
      ) => {
        let Ok(()) = self.blur(committed);

        Action::Edit(Edit::FocusPage)
      }
      _ => Action::Handled,
    })
  }

  fn edit_key(&mut self, key: Keysym, mods: u32) -> Result<Action, Never> {
    self.preedit = None;
    let Ok(press) = edit_press(key, mods);
    let Ok(shortcut) = menu::Effect::shortcut(press);

    match (mods, key, shortcut) {
      (CONTROL, _, Some(effect)) => self.menu_action(effect),
      (
        0 | SHIFT,
        Keysym::Left
        | Keysym::Right
        | Keysym::Home
        | Keysym::End
        | Keysym::BackSpace
        | Keysym::Delete,
        _,
      )
      | (CONTROL | CONTROL_SHIFT, Keysym::BackSpace, _) => {
        let Ok(_) = self.address.typed_press(press);
        self.editing = Editing::Draft;
        Ok(Action::Handled)
      }
      (0 | SHIFT, _, _) => Ok(Action::Edit(Edit::Compose)),
      _ => Ok(Action::Handled),
    }
  }

  pub fn paint(&mut self, pixels: &mut [u8], frame: Frame) -> Result<(), painting::Cannot> {
    let Ok(layout) = layout(frame.points);
    self.layout = layout;
    let Ok(width) = positive(frame.points.width);
    let Ok(height) = positive(frame.points.height);
    let bounds = Rectangle {
      origin: Point { x: 0, y: 0 },
      size: Size { width, height },
    };
    let Ok(ground) = theme::Surface::Window.color(&self.palette);
    let Ok(backdrop) = panel(bounds, 0, ground, Edge::None);
    let mut shapes = vec![backdrop];
    let Ok(()) = self.paint_button(&mut shapes, Button::Arrow(Direction::Previous));
    let Ok(()) = self.paint_button(&mut shapes, Button::Arrow(Direction::Next));
    let Ok(()) = self.paint_button(&mut shapes, Button::Reload);
    let Ok(close) = self.at(Control::Close);
    let close_state = match self.focus {
      Some(5) => strip::Control::Focused,
      Some(_) | None => strip::Control::Ready,
    };
    let Ok(()) =
      strip::paint_control(&mut shapes, close, marks::SHUT, close_state, &self.palette);
    let Ok(()) = self.paint_button(&mut shapes, Button::Settings);
    let Ok(()) = self.paint_tabs(&mut shapes, width);
    let Ok(()) = self.paint_address(&mut shapes);
    let Ok(()) = self.paint_hover(&mut shapes);
    let Ok(()) = self.paint_tooltip(&mut shapes, width);

    match (self.status.loading, self.status.progress) {
      (PageLoad::Loading, 1..) => {
        let progressed = frame
          .points
          .width
          .within_limits_multiply(self.status.progress)
          .wrapping_div(1000);
        let Ok(wide) = positive(progressed);

        {
          let Ok(shape) = panel(
            Rectangle {
              origin: Point {
                x: 0,
                y: height.within_limits_subtract(2),
              },
              size: Size {
                width: wide,
                height: 2,
              },
            },
            0,
            self.palette.pink,
            Edge::None,
          );
          shapes.push(shape);
        }
      }
      _ => {}
    }

    painting::onto(pixels, frame, &shapes)
  }

  fn focus_edge(&self, focused: FocusMark) -> Result<Edge, Never> {
    Ok(match focused {
      FocusMark::Focused => Edge::Of {
        wide: 1,
        color: self.palette.pink,
      },
      FocusMark::Passive => Edge::None,
    })
  }

  fn button_focus(&self, button: Button) -> Result<FocusMark, Never> {
    let focused = self.focus.and_then(|number| {
      let Ok(index) = console_core_number_conversion::index(number);
      CONTROLS
        .iter()
        .chain(&self.tab_controls)
        .nth(index)
        .copied()
    });
    let Ok(visibility) = self.settings.visibility();

    Ok(match (button, visibility, self.downloads_open) {
      (Button::Settings, settings::Visibility::Visible, _)
      | (Button::Downloads, _, DownloadsPanel::Open) => FocusMark::Focused,
      _ => FocusMark::from(focused == Some(Control::Button(button))),
    })
  }

  fn button_ink(&self, button: Button) -> Result<theme::Ink, Never> {
    let Ok(availability) = self.availability(Control::Button(button));
    Ok(match (button, self.download_status, availability) {
      (Button::Downloads, Some(DownloadState::Started | DownloadState::Saved), _) => {
        theme::Ink::Accent
      }
      (Button::Downloads, Some(DownloadState::Failed), _) => theme::Ink::Error,
      (_, _, ButtonAvailability::Enabled) => theme::Ink::Text,
      (_, _, ButtonAvailability::Disabled) => theme::Ink::Disabled,
    })
  }

  fn paint_button(&self, shapes: &mut Vec<Shape>, button: Button) -> Result<(), Never> {
    let Ok(place) = self.at(Control::Button(button));
    let Ok(focused) = self.button_focus(button);
    let Ok(highlight) = self.focus_edge(FocusMark::Focused);

    match focused {
      FocusMark::Focused => {
        let Ok(shape) = panel(place, CORNER_RADIUS, self.palette.fill, highlight);
        shapes.push(shape);
      }
      FocusMark::Passive => {}
    }

    let Ok(center) = place.center();
    self.paint_glyph(shapes, button, center)
  }

  fn paint_glyph(
    &self,
    shapes: &mut Vec<Shape>,
    button: Button,
    Point { x, y }: Point<i32>,
  ) -> Result<(), Never> {
    let Ok(ink) = self.button_ink(button);
    let Ok(color) = ink.color(&self.palette);
    let stroke = |(ax, ay), (bx, by)| {
      Shape::Line(Line {
        from: Point {
          x: x.within_limits_add(ax),
          y: y.within_limits_add(ay),
        },
        to: Point {
          x: x.within_limits_add(bx),
          y: y.within_limits_add(by),
        },
        width: 2,
        color,
      })
    };

    match (button, self.status.loading) {
      (Button::Arrow(arrow), _) => {
        let Ok(direction) = arrow.step();
        let tip = (6i32.within_limits_multiply(direction), 0);
        shapes.extend([
          stroke(((-6i32).within_limits_multiply(direction), 0), tip),
          stroke((direction, -5), tip),
          stroke((direction, 5), tip),
        ]);
      }
      (Button::Reload, PageLoad::Ready) => {
        let mut font = self.font.clone();
        font.height = 20;
        let Ok(size) = measured("↻", &font);
        let Ok(wide) = positive(size.width);
        let Ok(tall) = positive(size.height);

        {
          let Ok(shape) = words(
            "↻",
            &font,
            Point {
              x: x.within_limits_subtract(wide.wrapping_div(2)),
              y: y.within_limits_subtract(tall.wrapping_div(2)),
            },
            size.width.within_limits_add(2),
            color,
          );
          shapes.push(shape);
        }
      }
      (Button::Reload, PageLoad::Loading) => {
        shapes.extend([stroke((-5, -5), (5, 5)), stroke((-5, 5), (5, -5))]);
      }
      (Button::Settings, _) => {
        shapes.extend([-5, 0, 5].map(|row| stroke((-7, row), (7, row))));
      }
      (Button::Downloads, _) => {
        let tip = (0, 3);
        shapes.extend([
          stroke((0, -8), tip),
          stroke((-4, -1), tip),
          stroke((4, -1), tip),
          stroke((-7, 4), (-7, 8)),
          stroke((-7, 8), (7, 8)),
          stroke((7, 8), (7, 4)),
        ]);
      }
    }

    Ok(())
  }

  fn paint_tooltip(
    &self,
    shapes: &mut Vec<Shape>,
    width: i32,
  ) -> core::result::Result<(), console_core_never::Never> {
    {
      let Ok(target) = self.hover_target();
      let (button, label) = match target {
        Some(HoverTarget::Chrome(Control::Button(Button::Settings), area)) => (area, "Settings"),
        Some(HoverTarget::Chrome(Control::Button(Button::Downloads), area)) => {
          (area, self.download_tooltip.as_str())
        }
        Some(HoverTarget::Chrome(
          Control::Button(Button::Arrow(_) | Button::Reload)
          | Control::Address
          | Control::Close
          | Control::Tab(_),
          _,
        ))
        | Some(HoverTarget::Settings(_))
        | None => return Ok(()),
      };

      let Ok(measured) = measured(label, &self.font);
      let Ok(wide) = positive(measured.width.within_limits_add(20));
      let wide_2 = wide.clamp(84, 248).min(width.max(0));
      let Ok(center) = button.center();
      let x = center
        .x
        .within_limits_subtract(wide_2.wrapping_div(2))
        .clamp(0, width.within_limits_subtract(wide_2).max(0));
      let y = button.origin.y.within_limits_subtract(29);
      let frame = Rectangle {
        origin: Point { x, y },
        size: Size {
          width: wide_2,
          height: 25,
        },
      };
      let Ok(background) = panel(
        frame,
        CORNER_RADIUS,
        self.palette.night,
        Edge::Of {
          wide: 1,
          color: self.palette.edge,
        },
      );
      shapes.push(background);
      let Ok(()) = label_at(
        shapes,
        frame,
        label,
        (&self.font, self.palette.text),
        Alignment::Center,
      );
    };

    Ok(())
  }

  fn paint_hover(&self, shapes: &mut Vec<Shape>) -> Result<(), Never> {
    let Ok(target) = self.hover_target();

    match target {
      Some(HoverTarget::Chrome(_, area)) => {
        let Ok(size) = console_panel_user_interface::canvas::AreaLayout::pixel_size(area);
        let Ok(indicator) =
          hover_indicator(area.origin, size, (self.palette.pink, self.palette.night));
        shapes.extend(indicator);
      }
      Some(HoverTarget::Settings(_)) | None => {}
    }

    Ok(())
  }

  fn current_tab(&self) -> Result<Option<u32>, Never> {
    Ok(
      (0_u32..)
        .zip(&self.tabs)
        .find_map(|(position, tab)| (tab.id == self.active_tab).then_some(position)),
    )
  }

  fn step_tab(&self, direction: Direction) -> Result<Action, Never> {
    let Ok(active) = self.current_tab();
    let current = match active {
      Some(index) => index,
      None => return Ok(Action::Handled),
    };
    let Ok(many) = fitted::<_, u32>(self.tabs.len());
    let Ok(step) = direction.step();
    let Ok(next) = strip::along(many, strip::Stop::Tab(current), step);

    match next {
      strip::Stop::Tab(position) => self.select_tab(position),
      strip::Stop::Outside => Ok(Action::Handled),
    }
  }

  fn select_tab(&self, position: u32) -> Result<Action, Never> {
    let Ok(index) = console_core_number_conversion::index(position);
    let next = self.tabs.get(index).reject(|tab| tab.id == self.active_tab);

    Ok(next.map_or(Action::Handled, |tab| {
      Action::Window(WindowCommand::SelectTab(tab.id))
    }))
  }

  fn paint_tabs(&mut self, shapes: &mut Vec<Shape>, width: i32) -> Result<(), Never> {
    let focused = self.focus.and_then(|target| {
      let Ok(index) = console_core_number_conversion::index(target);
      index
        .checked_sub(CONTROLS.len())
        .and_then(|position| self.tab_controls.get(position))
        .copied()
    });
    self.tab_layout.clear();
    self.tab_controls.clear();
    let Ok(geometry) = tab_bar(width);
    let TabBar {
      right,
      next,
      start,
      size,
      available,
    } = geometry;
    let Ok(many) = fitted::<_, u32>(self.tabs.len());
    let Ok(current) = self.current_tab();
    let here = match current {
      Some(index) => index,
      None => 0,
    };
    let Ok(minimum) = fitted::<_, u32>(available.within_limits_divide(80).max(1));
    let window = Tabs {
      many,
      here,
      from: 0,
      fits: minimum,
    };
    let Ok(visible) = strip::visible_range(window);
    let Ok(count) = fitted::<_, i32>(visible.end.within_limits_subtract(visible.start).max(1));
    let column = available.within_limits_divide(count);
    let Ok(()) = self.tab_arrow(
      shapes,
      focused,
      (
        Control::Tab(TabButton::Step(Direction::Previous)),
        marks::BEFORE,
        BROWSER_MARGIN,
      ),
      size,
    );
    let Ok(()) = self.paint_tab_labels(
      shapes,
      focused,
      visible,
      TabPlacement {
        x: start,
        width: column,
      },
    );
    let Ok(()) = self.paint_tab_commands(
      shapes,
      focused,
      TabPlacement {
        x: next,
        width: size,
      },
      window,
    );

    let Ok(()) = self.place_downloads(right);
    let Ok(()) = self.retain_tab_focus(focused);
    self.paint_button(shapes, Button::Downloads)
  }

  fn place_downloads(&mut self, right: i32) -> Result<(), Never> {
    let downloads = Rectangle {
      origin: Point {
        x: right.within_limits_subtract(32),
        y: ADDRESS_TOP,
      },
      size: Size {
        width: 32,
        height: ADDRESS_HEIGHT,
      },
    };
    self.tab_controls.push(Control::Button(Button::Downloads));
    self.tab_layout.push(downloads);
    Ok(())
  }

  pub(crate) fn downloads_center(&self) -> Result<Point<i32>, Never> {
    let Ok(button) = self.at(Control::Button(Button::Downloads));
    button.center()
  }

  fn paint_tab_commands(
    &mut self,
    shapes: &mut Vec<Shape>,
    focused: Option<Control>,
    place: TabPlacement,
    tabs: Tabs,
  ) -> Result<(), Never> {
    let TabPlacement {
      x: next,
      width: size,
    } = place;
    let Ok(tab_count) = self.tab_count();

    for (control, label, x, allowed) in [
      (
        Control::Tab(TabButton::Step(Direction::Next)),
        marks::AFTER,
        next,
        tabs.here.within_limits_add(1) < tabs.many,
      ),
      (
        Control::Tab(TabButton::New),
        marks::MORE,
        next.within_limits_add(size),
        tab_count < MAX_TABS,
      ),
      (
        Control::Tab(TabButton::Close),
        marks::LESS,
        next.within_limits_add(size.within_limits_multiply(2)),
        tabs.many > 1,
      ),
    ] {
      let state = match (allowed, focused == Some(control)) {
        (true, true) => strip::Control::Focused,
        (true, false) => strip::Control::Ready,
        (false, _) => strip::Control::Unavailable,
      };
      let Ok(()) = self.tab_control(
        shapes,
        (control, label),
        TabPlacement { x, width: size },
        state,
      );
    }

    Ok(())
  }

  fn tab_arrow(
    &mut self,
    shapes: &mut Vec<Shape>,
    focused: Option<Control>,
    (control, label, x): (Control, &str, i32),
    width: i32,
  ) -> Result<(), Never> {
    let Ok(current) = self.current_tab();
    let state = match (current, focused == Some(control)) {
      (Some(1..), true) => strip::Control::Focused,
      (Some(1..), false) => strip::Control::Ready,
      (Some(0) | None, _) => strip::Control::Unavailable,
    };
    self.tab_control(shapes, (control, label), TabPlacement { x, width }, state)
  }

  fn tab_control(
    &mut self,
    shapes: &mut Vec<Shape>,
    (control, label): (Control, &str),
    place: TabPlacement,
    state: strip::Control,
  ) -> Result<(), Never> {
    let Ok(frame) = tab_button(place);
    let Ok(()) = strip::paint_control(shapes, frame, label, state, &self.palette);

    match state {
      strip::Control::Ready | strip::Control::Primary | strip::Control::Focused => {
        self.tab_controls.push(control);
        self.tab_layout.push(frame);
      }
      strip::Control::Unavailable | strip::Control::Loading => {}
    }

    Ok(())
  }

  fn tab_face(&self, tab: &TabLabel, focused: Option<Control>) -> Result<TabFace, Never> {
    let control = Control::Tab(TabButton::Select(tab.id));
    Ok(
      match (self.active_tab == tab.id, focused == Some(control)) {
        (true, _) => TabFace::Selected,
        (false, true) => TabFace::Focused,
        (false, false) => TabFace::Other,
      },
    )
  }

  fn paint_tab_labels(
    &mut self,
    shapes: &mut Vec<Shape>,
    focused: Option<Control>,
    visible: std::ops::Range<u32>,
    placement: TabPlacement,
  ) -> Result<(), Never> {
    for (column, position) in (0_i32..).zip(visible) {
      let Ok(index) = console_core_number_conversion::index(position);
      let tab = match self.tabs.get(index) {
        Some(tab) => tab,
        None => break,
      };
      let x = placement
        .x
        .within_limits_add(column.within_limits_multiply(placement.width));
      let Ok(frame) = tab_button(TabPlacement {
        x,
        width: placement.width,
      });
      let control = Control::Tab(TabButton::Select(tab.id));
      let Ok(state) = self.tab_face(tab, focused);
      let Ok(()) = strip::paint_tab(shapes, frame, &tab.title, state, &self.palette);
      self.tab_controls.push(control);
      self.tab_layout.push(frame);
    }

    Ok(())
  }

  fn retain_tab_focus(&mut self, focused: Option<Control>) -> Result<(), Never> {
    match focused {
      Some(control) => {
        let Ok(first) = fitted::<_, u32>(CONTROLS.len());
        let tabs = (first..).zip(&self.tab_controls);
        self.focus = tabs
          .clone()
          .find_map(|(id, target)| (*target == control).then_some(id))
          .or_else(|| {
            tabs
              .flat_map(|(id, target)| {
                (*target == Control::Tab(TabButton::Select(self.active_tab))).then_some(id)
              })
              .next()
          });
      }
      None => {}
    }

    Ok(())
  }

  fn tab_count(&self) -> Result<u64, Never> {
    console_core_number_conversion::fixed_index(self.tabs.len())
  }

  fn address_field<'a>(
    &self,
    content: field::Content<'a>,
    editing: field::Editing,
  ) -> Result<field::Field<'a>, Never> {
    let Ok(place) = self.at(Control::Address);
    Ok(field::Field {
      area: console_panel_user_interface::canvas::Area {
        origin: place.origin,
        size: place.size,
      },
      trailing: 0,
      shortcut: field::FocusShortcut::Location,
      content,
      editing,
    })
  }

  fn address_draft(&self) -> Result<Option<field::Draft>, Never> {
    Ok(match (self.editing, self.preedit.as_ref()) {
      (Editing::Draft, _) | (Editing::Selected, Some(_)) => {
        let Ok((before, after)) = self.address_parts();
        let Ok(draft) =
          field::Draft::new(field::TextParts { before, after }, self.preedit.as_ref());
        Some(draft)
      }
      (Editing::Selected, None) | (Editing::Inactive, _) => None,
    })
  }

  fn address_editing(&self) -> Result<field::Editing, Never> {
    Ok(match (self.editing, self.focus) {
      (Editing::Selected, _) => field::Editing::Selected,
      (_, Some(ADDRESS)) => field::Editing::Active {
        caret: None,
        preedit: None,
      },
      (_, Some(_) | None) => field::Editing::Inactive,
    })
  }

  fn paint_address(&self, shapes: &mut Vec<Shape>) -> Result<(), Never> {
    let Ok(stored) = self.address.text();
    let Ok(draft) = self.address_draft();
    let (shown, editing) = match draft {
      Some(field::Draft { ref text, editing }) => (text.as_str(), editing),
      None => {
        let Ok(mode) = self.address_editing();
        (stored, mode)
      }
    };
    let content = match (shown, self.prompt) {
      ("", Some(prompt)) => field::Content::Placeholder(prompt),
      ("", None) => field::Content::Placeholder("Address or search"),
      (written, _) => field::Content::Value(written),
    };
    let Ok(field) = self.address_field(content, editing);
    let Ok(_caret) = field.paint(shapes, &self.palette);
    Ok(())
  }
}

pub(crate) fn edit_command(
  field: &mut TextField,
  effect: menu::Effect,
) -> Result<(Action, Typed), Never> {
  use menu::Effect;

  Ok(match effect {
    Effect::Redraw => (Action::Handled, Typed::None),
    Effect::Paste => (Action::Edit(Edit::Paste), Typed::None),
    Effect::CopyAll => {
      let Ok(text) = field.text();
      return copy_text(text);
    }
    Effect::Copy | Effect::Cut => return copy_selection(field, effect),
    Effect::Edit(edit) => {
      let Ok(press) = edit.press();
      let Ok(typed) = field.typed_press(press);
      (Action::Handled, typed)
    }
  })
}

fn copy_text(text: &str) -> Result<(Action, Typed), Never> {
  Ok(match text {
    "" => (Action::Handled, Typed::None),
    _ => (Action::Edit(Edit::Copy(text.to_owned())), Typed::None),
  })
}

fn copy_selection(field: &mut TextField, effect: menu::Effect) -> Result<(Action, Typed), Never> {
  let Ok(selected) = field.selected_text();
  let text = match selected {
    Some(text) => text,
    None => return Ok((Action::Handled, Typed::None)),
  };
  let Ok((action, unchanged)) = copy_text(text);
  let Ok(typed) = match effect {
    menu::Effect::Cut => field.delete_selection(),
    menu::Effect::Copy
    | menu::Effect::CopyAll
    | menu::Effect::Paste
    | menu::Effect::Redraw
    | menu::Effect::Edit(_) => Ok(unchanged),
  };
  Ok((action, typed))
}

fn positive(value: u32) -> Result<i32, Never> {
  fitted(value)
}

struct TabBar {
  right: i32,
  next: i32,
  start: i32,
  size: i32,
  available: i32,
}

fn tab_bar(width: i32) -> Result<TabBar, Never> {
  let Ok(header) = strip::window_area(width);
  let Ok(close) = strip::close_area(header);
  let Ok(right) = console_panel_user_interface::ui::canvas::AreaLayout::right(header);
  let size = 34.min(
    width
      .within_limits_subtract(BROWSER_MARGIN.within_limits_multiply(2))
      .max(0)
      .within_limits_divide(7),
  );
  let next = close
    .origin
    .x
    .within_limits_subtract(size.within_limits_multiply(3))
    .within_limits_subtract(strip::GAP);
  let start = BROWSER_MARGIN
    .within_limits_add(size)
    .within_limits_add(strip::GAP);
  let available = next
    .within_limits_subtract(start)
    .within_limits_subtract(strip::GAP)
    .max(0);
  Ok(TabBar {
    right,
    next,
    start,
    size,
    available,
  })
}

struct TabPlacement {
  x: i32,
  width: i32,
}

fn tab_button(TabPlacement { x, width }: TabPlacement) -> Result<Rectangle<i32>, Never> {
  Ok(Rectangle {
    origin: Point { x, y: TAB_TOP },
    size: Size {
      width: width.max(0),
      height: strip::HEIGHT,
    },
  })
}

fn layout(size: Size<u32>) -> Result<[Rectangle<i32>; CONTROLS.len()], Never> {
  let Ok(width) = positive(size.width);

  let spacing: i32 = match width {
    ..490 => 32,
    _ => 40,
  };
  let button_width = spacing.within_limits_subtract(4);
  let right = width.within_limits_subtract(BROWSER_MARGIN);
  let address_left = BROWSER_MARGIN.within_limits_add(3i32.within_limits_multiply(spacing));
  let settings_left = right
    .within_limits_subtract(32)
    .within_limits_subtract(button_width)
    .within_limits_subtract(8);
  let placed = |x, width_2| Rectangle {
    origin: Point { x, y: ADDRESS_TOP },
    size: Size {
      width: width_2,
      height: ADDRESS_HEIGHT,
    },
  };
  let address_width = settings_left
    .within_limits_subtract(address_left)
    .within_limits_subtract(8)
    .max(0);

  let Ok(header) = strip::window_area(width);
  let Ok(close) = strip::close_area(header);

  Ok([
    placed(BROWSER_MARGIN, button_width),
    placed(BROWSER_MARGIN.within_limits_add(spacing), button_width),
    placed(
      BROWSER_MARGIN.within_limits_add(2i32.within_limits_multiply(spacing)),
      button_width,
    ),
    placed(address_left, address_width),
    placed(settings_left, button_width),
    close,
  ])
}

pub(crate) fn panel(
  frame: Rectangle<i32>,
  round: u32,
  fill: Oklch,
  edge: Edge,
) -> Result<Shape, Never> {
  Ok(Shape::Panel(Panel {
    at: frame.origin,
    size: Size {
      width: frame.size.width.max(0).unsigned_abs(),
      height: frame.size.height.max(0).unsigned_abs(),
    },
    round: Round(round),
    fill,
    edge,
  }))
}

pub(crate) fn words(
  text: &str,
  font: &Font,
  at: Point<i32>,
  width: u32,
  ink: Oklch,
) -> Result<Shape, Never> {
  Ok(Shape::Text(Text {
    at,
    width,
    said: text.to_owned(),
    weight: Weight::Plain,
    font: font.clone(),
    ink,
  }))
}

pub(crate) fn measured(text: &str, font: &Font) -> Result<Size<u32>, Never> {
  painting::measure_text(
    Run {
      said: text,
      weight: Weight::Plain,
      width: u32::MAX,
    },
    font,
  )
}

enum AddressTap {
  AlreadyEditing,
  Handle,
}

impl From<bool> for AddressTap {
  fn from(value: bool) -> Self {
    match value {
      true => Self::AlreadyEditing,
      false => Self::Handle,
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
  use console_core_iteration::reject::*;

  #[test]
  fn shifted_tab_navigation_leaves_typing_to_the_active_editor()
  -> Result<(), palette::PaletteError> {
    const EVDEV_L: u32 = 38;
    const PHYSICAL_SHIFT: u32 = 1;
    let Ok(translated) = KeyPress::with_modifiers(Keysym::I, PHYSICAL_SHIFT);
    let press = PhysicalKeyPress {
      code: EVDEV_L,
      depressed_modifiers: PHYSICAL_SHIFT,
      translated,
    };
    let mut toolbar = Toolbar::with_renderers(&[])?;

    assert_eq!(toolbar.tab_shortcut(press), Ok(None));

    let Ok(()) = toolbar.focus();
    assert_eq!(
      toolbar.tab_shortcut(press),
      Ok(Some(Action::Window(WindowCommand::CycleTab(
        Direction::Next
      ))))
    );

    let Ok(()) = toolbar.edit();
    assert_eq!(toolbar.tab_shortcut(press), Ok(None));
    Ok(())
  }

  #[test]
  fn private_tabs_have_a_dedicated_shortcut() -> Result<(), palette::PaletteError> {
    let mut toolbar = Toolbar::with_renderers(&[])?;
    assert_eq!(
      toolbar.key(Keysym::P, CONTROL_SHIFT, ""),
      Ok(Action::Window(WindowCommand::NewTab(NewTab::Private)))
    );
    assert_eq!(
      toolbar.key(Keysym::t, CONTROL, ""),
      Ok(Action::Window(WindowCommand::NewTab(NewTab::Inherit)))
    );
    Ok(())
  }

  #[test]
  fn keyboard_pad_and_pointer_resolve_the_same_navigation_commands()
  -> Result<(), palette::PaletteError> {
    const PAGE: &str = "https://example.org/";

    for (target, distance, loading, availability, expected) in [
      (
        Control::Button(Button::Arrow(Direction::Previous)),
        3,
        PageLoad::Ready,
        ButtonAvailability::Enabled,
        Action::Page(Navigation::History(Direction::Previous)),
      ),
      (
        Control::Button(Button::Arrow(Direction::Next)),
        2,
        PageLoad::Ready,
        ButtonAvailability::Enabled,
        Action::Page(Navigation::History(Direction::Next)),
      ),
      (
        Control::Button(Button::Reload),
        1,
        PageLoad::Ready,
        ButtonAvailability::Enabled,
        Action::Page(Navigation::Reload),
      ),
      (
        Control::Button(Button::Reload),
        1,
        PageLoad::Loading,
        ButtonAvailability::Enabled,
        Action::Page(Navigation::Stop),
      ),
      (
        Control::Button(Button::Arrow(Direction::Previous)),
        3,
        PageLoad::Ready,
        ButtonAvailability::Disabled,
        Action::Handled,
      ),
      (
        Control::Button(Button::Arrow(Direction::Next)),
        2,
        PageLoad::Ready,
        ButtonAvailability::Disabled,
        Action::Handled,
      ),
    ] {
      let mut toolbar = Toolbar::with_renderers(&[Renderer::WebKit, Renderer::Chromium])?;
      let Ok(_) = toolbar.status(Status {
        loading,
        back: availability,
        forward: availability,
        ..Status::default()
      });

      for (focus, step, modifiers) in [
        (Keysym::F6, Keysym::ISO_Left_Tab, SHIFT),
        (Keysym::XF86Launch9, Keysym::Left, 0),
      ] {
        assert_eq!(toolbar.key(focus, 0, PAGE), Ok(Action::Handled));

        for _ in 0..distance {
          assert_eq!(toolbar.key(step, modifiers, PAGE), Ok(Action::Handled));
        }

        assert_eq!(toolbar.key(Keysym::Return, 0, PAGE).as_ref(), Ok(&expected));
        let Ok(()) = toolbar.blur(PAGE);
      }

      let Ok(frame) = toolbar.at(target);
      assert_eq!(toolbar.tap(frame.origin, PAGE).as_ref(), Ok(&expected));
    }

    Ok(())
  }

  #[test]
  fn keyboard_and_pointer_open_settings() -> Result<(), palette::PaletteError> {
    let mut toolbar = Toolbar::with_renderers(Renderer::ALL.as_slice())?;
    let address = "https://example.org/";
    assert_eq!(toolbar.key(Keysym::F9, 0, address), Ok(Action::Pass));
    assert_eq!(toolbar.key(Keysym::F6, 0, address), Ok(Action::Handled));
    assert_eq!(toolbar.key(Keysym::Right, 0, address), Ok(Action::Handled));
    assert_eq!(
      toolbar.key(Keysym::Return, 0, address),
      Ok(Action::View(PageTool::SettingsChanged))
    );
    assert_eq!(
      toolbar.settings_visibility(),
      Ok(settings::Visibility::Visible)
    );
    assert_eq!(
      toolbar.key(Keysym::F9, 0, address),
      Ok(Action::View(PageTool::Reader(Mode::Dark)))
    );
    assert_eq!(
      toolbar.key(Keysym::F9, SHIFT, address),
      Ok(Action::View(PageTool::Reader(Mode::Desktop))),
    );
    assert_eq!(
      toolbar.key(Keysym::Escape, 0, address),
      Ok(Action::View(PageTool::SettingsChanged))
    );
    let Ok(settings) = toolbar.at(Control::Button(Button::Settings));
    assert_eq!(
      toolbar.tap(settings.origin, address),
      Ok(Action::View(PageTool::SettingsChanged))
    );
    assert_eq!(
      toolbar.settings_visibility(),
      Ok(settings::Visibility::Visible)
    );
    Ok(())
  }

  #[test]
  fn tab_titles_center_inside_their_tabs() -> Result<(), Box<dyn std::error::Error>> {
    let mut toolbar = Toolbar::with_renderers(Renderer::ALL.as_slice())?;
    let short = "Home";
    let long = "A page title too long to fit inside a narrow browser tab";
    let Ok(_changed) = toolbar.tabs(
      vec![
        TabLabel {
          id: 1,
          title: short.to_owned(),
        },
        TabLabel {
          id: 2,
          title: long.to_owned(),
        },
      ],
      1,
    );
    let mut shapes = Vec::new();
    let Ok(()) = toolbar.paint_tabs(&mut shapes, 440);
    check_tab_labels(&toolbar, &shapes, [(1, short), (2, long)])?;

    let Ok(close) = toolbar.at(Control::Close);
    let Ok(address) = toolbar.at(Control::Address);
    assert!(close.origin.y.within_limits_add(close.size.height) <= address.origin.y);

    for mark in [marks::BEFORE, marks::AFTER] {
      assert!(
        shapes
          .iter()
          .any(|shape| matches!(shape, Shape::Text(text) if text.said == mark))
      );
    }

    let next = toolbar
      .tab_controls
      .iter()
      .position(|control| *control == Control::Tab(TabButton::Step(Direction::Next)))
      .and_then(|index| toolbar.tab_layout.get(index))
      .ok_or("missing next-tab arrow")?;
    assert_eq!(
      toolbar.tap(next.origin, ""),
      Ok(Action::Window(WindowCommand::SelectTab(2)))
    );
    assert_eq!(
      toolbar.key(Keysym::Page_Down, 0, ""),
      Ok(Action::Window(WindowCommand::SelectTab(2)))
    );

    Ok(())
  }

  fn check_tab_labels(
    toolbar: &Toolbar,
    shapes: &[Shape],
    titles: [(u32, &str); 2],
  ) -> Result<(), Box<dyn std::error::Error>> {
    for (id, original) in titles {
      let place = toolbar
        .tab_controls
        .iter()
        .position(|control| *control == Control::Tab(TabButton::Select(id)))
        .and_then(|index| toolbar.tab_layout.get(index))
        .ok_or("missing tab hitbox")?;
      let right = place.origin.x.within_limits_add(place.size.width);
      let label = shapes
        .iter()
        .find_map(|shape| match shape {
          Shape::Text(text) => (place.origin.x..right).contains(&text.at.x).then_some(text),
          Shape::Panel(_)
          | Shape::Picture(_)
          | Shape::Cropped(_)
          | Shape::Line(_)
          | Shape::Clip(_) => None,
        })
        .ok_or("missing tab label")?;
      assert!(!label.said.is_empty());
      assert_eq!(label.said == original, id == 1);
      let Ok(size) = painting::measure_text(
        Run {
          said: &label.said,
          weight: label.weight,
          width: label.width,
        },
        &label.font,
      );
      let Ok(horizontal) = positive(size.width);
      let Ok(vertical) = positive(size.height);
      assert_eq!(
        label.at.x,
        place.origin.x.within_limits_add(
          place
            .size
            .width
            .within_limits_subtract(horizontal)
            .wrapping_div(2)
        )
      );
      assert_eq!(
        label.at.y,
        place.origin.y.within_limits_add(
          place
            .size
            .height
            .within_limits_subtract(vertical)
            .wrapping_div(2)
        )
      );
    }

    Ok(())
  }

  #[test]
  fn downloads_are_reachable_by_click_and_keyboard() -> Result<(), palette::PaletteError> {
    let mut toolbar = Toolbar::with_renderers(Renderer::ALL.as_slice())?;
    let address = "https://example.org/";
    let mut shapes = Vec::new();
    let Ok(()) = toolbar.paint_tabs(&mut shapes, 1100);
    let Ok(button) = toolbar.at(Control::Button(Button::Downloads));
    assert_eq!(button.size.width, 32);
    assert_eq!(
      shapes
        .iter()
        .reject(|shape| !matches!(shape, Shape::Line(_)))
        .count(),
      6
    );
    assert!(
      !shapes
        .iter()
        .any(|shape| matches!(shape, Shape::Text(label) if label.said == "Downloads"))
    );

    assert_eq!(
      toolbar.key(Keysym::j, CONTROL, address),
      Ok(Action::View(PageTool::Downloads))
    );
    assert_eq!(
      toolbar.tap(button.origin, address),
      Ok(Action::View(PageTool::Downloads))
    );
    let Ok(center) = toolbar.downloads_center();
    assert_eq!(
      toolbar.tap(center, address),
      Ok(Action::View(PageTool::Downloads))
    );
    let Ok(download_notice) = toolbar.download_notice(Some((DownloadState::Saved, "report.txt")));
    assert_eq!(download_notice, ToolbarChange::Different,);
    let Ok(hover) = toolbar.hover(Some(button.origin));
    assert_eq!(hover, ToolbarChange::Different);
    shapes.clear();
    let Ok(()) = toolbar.paint_tooltip(&mut shapes, 1100);
    assert!(
      shapes
        .iter()
        .any(|shape| matches!(shape, Shape::Text(label) if label.said == "Saved report.txt"))
    );
    Ok(())
  }

  #[test]
  fn the_menu_glyph_has_a_hover_label() -> Result<(), palette::PaletteError> {
    let mut toolbar = Toolbar::with_renderers(Renderer::ALL.as_slice())?;
    let mut shapes = Vec::new();
    let Ok(()) = toolbar.paint_button(&mut shapes, Button::Settings);
    assert!(matches!(
      shapes.as_slice(),
      [Shape::Line(_), Shape::Line(_), Shape::Line(_)]
    ));
    shapes.clear();
    let Ok(()) = toolbar.paint_tooltip(&mut shapes, 1100);
    assert!(shapes.is_empty());
    let Ok(button) = toolbar.at(Control::Button(Button::Settings));
    let Ok(hover) = toolbar.hover(Some(button.origin));
    assert_eq!(hover, ToolbarChange::Different);
    let Ok(()) = toolbar.paint_tooltip(&mut shapes, 1100);
    let Ok(()) = check_settings_tooltip(&shapes, button);
    let Ok(toolbar_hover) = toolbar.hover(None);
    assert_eq!(toolbar_hover, ToolbarChange::Different);
    shapes.clear();
    let Ok(()) = toolbar.paint_tooltip(&mut shapes, 1100);
    assert!(shapes.is_empty());

    Ok(())
  }

  fn check_settings_tooltip(shapes: &[Shape], button: Rectangle<i32>) -> Result<(), Never> {
    let label = shapes.iter().find_map(|shape| match shape {
      Shape::Text(label) => Some(label.said.as_str()),
      Shape::Panel(_)
      | Shape::Picture(_)
      | Shape::Cropped(_)
      | Shape::Line(_)
      | Shape::Clip(_) => None,
    });
    let tooltip = shapes.iter().find_map(|shape| match shape {
      Shape::Panel(panel) => Some(panel),
      Shape::Text(_)
      | Shape::Picture(_)
      | Shape::Cropped(_)
      | Shape::Line(_)
      | Shape::Clip(_) => None,
    });
    assert!(tooltip.is_some_and(|panel| {
      let Ok(room) = positive(panel.size.height);
      panel.at.y >= 0 && panel.at.y.within_limits_add(room) <= button.origin.y
    }));
    assert_eq!(label, Some("Settings"));

    Ok(())
  }

  #[test]
  fn the_close_button_uses_the_same_action_for_navigation_and_a_tap()
  -> Result<(), palette::PaletteError> {
    let mut toolbar = Toolbar::with_renderers(&[Renderer::WebKit, Renderer::Chromium])?;
    let Ok(back) = toolbar.at(Control::Button(Button::Arrow(Direction::Previous)));
    assert_eq!(
      toolbar.hover(Some(back.origin)),
      Ok(ToolbarChange::Unchanged)
    );
    assert_eq!(toolbar.pointer_cursor(), Ok(PointerCursor::Default));
    let Ok(address) = toolbar.at(Control::Address);
    assert_eq!(
      toolbar.hover(Some(address.origin)),
      Ok(ToolbarChange::Different)
    );
    assert_eq!(toolbar.pointer_cursor(), Ok(PointerCursor::Text));
    assert_eq!(toolbar.key(Keysym::F6, 0, ""), Ok(Action::Handled));
    assert_eq!(toolbar.key(Keysym::Right, 0, ""), Ok(Action::Handled));
    assert_eq!(toolbar.key(Keysym::Up, 0, ""), Ok(Action::Handled));
    assert_eq!(
      toolbar.key(Keysym::Return, 0, ""),
      Ok(Action::Window(WindowCommand::Close))
    );
    let Ok(close) = toolbar.at(Control::Close);
    assert_eq!(
      toolbar.hover(Some(close.origin)),
      Ok(ToolbarChange::Different)
    );
    assert_eq!(
      toolbar.hover(Some(close.origin)),
      Ok(ToolbarChange::Unchanged)
    );
    assert_eq!(toolbar.pointer_cursor(), Ok(PointerCursor::Hand));
    assert_eq!(
      toolbar.tap(close.origin, ""),
      Ok(Action::Window(WindowCommand::Close))
    );
    assert_eq!(toolbar.hover(None), Ok(ToolbarChange::Different));

    Ok(())
  }

  #[test]
  fn an_input_method_replaces_the_selected_address_on_commit() -> Result<(), palette::PaletteError>
  {
    let mut toolbar = Toolbar::with_renderers(Renderer::ALL.as_slice())?;
    let Ok(_) = toolbar.address("https://example.org/");
    let Ok(()) = toolbar.edit();
    let Ok(()) = toolbar.text_input(TextInputChange {
      preedit: Some(Composition {
        text: "字".to_owned(),
        cursor_begin: 3,
        cursor_end: 3,
      }),
      ..TextInputChange::default()
    });
    assert_eq!(toolbar.address.text(), Ok("https://example.org/"));
    assert!(matches!(
      toolbar.text_input_state(),
      Ok(Some(TextInputState {
        cursor: Some(_),
        ..
      }))
    ));
    let Ok(()) = toolbar.text_input(TextInputChange {
      commit: Some("字".to_owned()),
      ..TextInputChange::default()
    });
    assert_eq!(toolbar.address.text(), Ok("字"));
    Ok(())
  }

  #[test]
  fn context_actions_use_the_address_draft_and_preserve_undo() -> Result<(), palette::PaletteError>
  {
    let mut toolbar = Toolbar::with_renderers(Renderer::ALL.as_slice())?;
    let address = "https://example.org/";
    let Ok(_) = toolbar.address(address);
    let Ok(back) = toolbar.at(Control::Button(Button::Arrow(Direction::Previous)));
    let Ok(field) = toolbar.at(Control::Address);
    assert_eq!(toolbar.context_address(back.origin), Ok(None));
    assert_eq!(toolbar.context_address(field.origin), Ok(Some(())));
    assert_eq!(
      toolbar.key(Keysym::c, CONTROL, address),
      Ok(Action::Edit(Edit::Copy(address.to_owned())))
    );
    let Ok(()) = toolbar.text("draft");
    assert_eq!(toolbar.context_address(field.origin), Ok(Some(())));
    assert_eq!(
      toolbar.menu_action(menu::Effect::CopyAll),
      Ok(Action::Edit(Edit::Copy("draft".to_owned())))
    );
    assert_eq!(toolbar.address.selected_text(), Ok(None));
    let Ok(_) = toolbar.key(Keysym::a, CONTROL, address);
    assert_eq!(
      toolbar.key(Keysym::x, CONTROL, address),
      Ok(Action::Edit(Edit::Copy("draft".to_owned())))
    );
    assert_eq!(toolbar.address.text(), Ok(""));
    let Ok(_) = toolbar.key(Keysym::z, CONTROL, address);
    assert_eq!(toolbar.address.selected_text(), Ok(Some("draft")));
    let Ok(_) = toolbar.key(Keysym::y, CONTROL, address);
    assert_eq!(toolbar.address.text(), Ok(""));
    Ok(())
  }

  #[test]
  fn editing_keeps_the_draft_until_submit_or_cancel() -> Result<(), palette::PaletteError> {
    let mut toolbar = Toolbar::with_renderers(&[Renderer::WebKit, Renderer::Chromium])?;
    let Ok(_) = toolbar.address("https://example.org/");
    assert!(matches!(
      toolbar.key(Keysym::l, CONTROL, ""),
      Ok(Action::Handled)
    ));
    let Ok(()) = toolbar.text("café");
    assert_eq!(
      toolbar.address("https://example.org/redirect"),
      Ok(ToolbarChange::Unchanged)
    );
    assert_eq!(
      toolbar.key(Keysym::Return, 0, ""),
      Ok(Action::Page(Navigation::Open("café".to_owned())))
    );
    assert!(matches!(
      toolbar.key(Keysym::Escape, 0, "https://example.org/redirect"),
      Ok(Action::Edit(Edit::FocusPage))
    ));
    assert_eq!(toolbar.address.text(), Ok("https://example.org/redirect"));

    Ok(())
  }
}
