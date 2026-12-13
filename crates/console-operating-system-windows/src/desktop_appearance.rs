//! The user's app color mode and Windows UISettings accent.

use std::path::PathBuf;

use console_core_color::palette::Appearance;
use console_core_external_programs::{Effect, LocalPrograms, Program, Programs, capture_text};
use console_core_never::Never;

const SYSTEM_POWERSHELL: &str = "System32/WindowsPowerShell/v1.0";

const APPEARANCE: &str = r#"
$mode = (Get-ItemProperty -LiteralPath 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize' -Name AppsUseLightTheme -ErrorAction SilentlyContinue).AppsUseLightTheme
$scheme = switch ($mode) { 0 { 'dark' } 1 { 'light' } default { '' } }
$accent = ''
try {
  $settings = [Windows.UI.ViewManagement.UISettings,Windows.UI.ViewManagement,ContentType=WindowsRuntime]::new()
  $color = $settings.GetColorValue('Accent')
  $accent = '{0:x2}{1:x2}{2:x2}' -f $color.R, $color.G, $color.B
  if ($scheme -eq '') {
    $foreground = $settings.GetColorValue('Foreground')
    if ((5 * $foreground.G + 2 * $foreground.R + $foreground.B) -gt (8 * 128)) {
      $scheme = 'dark'
    } else {
      $scheme = 'light'
    }
  }
} catch {
  # The registry setting still applies if Windows UISettings is unavailable.
}
[Console]::WriteLine($scheme)
[Console]::WriteLine($accent)
"#;

pub fn local() -> Result<Appearance, Never> {
  #[cfg_attr(
    dylint_lib = "explicit026_env_read_once",
    expect(
      explicit026_env_read_once,
      reason = "the Windows provider owns SystemRoot when locating Windows PowerShell, and uses the bundled appearance when the system directory is unavailable"
    )
  )]
  let system_root = std::env::var_os("SystemRoot").map(PathBuf::from);

  LocalPrograms::run(preferred(system_root))
}

#[must_use]
pub fn preferred<Dependency: Programs>(
  system_root: Option<PathBuf>,
) -> impl Effect<Appearance, Never, Dependency> {
  |programs: &mut Dependency| {
    let root = match system_root {
      Some(path) => path,
      None => return Ok(Appearance::default()),
    };
    let Ok(mut command) = Program::WindowsPowerShell.command_from(&root.join(SYSTEM_POWERSHELL));
    command.args([
      "-NoLogo",
      "-NoProfile",
      "-NonInteractive",
      "-Command",
      APPEARANCE,
    ]);
    let captured = capture_text(command).run(programs);

    match captured {
      Ok(report) => Appearance::from_report(&report),
      Err(fault) => {
        console_core_logging::debug!("Desktop appearance via Windows UISettings: {fault}");
        Ok(Appearance::default())
      }
    }
  }
}
