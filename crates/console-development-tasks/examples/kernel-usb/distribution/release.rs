//! Only a verified, anonymous template may enter the offline generation registry.
use super::*;
use console_core_computer_concepts::Equality;
use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::{Program, command_for};
use console_core_iteration::{Reject, RejectSome};
use console_core_number_conversion::fixed_index;
use console_operating_system_processes::commands::CaptureBudget;
use console_repository::distribution::{
  CONSOLE_OS, GENERATION, RELEASE_API, RELEASE_DIRECTORY, REPOSITORY, TAG_PREFIX,
};
use serde_json::value::RawValue;
use std::collections::BTreeMap;

const ARCHIVE: &str = CONSOLE_OS.archive;
const MAX_ARCHIVE: u64 = 34 * 1024 * 1024;

fn capture(command: &mut Command, limit: u64) -> Result<Vec<u8>> {
  let budget = CaptureBudget {
    time: Duration::from_secs(180),
    stdout_bytes: limit,
    stderr_bytes: 64 * 1024,
  };
  let output = console_operating_system_processes::Effect::run(capture_command(budget), command)?;

  match output.status.code() {
    Some(0) => Ok(output.stdout),
    Some(_) | None => {
      let diagnostic = String::from_utf8(output.stderr)
        .map_err(|error| format!("{command:?} failed with {}: {error}", output.status))?;
      Err(format!("{command:?} failed: {diagnostic}").into())
    }
  }
}

pub(super) fn package(path: &Path) -> Result<()> {
  image::build(path, GENERATION)?;
  let _lock = lock(&Path::new(OUT).join("image.lock"))?;
  let data = disk::template(path)?;
  image::audit_bytes(&data)?;
  let Ok(mut gzip) = command_for("gzip");
  let bytes = capture(gzip.args(["--no-name", "--stdout"]).arg(path), MAX_ARCHIVE)?;
  let decoded = unpack(&bytes)?;
  (decoded == data)
    .then_some(())
    .ok_or("ConsoleOS archive failed readback")?;
  let directory = Path::new(RELEASE_DIRECTORY);
  LocalFiles::run(filesystem::create_folders(directory))?;
  let output = directory.join(ARCHIVE);
  LocalFiles::run(whole(&output, &bytes))?;
  println!("{}", output.display());
  Ok(())
}

fn unpack(bytes: &[u8]) -> Result<Vec<u8>> {
  let data = console_core_deflate::gzip::decode_first(bytes, disk::LENGTH)
    .map_err(|error| format!("invalid ConsoleOS archive: {error:?}"))?;
  disk::validate_template(&data)?;
  Ok(data)
}

struct Release {
  tag: String,
  digest: String,
  size: u64,
}

fn version(tag: &str) -> Result<()> {
  let invalid = "invalid Console release tag";
  let digits_only = tag.strip_prefix(TAG_PREFIX).ok_or(invalid)?;
  let mut parts = digits_only.split('.');

  for _ in 0..3 {
    let digits = parts.next().ok_or(invalid)?;
    let number: u32 = digits.parse()?;
    (digits == number.to_string())
      .then_some(())
      .ok_or(invalid)?;
  }

  parts
    .next()
    .is_none()
    .then_some(())
    .ok_or_else(|| invalid.into())
}

type Fields<'a> = BTreeMap<String, &'a RawValue>;

fn select(bytes: &[u8]) -> Result<Release> {
  let metadata: Fields<'_> = serde_json::from_slice(bytes)?;
  let tag = stable_tag(&metadata)?;
  let assets = metadata.get("assets").ok_or("missing release assets")?;
  let candidates: Vec<&RawValue> = serde_json::from_str(assets.get())?;
  let image = image_asset(&candidates)?;
  image_release(tag, &image)
}

fn stable_tag(metadata: &Fields<'_>) -> Result<String> {
  let flag = |name: &str| metadata.get(name).map(|field| field.get());

  match (flag("immutable"), flag("draft"), flag("prerelease")) {
    (Some("true"), Some("false"), Some("false")) => {}
    _ => return Err("expected an immutable, stable GitHub release".into()),
  }

  let raw = metadata.get("tag_name").ok_or("missing release tag")?;
  let tag: String = serde_json::from_str(raw.get())?;
  version(&tag)?;
  Ok(tag)
}

fn image_asset<'a>(assets: &[&'a RawValue]) -> Result<Fields<'a>> {
  let mut found = None;

  for object in assets.iter().reject(|value| !value.get().starts_with('{')) {
    let asset: Fields<'a> = serde_json::from_str(object.get())?;
    let name = text_field(&asset, "name")?;
    let state = text_field(&asset, "state")?;

    match (name.as_deref(), state.as_deref()) {
      (Some(ARCHIVE), Some("uploaded")) => {
        found
          .replace(asset)
          .is_none()
          .then_some(())
          .ok_or("ambiguous ConsoleOS release")?;
      }
      _ => {}
    }
  }

  found.ok_or_else(|| Failure::from("no ConsoleOS image in this release"))
}

fn text_field(asset: &Fields<'_>, field: &str) -> Result<Option<String>> {
  let text = asset
    .get(field)
    .reject(|raw| !raw.get().starts_with('"'))
    .map(|raw| serde_json::from_str(raw.get()))
    .transpose()?;
  Ok(text)
}

fn image_release(tag: String, asset: &Fields<'_>) -> Result<Release> {
  let size_field = asset.get("size").ok_or("missing ConsoleOS archive size")?;
  let size: u64 = serde_json::from_str(size_field.get())?;
  (1..=MAX_ARCHIVE)
    .contains(&size)
    .then_some(())
    .ok_or("invalid ConsoleOS archive size")?;
  let hash = text_field(asset, "digest")?;
  let digest = hash
    .as_deref()
    .and_then(|value| value.strip_prefix("sha256:"))
    .reject(|value| value.len() != 64)
    .reject(|value| !value.bytes().all(|byte| byte.is_ascii_hexdigit()))
    .ok_or("invalid ConsoleOS archive digest")?;
  Ok(Release {
    tag,
    digest: digest.to_owned(),
    size,
  })
}

fn download(url: &str, limit: u64) -> Result<Vec<u8>> {
  let Ok(mut curl) = Program::Curl.command();
  capture(
    curl
      .args([
        "--disable",
        "--silent",
        "--show-error",
        "--fail",
        "--location",
        "--proto",
        "=https",
        "--proto-redir",
        "=https",
        "--max-redirs",
        "5",
        "--connect-timeout",
        "15",
        "--max-time",
        "150",
        "--max-filesize",
      ])
      .arg(limit.to_string())
      .arg(url),
    limit,
  )
}

fn verified(release: &Release, bytes: &[u8]) -> Result<Vec<u8>> {
  let Ok(actual) = digest(bytes);
  let Ok(size) = fixed_index(bytes.len());

  match Equality::from((size, actual.as_str()) == (release.size, release.digest.as_str())) {
    Equality::Equal => unpack(bytes),
    Equality::Unequal => Err("archive does not match the GitHub release".into()),
  }
}

pub(super) fn update() -> Result<()> {
  let bytes = download(&format!("{RELEASE_API}/latest"), 1_048_576)?;
  let release = select(&bytes)?;
  let url = format!("{REPOSITORY}/releases/download/{}/{ARCHIVE}", release.tag);
  println!("Downloading {} for ConsoleOS", release.tag);
  let archive = download(&url, release.size)?;
  let data = verified(&release, &archive)?;
  image::audit_bytes(&data)?;
  disk::install_release(Path::new(OUT), data)?;
  println!("ConsoleOS {} ready", release.tag);
  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;

  fn metadata() -> Value {
    json!({
      "tag_name": "console-v1.2.3", "immutable": true, "draft": false, "prerelease": false,
      "assets": [
        {"name": console_repository::distribution::LINUX.archive, "state": "uploaded"},
        {"name": ARCHIVE, "state": "uploaded", "digest": format!("sha256:{}", "a".repeat(64)), "size": 3}
      ]
    })
  }

  #[test]
  fn ignores_unrelated_assets_and_requires_an_uploaded_image() -> Result<()> {
    let mut response = metadata();
    let assets = response
      .get_mut("assets")
      .and_then(Value::as_array_mut)
      .ok_or("assets")?;
    assets.extend([
      Value::Null,
      json!({"name": 42}),
      json!({"name": ARCHIVE, "state": "pending"}),
    ]);
    let release = select(response.to_string().as_bytes())?;
    assert_eq!(release.size, 3);
    let candidates = response
      .get_mut("assets")
      .and_then(Value::as_array_mut)
      .ok_or("assets")?;
    candidates.retain(|candidate| candidate.get("state") != Some(&json!("uploaded")));
    assert!(matches!(select(response.to_string().as_bytes()), Err(_)));
    Ok(())
  }

  #[test]
  fn rejects_other_systems_ambiguous_or_unpublished_assets_and_corrupt_downloads() -> Result<()> {
    let mut response = metadata();
    let release = select(response.to_string().as_bytes())?;
    assert_eq!(release.tag, "console-v1.2.3");
    assert!(matches!(verified(&release, b"bad"), Err(_)));
    let assets = response
      .get_mut("assets")
      .and_then(Value::as_array_mut)
      .ok_or("assets")?;
    let image = assets.pop().ok_or("image")?;
    assert!(matches!(select(response.to_string().as_bytes()), Err(_)));

    for (field, invalid) in [
      ("immutable", json!(false)),
      ("draft", json!(true)),
      ("prerelease", json!(true)),
      ("tag_name", json!("console-v1.2.3/other")),
      ("assets", json!([image, image])),
    ] {
      let mut bad = metadata();
      let entry = bad.get_mut(field).ok_or("missing fixture field")?;
      *entry = invalid;
      assert!(
        matches!(select(bad.to_string().as_bytes()), Err(_)),
        "{field}"
      );
    }

    Ok(())
  }
}
