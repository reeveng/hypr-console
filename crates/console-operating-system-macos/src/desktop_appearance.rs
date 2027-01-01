//! The user's effective macOS appearance and accent color.

use console_core_color::palette::Appearance;
use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::{Effect, LocalPrograms, Program, Programs, capture_text};
use console_core_never::Never;

const APPEARANCE: &str = r#"
ObjC.import('AppKit');

function run() {
  let scheme = '';
  let accent = '';
  try {
    const name = ObjC.unwrap($.NSApplication.sharedApplication.effectiveAppearance.name);
    scheme = name.endsWith('DarkAqua') ? 'dark' : 'light';
  } catch (error) {
    const name = ObjC.unwrap($.NSUserDefaults.standardUserDefaults.stringForKey('AppleInterfaceStyle'));
    scheme = name === 'Dark' ? 'dark' : 'light';
  }
  try {
    const color = $.NSColor.controlAccentColor.colorUsingColorSpace($.NSColorSpace.sRGBColorSpace);
    const channels = [color.redComponent, color.greenComponent, color.blueComponent];
    if (channels.every(value => Number.isFinite(value) && value >= 0 && value <= 1)) {
      accent = channels.map(value => ('0' + Math.round(255 * value).toString(16)).slice(-2)).join('');
    }
  } catch (error) {
    // Older versions of macOS leave the accent unset.
  }
  return scheme + '\n' + accent;
}
"#;

pub fn local() -> Result<Appearance, Never> {
  LocalPrograms::run(preferred())
}

#[must_use]
fn preferred<Dependency: Programs>() -> impl Effect<Appearance, Never, Dependency> {
  |programs: &mut Dependency| {
    let Ok(mut command) = Program::Osascript.command();
    command.args(["-l", "JavaScript", "-e", APPEARANCE]);
    let captured = capture_text(command).run(programs);

    match captured {
      Ok(report) => Appearance::from_report(&report),
      Err(fault) => {
        console_core_logging::debug!("Desktop appearance via macOS AppKit: {fault}");
        Ok(Appearance::default())
      }
    }
  }
}
