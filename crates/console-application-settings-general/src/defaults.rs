//! The default applications on the Configuration tab.

use console_core_iteration::reject::*;
use console_content_types::MimeType;
use console_core_atomic_writes::Effect;
use console_core_external_programs::Programs;
use console_core_never::Never;
use console_default_applications::editors::{self, Application, Support};
use console_default_applications::{browsers, opening};
use console_defaults::Store;
use console_panel_user_interface::page::{Aside, Handler, NOW, Row, Showing, YET};

use console_application_settings_controls::rows::configuration;

pub struct Kind {
  pub says: &'static str,
  pub mime: MimeType,
  pub and: &'static [MimeType],
  pub editor: Option<editors::Kind>,
}

impl Kind {
  pub fn every(&self) -> Result<impl Iterator<Item = &MimeType>, Never> {
    Ok(std::iter::once(&self.mime).chain(self.and.iter()))
  }

  pub fn support(&self, app: &Application) -> Result<Support, Never> {
    let Ok(support) = match self.editor {
      Some(kind) => app.edits(kind, &self.mime),
      None => app.opens(&self.mime),
    };

    Ok(support)
  }

  #[must_use = "this effect does nothing until it is run"]
  pub(crate) fn set_default<Settings: Store, ProgramService: Programs>(
    &self,
    desktop: &str,
  ) -> impl Effect<(), Never, (Settings, ProgramService)> {
    move |(settings, programs): &mut (Settings, ProgramService)| match self.editor {
      Some(editor) => editor.choose(desktop).run(settings),
      None => self.associate(desktop, programs),
    }
  }

  fn associate(&self, desktop: &str, programs: &mut impl Programs) -> Result<(), Never> {
    let Ok(types) = self.every();

    for mime in types {
      match opening::set_default(opening::Association { mime, desktop }).run(programs) {
        Ok(()) => {}
        Err(fault) => {
          console_core_logging::warn!("could not associate {mime} with {desktop}: {fault}");
        }
      }
    }

    match self.mime.as_ref().cmp(MimeType::HTTPS_HANDLER.as_ref()) {
      std::cmp::Ordering::Equal => match browsers::set_default(desktop).run(programs) {
        Ok(()) => {}
        Err(fault) => {
          console_core_logging::warn!("could not select {desktop} as default browser: {fault}");
        }
      },
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {}
    }

    Ok(())
  }
}

const PICTURES: Kind = Kind {
  says: "View Pictures",
  mime: MimeType::PNG,
  and: &[
    MimeType::JPEG,
    MimeType::WEBP,
    MimeType::GIF,
    MimeType::AVIF,
    MimeType::HEIF,
    MimeType::TIFF,
  ],
  editor: None,
};

const WEB_PAGES: Kind = Kind {
  says: "View Web Pages",
  mime: MimeType::HTML,
  and: &[MimeType::XHTML],
  editor: None,
};

const TEXT: Kind = Kind {
  says: "View Plain Text",
  mime: MimeType::PLAIN_TEXT,
  and: &[],
  editor: None,
};

pub const KINDS: [Kind; 13] = [
  Kind {
    says: "Links",
    mime: MimeType::HTTPS_HANDLER,
    and: &[MimeType::HTTP_HANDLER],
    editor: None,
  },
  Kind {
    says: "Email Links",
    mime: MimeType::MAILTO_HANDLER,
    and: &[],
    editor: None,
  },
  Kind {
    says: "Email Messages",
    mime: MimeType::MAIL_MESSAGE,
    and: &[],
    editor: None,
  },
  Kind {
    says: "Calendar Invitations",
    mime: MimeType::CALENDAR,
    and: &[],
    editor: None,
  },
  PICTURES,
  Kind {
    says: "Edit Pictures",
    editor: Some(editors::Kind::Pictures),
    ..PICTURES
  },
  WEB_PAGES,
  Kind {
    says: "Edit Web Pages",
    editor: Some(editors::Kind::WebPages),
    ..WEB_PAGES
  },
  TEXT,
  Kind {
    says: "Edit Text and Code",
    editor: Some(editors::Kind::Text),
    ..TEXT
  },
  Kind {
    says: "Video",
    mime: MimeType::VIDEO_MP4,
    and: &[
      MimeType::MATROSKA,
      MimeType::X_MATROSKA,
      MimeType::WEBM,
      MimeType::QUICKTIME,
      MimeType::AVI,
      MimeType::VIDEO_OGG,
    ],
    editor: None,
  },
  Kind {
    says: "Music",
    mime: MimeType::MPEG_AUDIO,
    and: &[
      MimeType::FLAC,
      MimeType::OGG_AUDIO,
      MimeType::OPUS_OGG,
      MimeType::VORBIS_OGG,
      MimeType::FLAC_OGG,
      MimeType::MPEG_4_AUDIO,
      MimeType::AAC,
      MimeType::WAVE,
    ],
    editor: None,
  },
  Kind {
    says: "Folders",
    mime: MimeType::DIRECTORY,
    and: &[],
    editor: None,
  },
];

pub fn defaults_rows(
  applications: &[Application],
  now: &dyn Fn(&Kind) -> Result<String, Never>,
  open: impl Fn(u32) -> Result<Handler, Never>,
) -> Result<Vec<Row>, Never> {
  kind_rows(
    |kind| {
      let Ok(opening) = now(kind);
      let found = applications.iter().find(|app| app.id == opening);

      Ok(match found {
        Some(app) => app.says.as_str(),
        None => "",
      })
    },
    open,
  )
}

pub fn meanwhile_rows(open: impl Fn(u32) -> Result<Handler, Never>) -> Result<Vec<Row>, Never> {
  kind_rows(|_| Ok(YET), open)
}

fn kind_rows<'a>(
  caption: impl Fn(&Kind) -> Result<&'a str, Never>,
  open: impl Fn(u32) -> Result<Handler, Never>,
) -> Result<Vec<Row>, Never> {
  KINDS
    .iter()
    .enumerate()
    .map(|(index, kind)| {
      let Ok(said) = caption(kind);
      let Ok(at) = console_core_number_conversion::fitted(index);
      let Ok(opens) = open(at);
      let Ok(row) = Row::new(kind.says, Aside(said), opens);

      row.opening()
    })
    .collect()
}

pub fn choice_rows(
  kind: &'static Kind,
  applications: &[Application],
  now: &dyn Fn(&Kind) -> Result<String, Never>,
  back: impl Fn(&dyn Showing) + Send + Sync + 'static,
  use_: impl Fn(&'static Kind, &Application) -> Result<Handler, Never>,
) -> Result<Vec<Row>, Never> {
  let Ok(configuration) = configuration();
  let Ok(way_back) = Row::back(&configuration, back);
  let Ok(naming) = Row::naming(kind.says, Aside(""));
  let mut rows = vec![way_back, naming];
  let Ok(default) = now(kind);
  let mut opening: Vec<&Application> = applications
    .iter()
    .reject(|application| kind.support(application) != Ok(Support::Yes))
    .collect();
  opening.sort_by_key(|application| application.says.to_lowercase());

  match opening.len() {
    0 => {
      let empty = kind.editor.map_or(
        "Nothing here opens these",
        |_| "No editor installed for these files",
      );
      let Ok(row) = Row::placeholder(empty);

      rows.push(row);

      return Ok(rows);
    }
    1.. => {}
  }

  for application in opening {
    let Ok(uses) = use_(kind, application);
    let Ok(row) = Row::new(
      &application.says,
      Aside(match application.id.cmp(&default) {
        std::cmp::Ordering::Equal => NOW,
        std::cmp::Ordering::Less | std::cmp::Ordering::Greater => "",
      }),
      uses,
    );

    rows.push(row);
  }

  Ok(rows)
}

#[cfg(test)]
mod tests {
  use std::path::Path;

  use super::*;
  use console_panel_user_interface::page::{Active, Heading};

  const A_ROW: &str = "a row the list was to have";

  fn nothing(_: &Kind, _: &Application) -> Result<Handler, Never> {
    Handler::and_stay(|_| ())
  }

  fn opens(_: u32) -> Result<Handler, Never> {
    Handler::and_stay(|_| ())
  }

  fn applications() -> Result<Vec<Application>, Never> {
    Ok(
      [
        (
          "librewolf.desktop",
          "Name=LibreWolf\nMimeType=x-scheme-handler/https;image/png;text/html;\n",
        ),
        (
          "chromium.desktop",
          "Name=Chromium\nMimeType=x-scheme-handler/https;\n",
        ),
        (
          "org.kde.kate.desktop",
          "Name=Kate\nCategories=TextEditor;\nMimeType=text/plain;\nExec=kate %U\n",
        ),
      ]
      .into_iter()
      .flat_map(|(id, fields)| {
        let held = format!("[Desktop Entry]\nType=Application\n{fields}");
        let Ok(app) = editors::LocalPrograms::run(Application::read(Path::new(id), &held));

        app
      })
      .collect(),
    )
  }

  fn choices(kind: &'static Kind, set: &str) -> Result<Vec<Row>, Never> {
    let Ok(applications) = applications();

    choice_rows(
      kind,
      &applications,
      &|_| Ok(set.to_string()),
      |_| (),
      nothing,
    )
  }

  const LINKS_FIRST: &str = "the kinds start with links";

  fn links(set: &str) -> Result<Option<Vec<Row>>, Never> {
    Ok(KINDS.first().map(|links| {
      let Ok(rows) = choices(links, set);

      rows
    }))
  }

  fn defaults(now: &dyn Fn(&Kind) -> Result<String, Never>) -> Result<Vec<Row>, Never> {
    let Ok(applications) = applications();

    defaults_rows(&applications, now, opens)
  }

  fn says(rows: &[Row]) -> Result<Vec<&str>, Never> {
    Ok(rows.iter().map(|row| row.says.as_str()).collect())
  }

  #[test]
  fn a_desktop_file_gives_its_name_and_what_it_opens() -> Result<(), &'static str> {
    let Ok(read) = editors::LocalPrograms::run(Application::read(
      Path::new("librewolf.desktop"),
      "[Desktop Entry]\nType=Application\nName=LibreWolf\n\
                 MimeType=text/html;image/png;\n",
    ));
    let read_2 = read.ok_or("an application")?;

    assert_eq!(read_2.says, "LibreWolf");
    assert_eq!(read_2.opens(&MimeType::PNG), Ok(Support::Yes));
    assert_eq!(read_2.opens(&MimeType::VIDEO_MP4), Ok(Support::No));

    Ok(())
  }

  #[test]
  fn only_the_first_group_of_a_desktop_file_is_read() -> Result<(), &'static str> {
    let Ok(read) = editors::LocalPrograms::run(Application::read(
      Path::new("librewolf.desktop"),
      "[Desktop Entry]\nType=Application\nName=LibreWolf\n\
             [Desktop Effect new-private-window]\nName=New Private Window\n",
    ));
    let read_2 = read.ok_or("an application")?;

    assert_eq!(read_2.says, "LibreWolf");

    Ok(())
  }

  #[test]
  fn a_file_that_asks_not_to_be_shown_is_not_offered() {
    let hidden = "[Desktop Entry]\nType=Application\nName=A helper\nNoDisplay=true\n";

    assert_eq!(
      editors::LocalPrograms::run(Application::read(Path::new("helper.desktop"), hidden)),
      Ok(None)
    );
  }

  #[test]
  fn a_file_that_is_not_a_program_is_not_offered() {
    assert_eq!(
      editors::LocalPrograms::run(Application::read(
        Path::new("a.desktop"),
        "[Desktop Entry]\nType=Link\nName=A site\n"
      )),
      Ok(None)
    );
    assert_eq!(
      editors::LocalPrograms::run(Application::read(
        Path::new("b.desktop"),
        "[Desktop Entry]\nName=Untitled\n"
      )),
      Ok(None)
    );
    assert_eq!(
      editors::LocalPrograms::run(Application::read(
        Path::new("c.desktop"),
        "[Desktop Entry]\nType=Application\nName=\n"
      )),
      Ok(None)
    );
  }

  #[test]
  fn the_program_in_effect_is_the_one_marked() -> Result<(), &'static str> {
    let Ok(rows) = links("chromium.desktop");
    let rows_2 = rows.ok_or(LINKS_FIRST)?;
    let chromium = rows_2
      .iter()
      .find(|row| row.says == "Chromium")
      .ok_or(A_ROW)?;
    let librewolf = rows_2
      .iter()
      .find(|row| row.says == "LibreWolf")
      .ok_or(A_ROW)?;

    assert_eq!(chromium.now(), Ok(Active::Yes));
    assert_eq!(librewolf.now(), Ok(Active::No));

    Ok(())
  }

  #[test]
  fn the_console_browser_can_be_chosen_for_links_and_web_pages() -> Result<(), &'static str> {
    let Ok(browser) = editors::LocalPrograms::run(Application::read(
      Path::new("console-browser-window.desktop"),
      include_str!("../../../files/usr/share/applications/console-browser-window.desktop"),
    ));
    let browser_2 = browser.ok_or("missing Console Browser desktop entry")?;
    let links = KINDS.first().ok_or(LINKS_FIRST)?;

    for kind in [links, &WEB_PAGES] {
      assert_eq!(kind.support(&browser_2), Ok(Support::Yes));
      let Ok(types) = kind.every();

      for mime in types {
        assert_eq!(browser_2.opens(mime), Ok(Support::Yes), "{mime}");
      }
    }

    let Ok(schemes) = links.every();
    assert_eq!(
      schemes.collect::<Vec<_>>(),
      [&MimeType::HTTPS_HANDLER, &MimeType::HTTP_HANDLER]
    );
    Ok(())
  }

  #[test]
  fn every_kind_is_a_row_of_the_tab_in_the_order_it_is_written_down() {
    let Ok(rows) = defaults(&|_| Ok(String::new()));

    assert_eq!(
      says(&rows),
      Ok(vec![
        "Links",
        "Email Links",
        "Email Messages",
        "Calendar Invitations",
        "View Pictures",
        "Edit Pictures",
        "View Web Pages",
        "Edit Web Pages",
        "View Plain Text",
        "Edit Text and Code",
        "Video",
        "Music",
        "Folders"
      ])
    );
  }

  #[test]
  fn html_has_separate_viewer_and_editor_choices() -> Result<(), &'static str> {
    let view = KINDS
      .iter()
      .find(|kind| kind.says == "View Web Pages")
      .ok_or(A_ROW)?;
    let edit = KINDS
      .iter()
      .find(|kind| kind.says == "Edit Web Pages")
      .ok_or(A_ROW)?;
    let Ok(viewing) = choices(view, "librewolf.desktop");
    let Ok(editing) = choices(edit, "org.kde.kate.desktop");

    assert_eq!(
      viewing.get(2).map(|row| row.says.as_str()),
      Some("LibreWolf")
    );
    assert_eq!(editing.get(2).map(|row| row.says.as_str()), Some("Kate"));
    assert_eq!(viewing.len(), 3);
    assert_eq!(editing.len(), 3);

    Ok(())
  }

  #[test]
  fn every_setting_says_that_it_opens_onto_something() {
    let Ok(rows) = defaults(&|_| Ok(String::new()));

    assert!(
      rows.iter().all(|row| row.opens),
      "a setting that does not say it opens"
    );
  }

  #[test]
  fn a_setting_reads_as_the_name_of_what_it_is_set_to() -> Result<(), &'static str> {
    let Ok(rows) = defaults(&|_| Ok("librewolf.desktop".to_string()));
    let first = rows.first().ok_or(A_ROW)?;

    assert_eq!(first.aside, "LibreWolf");

    Ok(())
  }

  #[test]
  fn a_setting_pointed_at_a_program_that_is_gone_says_nothing() -> Result<(), &'static str> {
    let Ok(rows) = defaults(&|_| Ok("dolphin.desktop".to_string()));
    let first = rows.first().ok_or(A_ROW)?;

    assert_eq!(first.aside, "");

    Ok(())
  }

  #[test]
  fn a_list_under_a_setting_is_the_way_back_and_then_what_it_is_about() -> Result<(), &'static str>
  {
    let Ok(rows) = links("");
    let rows_2 = rows.ok_or(LINKS_FIRST)?;
    let Ok(configuration) = configuration();
    let back = rows_2.first().ok_or(A_ROW)?;
    let named = rows_2.get(1).ok_or(A_ROW)?;

    assert!(
      back.says.ends_with(&configuration),
      "{:?} is not the way back",
      back.says
    );
    assert_eq!(named.says, "Links");
    assert_eq!(
      named.heading(),
      Ok(Heading::Yes),
      "the kind is read rather than chosen"
    );

    Ok(())
  }

  #[test]
  fn a_kind_nothing_opens_says_so_on_its_own_list() -> Result<(), &'static str> {
    let music = KINDS
      .iter()
      .find(|kind| kind.says == "Music")
      .ok_or(A_ROW)?;
    let Ok(rows) = choices(music, "");
    let Ok(said) = says(&rows);

    assert_eq!(
      said.get(1..),
      Some(["Music", "Nothing here opens these"].as_slice())
    );

    Ok(())
  }
}
