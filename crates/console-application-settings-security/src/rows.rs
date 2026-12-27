use console_application_settings_controls::rows::{OFF, ON, choices, turned};
use console_core_controls::Switch;
use console_core_never::Never;

use console_lock_screen::{LockScreen, Method};
use console_login_window::stored_pattern::{PatternStoreError, StoredPattern};
use console_panel_user_interface::page::{Aside, Handler, Row};
use console_response_times::measuring::Measuring;

use crate::enrollment::Enrollment;

const LOCK_SCREEN: &str = "Lock Screen";

pub fn lock_screen(chosen: LockScreen) -> Result<Row, Never> {
  lock_screen_with::<console_application_settings_controls::Linux>(chosen)
}

pub fn lock_screen_with<P: crate::Security>(chosen: LockScreen) -> Result<Row, Never> {
  lock_switch_with::<P>(LOCK_SCREEN, chosen, P::choose_lock)
}

pub fn lock_switch(
  label: &str,
  chosen: LockScreen,
  save: fn(LockScreen) -> Result<(), Never>,
) -> Result<Row, Never> {
  lock_switch_with::<console_application_settings_controls::Linux>(label, chosen, save)
}

pub fn lock_switch_with<P: crate::LockTiming>(
  label: &str,
  chosen: LockScreen,
  save: fn(LockScreen) -> Result<(), Never>,
) -> Result<Row, Never> {
  let state = match chosen {
    LockScreen::On => Switch::On,
    LockScreen::Off => Switch::Off,
  };
  let Ok(turning) = Handler::and_stay(move |showing| {
    let Ok(turned) = chosen.flipped();
    let Ok(()) = save(turned);

    let Ok(()) = P::apply_timing(showing);
  });

  turned(label, state, turning)
}

pub use crate::linux::apply_lock_timing;

fn unlock_method<P: crate::Security>(preferred: Option<Method>) -> Result<Row, Never> {
  const OPTIONS: [Option<Method>; 4] = [
    None,
    Some(Method::Fingerprint),
    Some(Method::Pattern),
    Some(Method::Password),
  ];
  let Ok(chosen) = console_core_number_conversion::fitted::<_, u32>(
    match OPTIONS.iter().position(|method| *method == preferred) {
      ::core::option::Option::Some(present) => present,
      ::core::option::Option::None => 0,
    },
  );
  let labels = OPTIONS
    .into_iter()
    .map(|method| {
      let Ok(label) = method.map_or(Ok("Automatic"), |choice| choice.label());
      label.to_owned()
    })
    .collect();
  let Ok(control) = choices(labels, chosen, |showing, which| {
    let Ok(index) = console_core_number_conversion::index(which);

    {
      match OPTIONS.get(index) {
        Some(method) => {
          let Ok(()) = P::prefer(*method);
          let Ok(()) = P::apply_timing(showing);
        }
        ::core::option::Option::None => {}
      };
    }
  });
  Row::picking("Default Unlock Method", control)
}

const LOGIN_PATTERN: &str = "Login Pattern";

const TURN_OFF_LOGIN_PATTERN: &str = "Turn Off Login Pattern";

fn login_rows<P: crate::Security>(
  stored: Result<StoredPattern, PatternStoreError>,
) -> Result<Vec<Row>, Never> {
  let Ok((chooses, forgets)) = P::pattern_actions();

  match stored {
    Ok(StoredPattern::Hash(_)) => {
      let Ok(change) = Row::new(LOGIN_PATTERN, Aside(ON), chooses);
      let Ok(off) = Row::new(TURN_OFF_LOGIN_PATTERN, Aside(""), forgets);

      Ok(vec![change, off])
    }
    Ok(StoredPattern::Absent) => {
      let Ok(set) = Row::new(LOGIN_PATTERN, Aside(OFF), chooses);

      Ok(vec![set])
    }
    Err(why) => {
      let Ok(unread) = Row::new(LOGIN_PATTERN, Aside(&why.to_string()), chooses);

      Ok(vec![unread])
    }
  }
}

const MEASUREMENTS: &str = "Measurements";

pub fn measurements(measuring: Measuring) -> Result<Row, Never> {
  measurements_with::<console_application_settings_controls::Linux>(measuring)
}

pub fn measurements_with<P: crate::Security>(measuring: Measuring) -> Result<Row, Never> {
  let state = match measuring {
    Measuring::On => Switch::On,
    Measuring::Off => Switch::Off,
  };
  let Ok(turning) = Handler::and_stay(move |showing| {
    let Ok(turned) = measuring.flipped();
    let Ok(()) = P::measure(turned);

    showing.refresh();
  });

  turned(MEASUREMENTS, state, turning)
}

pub(super) fn security_rows<P: crate::Security>(
  enrollment: &Enrollment,
) -> Result<Vec<Row>, Never> {
  let Ok(pattern) = P::pattern();
  let Ok(preferred) = P::preferred();
  let Ok(chosen) = P::lock(&pattern, preferred);
  let Ok(lock) = lock_screen_with::<P>(chosen);
  let Ok(method) = unlock_method::<P>(preferred);
  let Ok(pattern_rows) = login_rows::<P>(pattern);
  let Ok(fingerprint) = enrollment.row::<P>();
  let Ok(password) = P::password();
  let Ok(measuring) = P::measurements();
  let Ok(switch) = measurements_with::<P>(measuring);

  let mut rows = vec![lock, method];
  rows.extend(pattern_rows);
  rows.extend([fingerprint, password, switch]);
  let Ok(permissions) = P::permissions();
  rows.extend(permissions);

  Ok(rows)
}
