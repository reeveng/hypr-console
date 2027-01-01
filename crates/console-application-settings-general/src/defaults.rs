//! The default applications on the Configuration tab.

use console_core_content_types::MimeType;
use console_device_external_programs::Programs;
use console_core_never::Never;
use console_core_schema::{Effect, Identity, Schema, first_by_key};
use console_device_default_applications::editors::{self, Application, Support};
use console_device_default_applications::{browsers, opening};
use console_device_preferences::Store;
use console_panel_user_interface::page::{Aside, Handler, Row, Showing, YET};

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

    self.associate_browser(desktop, programs)
  }

  fn associate_browser(&self, desktop: &str, programs: &mut impl Programs) -> Result<(), Never> {
    let Ok(selected) =
      Identity::<MimeType>::SCHEMA.when_equivalent(&self.mime, &MimeType::HTTPS_HANDLER, || {
        browsers::set_default(desktop)
      });

    match selected {
      None => {}
      Some(action) => match action.run(programs) {
        Ok(()) => {}
        Err(fault) => {
          console_core_logging::warn!("could not select {desktop} as default browser: {fault}");
        }
      },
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
      first_by_key(applications, opening.as_str(), |app| app.id.as_str())
        .map(|found| found.map_or("", |app| app.says.as_str()))
        .run(&mut ())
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
    .flat_map(|application| match kind.support(application) {
      Ok(Support::Yes) => Some(application),
      Ok(Support::No) => None,
    })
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
    let Ok(mark) = crate::rows::selection_mark(&application.id, &default);
    let Ok(row) = Row::new(&application.says, Aside(mark), uses);

    rows.push(row);
  }

  Ok(rows)
}

#[cfg(test)]
mod tests {
  use std::path::Path;

  use super::*;
  use console_panel_user_interface::page::{Active, Heading};

  #[derive(Debug)]
  enum Missing {
    Application,
    Browser,
    Kind,
    Links,
    Row,
  }

  fn kind_named(label: &str) -> Result<&'static Kind, Missing> {
    let Ok(found) = first_by_key(&KINDS, label, |kind| kind.says).run(&mut ());
    found.ok_or(Missing::Kind)
  }

  fn row_named<'a>(rows: &'a [Row], label: &str) -> Result<&'a Row, Missing> {
    let Ok(found) = first_by_key(rows, label, |row| row.says.as_str()).run(&mut ());
    found.ok_or(Missing::Row)
  }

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
  fn a_desktop_file_gives_its_name_and_what_it_opens() -> Result<(), Missing> {
    let Ok(read) = editors::LocalPrograms::run(Application::read(
      Path::new("librewolf.desktop"),
      "[Desktop Entry]\nType=Application\nName=LibreWolf\n\
                 MimeType=text/html;image/png;\n",
    ));
    let read_2 = read.ok_or(Missing::Application)?;

    assert_eq!(read_2.says, "LibreWolf");
    assert_eq!(read_2.opens(&MimeType::PNG), Ok(Support::Yes));
    assert_eq!(read_2.opens(&MimeType::VIDEO_MP4), Ok(Support::No));

    Ok(())
  }

  #[test]
  fn only_the_first_group_of_a_desktop_file_is_read() -> Result<(), Missing> {
    let Ok(read) = editors::LocalPrograms::run(Application::read(
      Path::new("librewolf.desktop"),
      "[Desktop Entry]\nType=Application\nName=LibreWolf\n\
             [Desktop Effect new-private-window]\nName=New Private Window\n",
    ));
    let read_2 = read.ok_or(Missing::Application)?;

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
  fn the_program_in_effect_is_the_one_marked() -> Result<(), Missing> {
    let Ok(rows) = links("chromium.desktop");
    let rows_2 = rows.ok_or(Missing::Links)?;
    let chromium = row_named(&rows_2, "Chromium")?;
    let librewolf = row_named(&rows_2, "LibreWolf")?;

    assert_eq!(chromium.now(), Ok(Active::Yes));
    assert_eq!(librewolf.now(), Ok(Active::No));

    Ok(())
  }

  #[test]
  fn the_console_browser_can_be_chosen_for_links_and_web_pages() -> Result<(), Missing> {
    let Ok(browser) = editors::LocalPrograms::run(Application::read(
      Path::new("console-browser-window.desktop"),
      include_str!("../../../files/usr/share/applications/console-browser-window.desktop"),
    ));
    let browser_2 = browser.ok_or(Missing::Browser)?;
    let links = KINDS.first().ok_or(Missing::Links)?;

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
  fn html_has_separate_viewer_and_editor_choices() -> Result<(), Missing> {
    let view = kind_named("View Web Pages")?;
    let edit = kind_named("Edit Web Pages")?;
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

    for row in rows {
      assert!(row.opens, "{} does not say it opens", row.says);
    }
  }

  #[test]
  fn a_setting_reads_as_the_name_of_what_it_is_set_to() -> Result<(), Missing> {
    let Ok(rows) = defaults(&|_| Ok("librewolf.desktop".to_string()));
    let first = rows.first().ok_or(Missing::Row)?;

    assert_eq!(first.aside, "LibreWolf");

    Ok(())
  }

  #[test]
  fn a_setting_pointed_at_a_program_that_is_gone_says_nothing() -> Result<(), Missing> {
    let Ok(rows) = defaults(&|_| Ok("dolphin.desktop".to_string()));
    let first = rows.first().ok_or(Missing::Row)?;

    assert_eq!(first.aside, "");

    Ok(())
  }

  #[test]
  fn a_list_under_a_setting_is_the_way_back_and_then_what_it_is_about() -> Result<(), Missing> {
    let Ok(rows) = links("");
    let rows_2 = rows.ok_or(Missing::Links)?;
    let Ok(configuration) = configuration();
    let back = rows_2.first().ok_or(Missing::Row)?;
    let named = rows_2.get(1).ok_or(Missing::Row)?;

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
  fn a_kind_nothing_opens_says_so_on_its_own_list() -> Result<(), Missing> {
    let music = kind_named("Music")?;
    let Ok(rows) = choices(music, "");
    let Ok(said) = says(&rows);

    assert_eq!(
      said.get(1..),
      Some(["Music", "Nothing here opens these"].as_slice())
    );

    Ok(())
  }
}
