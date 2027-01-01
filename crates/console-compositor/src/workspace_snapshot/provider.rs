//! A connection pins its protocol and request endpoint for the full generation.
use super::{Error, QueryPlan, Snapshot, hyprland_capture};
use crate::{
  Effect,
  native::{self, Shell, WorkspaceUpdate},
  socket,
};
use console_core_arithmetic::WithinLimitsAdd;
use console_core_never::Never;
use console_core_number_conversion::fixed_index;
use console_operating_system_waiting::clock::SystemMonotonicClock;
use std::{cmp::Ordering, io, os::unix::net::UnixStream, path::PathBuf};

const INPUT_BYTES: u64 = 16 << 10;

#[derive(Clone)]
pub enum Provider {
  Console(PathBuf),
  Hyprland(PathBuf),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Modification {
  Yes,
  No,
}

impl Provider {
  pub fn session<C: socket::Connection>() -> impl Effect<Self, socket::Unplaced, C> {
    |connection: &mut C| match connection.native_control() {
      Ok(Some(at)) => Ok(Self::Console(at)),
      Ok(None) => socket::socket(socket::Socket::Requests)
        .run(connection)
        .map(Self::Hyprland),
    }
  }

  /// The Console stream sends its initial version byte on admission.
  pub fn initial(&self) -> Result<WorkspaceUpdate, Never> {
    Ok(match self {
      Self::Console(_) => WorkspaceUpdate::Pending,
      Self::Hyprland(_) => WorkspaceUpdate::Modified,
    })
  }

  pub fn update(&self, stream: &UnixStream, frame: &mut Vec<u8>) -> io::Result<WorkspaceUpdate> {
    match self {
      Self::Console(_) => native::run_shared(native::read_update(), stream),
      Self::Hyprland(_) => read_lines(stream, frame),
    }
  }

  /// A native capture retains the original bounded reply for legacy subscribers.
  pub fn capture<C: socket::Connection>(
    &self,
  ) -> impl Effect<(Snapshot, Option<Shell>), Error, C> {
    move |connection: &mut C| match self {
      Self::Console(endpoint) => {
        let (snapshot, _, shell) = super::native_capture(&SystemMonotonicClock, endpoint)?;
        Ok((snapshot, Some(shell)))
      }
      Self::Hyprland(at) => {
        let (snapshot, _) =
          hyprland_capture(at, QueryPlan::Batch, &SystemMonotonicClock, connection)?;
        Ok((snapshot, None))
      }
    }
  }
}

fn read_lines(stream: &UnixStream, frame: &mut Vec<u8>) -> io::Result<WorkspaceUpdate> {
  use console_operating_system::{run_shared, unix_stream};
  let mut buffer = [0; 8192];
  match run_shared(unix_stream::read_available(&mut buffer), stream) {
    Ok([]) => Ok(WorkspaceUpdate::Disconnected),
    Ok(bytes) => Ok(match changed(frame, bytes)? {
      Modification::Yes => WorkspaceUpdate::Modified,
      Modification::No => WorkspaceUpdate::Pending,
    }),
    Err(fault)
      if matches!(
        fault.kind(),
        io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
      ) =>
    {
      Ok(WorkspaceUpdate::Pending)
    }
    Err(fault) => Err(fault),
  }
}

fn changed(frame: &mut Vec<u8>, bytes: &[u8]) -> io::Result<Modification> {
  let mut update = Modification::No;

  for part in bytes.split_inclusive(|byte| *byte == b'\n') {
    let Ok(total) = fixed_index(frame.len().within_limits_add(part.len()));

    match total.cmp(&INPUT_BYTES) {
      Ordering::Greater => {
        return Err(io::Error::new(
          io::ErrorKind::InvalidData,
          "compositor event too large",
        ));
      }
      Ordering::Less | Ordering::Equal => frame.extend_from_slice(part),
    }

    match part.last() {
      Some(b'\n') => {
        let Ok(()) = changed_for_part(frame, &mut update);
      }
      Some(_) | None => {}
    }
  }

  Ok(update)
}

fn changed_for_part(
  frame: &mut Vec<u8>,
  update: &mut Modification,
) -> core::result::Result<(), Never> {
  let Ok(observed) = event_changed(frame);
  *update = match (*update, observed) {
    (Modification::Yes, _) | (_, Modification::Yes) => Modification::Yes,
    (Modification::No, Modification::No) => Modification::No,
  };
  frame.clear();
  Ok(())
}

fn event_changed(frame: &[u8]) -> Result<Modification, Never> {
  let word = frame.split(|byte| *byte == b'>').next();

  Ok(match word {
    Some(
      b"activewindowv2"
      | b"openlayer"
      | b"closelayer"
      | b"workspacev2"
      | b"focusedmon"
      | b"createworkspacev2"
      | b"destroyworkspacev2"
      | b"moveworkspacev2"
      | b"renameworkspace"
      | b"activespecial"
      | b"openwindow"
      | b"closewindow"
      | b"movewindowv2"
      | b"windowtitlev2"
      | b"pin"
      | b"changefloatingmode"
      | b"fullscreen"
      | b"monitoraddedv2"
      | b"monitorremovedv2"
      | b"configreloaded",
    ) => Modification::Yes,
    Some(_) | None => Modification::No,
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::io::Write;

  #[test]
  fn console_checks_every_version_even_with_a_custom_endpoint() -> io::Result<()> {
    let source = Provider::Console(PathBuf::from("custom"));
    let (reader, mut writer) = UnixStream::pair()?;
    reader.set_nonblocking(true)?;
    let mut frame = Vec::new();
    assert!(matches!(source.initial(), Ok(WorkspaceUpdate::Pending)));
    writer.write_all(&[1, 1])?;
    assert!(matches!(
      source.update(&reader, &mut frame),
      Ok(WorkspaceUpdate::Modified)
    ));
    writer.write_all(&[1, 2, 1])?;
    assert!(
      matches!(source.update(&reader, &mut frame), Err(fault) if fault.kind() == io::ErrorKind::InvalidData)
    );
    drop(writer);
    assert!(matches!(
      source.update(&reader, &mut frame),
      Ok(WorkspaceUpdate::Disconnected)
    ));
    Ok(())
  }

  #[test]
  fn focus_alone_invalidates_the_snapshot() -> io::Result<()> {
    assert_eq!(
      changed(&mut Vec::new(), b"activewindowv2>>abc\n")?,
      Modification::Yes
    );
    Ok(())
  }

  #[test]
  fn a_split_compositor_event_is_consumed_once() -> io::Result<()> {
    let mut partial = Vec::new();
    let first = changed(&mut partial, b"work")?;
    assert_eq!(first, Modification::No);
    let second = changed(&mut partial, b"spacev2>>2,terminal\n")?;
    assert_eq!(second, Modification::Yes);
    assert_eq!(
      changed(&mut partial, b"openlayer>>bar\n")?,
      Modification::Yes
    );
    assert!(partial.is_empty());

    Ok(())
  }
}
