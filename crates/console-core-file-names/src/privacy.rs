//! A folder selection never includes hidden entries or credential names.
//! Classify the original bytes so a non-UTF-8 suffix cannot hide a match.

use console_core_never::Never;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Visibility {
  Hidden,
  Visible,
}

impl From<bool> for Visibility {
  fn from(hidden: bool) -> Self {
    match hidden {
      true => Self::Hidden,
      false => Self::Visible,
    }
  }
}

impl Visibility {
  pub fn of(path: &[u8]) -> Result<Self, Never> {
    for name in path.split(|byte| *byte == b'/') {
      let Ok(class) = Self::component(name);

      match class {
        Self::Hidden => return Ok(Self::Hidden),
        Self::Visible => {}
      }
    }

    Ok(Self::Visible)
  }

  fn component(name: &[u8]) -> Result<Self, Never> {
    const PRIVATE: &[&[u8]] = &[
      b"id_rsa",
      b"id_dsa",
      b"id_ecdsa",
      b"id_ed25519",
      b"credentials",
      b"credentials.json",
      b"secrets.json",
      b"secrets.yaml",
      b"secrets.yml",
      b"auth.json",
      b"token.json",
      b"keyring",
      b"keyrings",
    ];
    let hidden = match name {
      [b'.', ..] => true,
      _ => match PRIVATE
        .iter()
        .find(|private| name.eq_ignore_ascii_case(private))
      {
        Some(_private) => true,
        None => name.split(|byte| *byte == b'.').skip(1).any(|extension| {
          [b"env".as_slice(), b"pem", b"key", b"p12", b"pfx", b"kdbx"]
            .iter()
            .any(|suffix| extension.eq_ignore_ascii_case(suffix))
        }),
      },
    };
    Ok(Self::from(hidden))
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn secrets_do_not_come_with_the_parent_directory() {
    for path in [
      b".env".as_slice(),
      b"app/.env.local",
      b"app/.ENV.production",
      b"/x/client.EnV",
      b"db.ENV.backup",
      b"project/.ssh/config",
      b"private.PEM",
      b"credentials.json",
      b"db.key",
      b".env.\xff",
      b"project/../notes",
      b"repo/.git/config",
    ] {
      assert_eq!(Visibility::of(path), Ok(Visibility::Hidden));
    }

    for path in [
      "env.rs",
      "app/environment.txt",
      "/data/example.envelope",
      "work/report.pdf",
    ] {
      assert_eq!(Visibility::of(path.as_bytes()), Ok(Visibility::Visible));
    }
  }
}
