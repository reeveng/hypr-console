//! The viewer, opened alone and asked whether a hand could use it.
//!
//!     cargo test -p console-application-media-viewer --test a_finger
//!
//! One panel, one nested compositor, a few seconds. It is the tier a change to
//! this card is tried in while it is being written, which is why it is here
//! rather than in the whole-desktop checks: those need the desktop up and this
//! needs one program.
//!
//! Every one of these is a fault this panel actually had. Y reached the speed,
//! the subtitles and the way to open a film over the whole screen, and a hand
//! reached none of them, because no row in any panel here had ever drawn a mark
//! for Y. The way out of a picture opened over the whole screen was drawn where
//! the strip used to be, which opening out takes off the screen. And the mark
//! that replaced it was right-aligned inside a surface the list's own margin
//! had made wider than the glass, so it hung a margin's worth off the edge --
//! visible in every screenshot taken of it, and invisible to every check.
//!
//! What made all three invisible is that nothing ever asked a panel what it had
//! put on the screen. It says now, and this reads it back.
//!
//! The Media page is read the same way. What a row there offers behind Y is
//! the files panel standing on that file, which is where renaming a photograph
//! and throwing it away already live, and an offer nothing draws a mark for is
//! an offer no one finds.
//!
//! It is also the one page here every row of which offers something, which
//! makes it where right off a row is pressed: the offer is a button beside the
//! row now and the highlight can stand on it, and a press that only moves the
//! highlight is a press nothing else here could see.
//!
//! The last two needed no picture at all. A folder with no picture and no film
//! in it -- a pictures folder on a device no one has taken a photograph on --
//! used not to open: the panel exited zero and said why on a stderr no one
//! can see, so pressing Viewer on the home screen did nothing whatever, which
//! is what a program that fell over does too. Nothing in the crate could catch
//! that, because every test here handed it a picture first.
//!
//! Then it opened and said the device was empty while two films sat in Videos,
//! which is the same fault wearing the fix: the shelf that was added to answer
//! *what have I got* was behind the road the empty folder did not take. So the
//! second of them puts the film one folder further in than the one the panel is
//! handed, and asks for it by name.

use console_operating_system_atomic_writes::LocalFiles;
use console_core_iteration::reject::*;
use std::error::Error;
use std::path::PathBuf;

use console_core_never::Never;
use console_panel_user_interface::description::{Description, Heading, Offers, Output, Standing};
use console_test_stages::panels::{
  Panel, a_way_out_is_drawn, every_mark_reachable, every_offer_answered, one_mark_for_one_subject,
};

type Rule = fn(&Description) -> Result<(), console_test_stages::Error>;

fn a_picture(named: &str) -> Result<PathBuf, Box<dyn Error>> {
  let here = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
    console_operating_system_temporary_directories::fresh(&format!("viewer-a-finger-{named}")),
  )?;
  let at = here.join("beach.png");
  let bytes = [
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44,
    0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90,
    0x77, 0x53, 0xde, 0x00, 0x00, 0x00, 0x0c, 0x49, 0x44, 0x41, 0x54, 0x08, 0xd7, 0x63, 0xf8,
    0xcf, 0xc0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xdd, 0x8d, 0xb0, 0x00, 0x00, 0x00,
    0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
  ];

  LocalFiles::run(console_operating_system_atomic_writes::whole(&at, &bytes))?;

  Ok(at)
}

fn argument(at: &std::path::Path) -> Result<&str, Box<dyn Error>> {
  at.to_str()
    .ok_or_else(|| Box::<dyn Error>::from("the fixture path should be text"))
}

fn describe(arguments: &[&str]) -> Result<Vec<Description>, console_test_stages::Error> {
  let Ok(mut panel) = Panel::opening("console-application-media-viewer", arguments);

  panel.descriptions()
}

const WAKE: &str = "F24";

fn holds(every: &[Description], rule: Rule) -> Result<(), console_test_stages::Error> {
  for card in every {
    rule(card)?;
  }

  Ok(())
}

fn holds_somewhere(every: &[Description], rule: Rule) -> Result<(), Box<dyn Error>> {
  let mut why = None;

  for card in every {
    match rule(card) {
      Ok(()) => return Ok(()),
      Err(said) => why = Some(said),
    }
  }

  match why {
    Some(said) => Err(Box::from(format!(
      "in none of the {} draws: {said}",
      every.len()
    ))),
    None => Err(Box::from("the card drew nothing at all")),
  }
}

fn says_anywhere(every: &[Description], said: &str) -> Result<Found, Never> {
  let anywhere = every
    .iter()
    .flat_map(|card| card.lines.iter())
    .any(|line| line.says.contains(said));

  Ok(Found::from(anywhere))
}

#[derive(Debug, PartialEq, Eq)]
enum Found {
  Yes,
  No,
}

#[test]
#[ignore = "run just test e2e-panels in a disposable NixOS VM"]
fn the_card_a_hand_is_given() -> Result<(), Box<dyn Error>> {
  let every = prepare_every()?;
  holds(&every, every_mark_reachable)?;
  holds_somewhere(&every, one_mark_for_one_subject)?;
  holds_somewhere(&every, a_way_out_is_drawn)?;

  Ok(())
}

#[cfg(test)]
fn prepare_every() -> Result<Vec<Description>, Box<dyn Error>> {
  let at = a_picture("hand")?;
  let path = argument(&at)?;
  let every = describe(&[path])?;

  holds(&every, every_offer_answered)?;
  Ok(every)
}

#[test]
#[ignore = "run just test e2e-panels in a disposable NixOS VM"]
fn a_picture_opened_over_the_whole_screen_can_still_be_left() -> Result<(), Box<dyn Error>> {
  let mut panel = prepare_panel()?;

  let every = panel.descriptions()?;

  let out: Vec<Description> = every
    .iter()
    .reject(|card| card.out != Output::Yes)
    .cloned()
    .collect();

  assert!(
    !out.is_empty(),
    "A on the picture never opened it out; the card drew {} times",
    every.len()
  );

  holds(&out, every_mark_reachable)?;
  holds_somewhere(&out, a_way_out_is_drawn)?;

  Ok(())
}

#[cfg(test)]
fn prepare_panel() -> Result<Panel, Box<dyn Error>> {
  let at = a_picture("whole-screen")?;
  let path = argument(&at)?;
  let Ok(mut panel) = Panel::opening("console-application-media-viewer", &[path]);

  panel.key(WAKE)?;
  panel.key("space")?;
  Ok(panel)
}

#[test]
#[ignore = "run just test e2e-panels in a disposable NixOS VM"]
fn every_row_of_the_media_page_offers_what_else_there_is_to_do_with_it()
-> Result<(), Box<dyn Error>> {
  let at = a_picture("media-page")?;
  let folder = at.parent().ok_or("the picture was made in no folder")?;
  let path = argument(folder)?;
  let Ok(mut panel) = Panel::opening("console-application-media-viewer", &[path]);

  panel.key(WAKE)?;
  panel.key("Page_Down")?;

  check_panel(&mut panel)
}

#[cfg(test)]
fn check_panel(panel: &mut Panel) -> Result<(), Box<dyn Error>> {
  let every = panel.descriptions()?;

  let media: Vec<&Description> = every.iter().reject(|card| card.tab != "Media").collect();

  assert!(
    !media.is_empty(),
    "the shoulder never reached the Media page; the card drew {} times",
    every.len()
  );

  let Ok(offered) = check_offers(&media);
  assert_eq!(
    offered,
    Found::Yes,
    "no complete set of offers in {} draws",
    media.len()
  );

  for card in &media {
    every_offer_answered(card)?;
    every_mark_reachable(card)?;
  }

  Ok(())
}

fn check_offers(media: &[&Description]) -> Result<Found, Never> {
  let offered = media.iter().any(|card| {
    let mut stood = card.lines.iter().reject(|line| line.heading != Heading::No);

    match stood.next() {
      Some(first) => std::iter::once(first)
        .chain(stood)
        .all(|line| line.offers == Offers::Yes),
      None => false,
    }
  });

  Ok(Found::from(offered))
}

#[test]
#[ignore = "run just test e2e-panels in a disposable NixOS VM"]
fn right_off_a_row_stands_on_what_else_it_offers() -> Result<(), Box<dyn Error>> {
  let mut panel = check_a_picture()?;

  for key in ["Down", "Right"] {
    panel.key(key)?;
  }

  let every = panel.descriptions()?;

  let beside = every
    .iter()
    .flat_map(|card| card.lines.iter())
    .any(|line| line.standing == Standing::Beside);

  assert!(
    beside,
    "right off a row never reached what else it offers; the card drew {} times",
    every.len()
  );

  Ok(())
}

#[cfg(test)]
fn check_a_picture() -> Result<Panel, Box<dyn Error>> {
  let at = a_picture("right-off")?;
  let folder = at.parent().ok_or("the picture was made in no folder")?;
  let path = argument(folder)?;
  let Ok(mut panel) = Panel::opening("console-application-media-viewer", &[path]);

  panel.key(WAKE)?;
  panel.key("Page_Down")?;
  Ok(panel)
}

#[test]
#[ignore = "run just test e2e-panels in a disposable NixOS VM"]
fn a_folder_with_nothing_to_show_opens_and_says_so() -> Result<(), Box<dyn Error>> {
  let here = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
    console_operating_system_temporary_directories::fresh("viewer-nothing"),
  )?;
  let path = argument(&here)?;
  let every = describe(&[path])?;

  assert!(
    !every.is_empty(),
    "the viewer drew no card at all for a folder with no picture and no film in it"
  );

  let Ok(said) = says_anywhere(&every, "No Pictures or Videos");

  assert_eq!(
    said,
    Found::Yes,
    "the card came up with nothing anywhere and in none of its {} draws said so",
    every.len()
  );

  holds(&every, every_mark_reachable)?;
  holds_somewhere(&every, a_way_out_is_drawn)?;

  Ok(())
}

fn a_folder_with_the_film_further_in() -> Result<PathBuf, Box<dyn Error>> {
  let here = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
    console_operating_system_temporary_directories::fresh("viewer-further"),
  )?;

  LocalFiles::run(console_operating_system_atomic_writes::whole_with_folders(
    &here.join("last summer").join("holiday.mkv"),
    &[],
  ))?;

  Ok(here)
}

#[test]
#[ignore = "run just test e2e-panels in a disposable NixOS VM"]
fn a_folder_holding_nothing_itself_opens_on_what_the_shelf_found() -> Result<(), Box<dyn Error>> {
  let here = a_folder_with_the_film_further_in()?;
  let path = argument(&here)?;
  let Ok(mut panel) = Panel::opening("console-application-media-viewer", &[path]);

  panel.key(WAKE)?;
  let every = panel.descriptions()?;

  assert!(!every.is_empty(), "the viewer drew no card at all");

  let Ok(gave_up) = says_anywhere(&every, "No Pictures or Videos");

  assert_eq!(
    gave_up,
    Found::No,
    "the folder it was handed held nothing itself and it said the device had nothing, \
         with a film one folder further in"
  );

  let Ok(found) = says_anywhere(&every, "holiday.mkv");

  assert_eq!(
    found,
    Found::Yes,
    "the shelf never named the one film there is; it drew {} times",
    every.len()
  );

  Ok(())
}

impl From<bool> for Found {
  fn from(anywhere: bool) -> Self {
    match anywhere {
      true => Self::Yes,
      false => Self::No,
    }
  }
}
