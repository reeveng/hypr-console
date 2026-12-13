use console_core_never::Never;
use unicode_script::Script;

pub const fn common() -> Result<&'static [&'static str], Never> {
  Ok(&[])
}

pub const fn forbidden() -> Result<&'static [&'static str], Never> {
  Ok(&[])
}

pub const fn for_script(
  _script: Script,
  _locale: &str,
) -> Result<&'static [&'static str], Never> {
  Ok(&[])
}
