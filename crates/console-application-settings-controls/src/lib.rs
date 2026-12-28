use console_core_never::Never;

pub mod level;
pub mod rows;
pub mod words;

#[derive(Clone, Copy, Default)]
pub struct Linux;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Reading {
  Fresh,
  Cached,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Freshness {
  Preview,
  Current,
  Unavailable,
}

impl Reading {
  pub fn snapshot<T>(
    self,
    service: &str,
    read: impl FnOnce() -> std::io::Result<T>,
    cached: impl FnOnce() -> Result<T, Never>,
  ) -> Result<(Freshness, T), Never> {
    let status = match self {
      Self::Cached => Freshness::Preview,
      Self::Fresh => match read() {
        Ok(value) => return Ok((Freshness::Current, value)),
        Err(fault) => {
          console_core_logging::warn!("could not read {service}: {fault}");
          Freshness::Unavailable
        }
      },
    };
    let Ok(previous) = cached();

    Ok((status, previous))
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::io;

  #[test]
  fn preview_timeout_and_recovery_keep_empty_success_distinct_from_failure() {
    let saved = || Ok("Office");
    assert_eq!(
      Reading::Cached.snapshot("Wi-Fi", || Ok("live"), saved),
      Ok((Freshness::Preview, "Office"))
    );
    assert_eq!(
      Reading::Fresh.snapshot(
        "Wi-Fi",
        || Err(io::Error::from(io::ErrorKind::TimedOut)),
        saved
      ),
      Ok((Freshness::Unavailable, "Office"))
    );
    assert_eq!(
      Reading::Fresh.snapshot("Wi-Fi", || Ok(""), saved),
      Ok((Freshness::Current, ""))
    );
  }

  #[test]
  fn unavailable_devices_offer_retry_and_keep_previous_names_read_only() {
    let Ok(shown) = rows::unavailable("Bluetooth", ["Headset".to_owned()]);
    let mut items = shown.iter();
    let status = items.next();
    assert_eq!(status.map(|row| row.aside.as_str()), Some("Retry"));
    assert!(status.is_some_and(|row| row.does.is_some()));
    let device = items.next();
    assert_eq!(device.map(|row| row.says.as_str()), Some("Headset"));
    assert_eq!(device.map(|row| row.aside.as_str()), Some("Last seen"));
    assert!(device.is_some_and(|row| matches!((&row.does, &row.level), (None, None))));

    let Ok(cold) = rows::unavailable("Wi-Fi", []);
    assert_eq!(cold.len(), 1);
    assert_eq!(
      cold.first().map(|row| row.says.as_str()),
      Some("Wi-Fi unavailable")
    );
  }
}
