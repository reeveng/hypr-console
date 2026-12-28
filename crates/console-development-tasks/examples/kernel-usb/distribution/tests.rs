use super::*;
use disk::{Action, SESSION, put};

#[test]
fn ipc_trials_allow_extra_counters_but_require_all_seven_measurements() -> Result<()> {
  let mut log = String::new();
  for i in 0..7 {
    log.push_str(&format!("console-kernel: IPC channel-direct trial={i} exchanges=20000 elapsed_ns=200000 batch=1 pinned_bytes=0\r\n"));
  }
  assert_eq!(
    checks::median(&log, checks::Transport::Direct)?,
    Duration::from_nanos(200_000)
  );
  assert!(checks::median(&log.repeat(2), checks::Transport::Direct).is_err());
  Ok(())
}

fn firmware() -> Result<Vec<u8>> {
  let mut kernel = vec![0; 1024];
  put(&mut kernel, 0, b"MZ")?;
  put(&mut kernel, 60, &64_u32.to_le_bytes())?;
  put(&mut kernel, 64, b"PE\0\0\x64\x86\x01\0")?;
  put(&mut kernel, 84, &240_u16.to_le_bytes())?;
  put(&mut kernel, 88, &0x20b_u16.to_le_bytes())?;
  for (field, value) in [
    (16, 4096_u32),
    (36, 512),
    (60, 512),
    (68, 0x0140000a),
    (108, 16),
    (248, 512),
    (252, 4096),
    (256, 512),
    (260, 512),
    (276, 0x60000020),
  ] {
    put(&mut kernel, 88 + field, &value.to_le_bytes())?;
  }
  Ok(kernel)
}

fn template(work: &Path) -> Result<PathBuf> {
  let path = work.join("blank.img");
  let image = image::disk_image(&firmware()?, b"calculator")?;
  disk::register(work, &image)?;
  disk::publish(&path, &image, &|_| {})?;
  Ok(path)
}

#[test]
fn firmware_preparation_has_no_session_data() -> Result<()> {
  let kernel = firmware()?;
  let mut disk = image::disk_image(&kernel, b"calculator")?;
  put(&mut disk, disk::PRIVATE.start, b"private draft")?;
  put(&mut disk, disk::FILES.start, b"private documents")?;
  put(&mut disk, disk::SEAT.start, b"private verifier")?;
  let synthetic = image::firmware_disk(image::kernel_bytes(&disk)?)?;
  assert!(synthetic.starts_with(b"CONSWARM"));
  assert!(synthetic[512..1 << 20].iter().all(|byte| *byte == 0));
  assert_eq!(image::executable(&synthetic)?, kernel);
  assert!(disk::identifier(&synthetic).is_err());
  Ok(())
}

#[test]
fn firmware_checks_fat_and_pe_before_use() -> Result<()> {
  let kernel = firmware()?;
  let mut disk = image::disk_image(&kernel, b"calculator")?;
  assert_eq!(image::executable(&disk)?, kernel);
  for offset in [
    0,
    512,
    161 * 512 + 2048 + 64,
    161 * 512 + 2048 + 92,
    32 * 1024 * 1024 - 1,
  ] {
    disk[1048576 + offset] ^= 1;
    assert!(image::executable(&disk).is_err());
    disk[1048576 + offset] ^= 1;
  }
  for end in 0..kernel.len() {
    assert!(image::verify_pe(&kernel[..end]).is_err());
  }
  for (offset, invalid) in [
    (120, 1_u32),
    (60, 128),
    (248, u32::MAX),
    (256, 511),
    (260, 1024),
    (70, 0x40),
    (276, 0xe0000020),
    (16, 0),
    (252, 2),
  ] {
    let mut broken = kernel.clone();
    put(&mut broken, 88 + offset, &invalid.to_le_bytes())?;
    assert!(image::verify_pe(&broken).is_err());
  }
  let mut overflow = kernel;
  put(&mut overflow, 60, &u32::MAX.to_le_bytes())?;
  assert!(image::verify_pe(&overflow).is_err());
  Ok(())
}

#[test]
fn sparse_publication_keeps_late_data_and_rejects_nonblank_templates() -> Result<()> {
  scratch(|work| {
    let blank = template(work)?;
    let mut data = disk::template(&blank)?;
    *data.last_mut().ok_or("short disk")? = 7;
    disk::register(work, &data)?;
    let path = work.join(SESSION);
    disk::publish(&path, &data, &|_| {})?;
    assert_eq!(disk::read(&path)?, data);
    put(&mut data, disk::PRIVATE.start, b"draft")?;
    disk::publish(&path, &data, &|_| {})?;
    disk::read(&path)?;
    assert!(disk::template(&path).is_err());
    data[8192] ^= 1;
    fs::write(&path, data)?;
    assert!(disk::read(&path).is_err());
    Ok(())
  })
}

#[test]
fn interrupted_provisioning_preserves_the_original_keys() -> Result<()> {
  for after_disk in [false, true] {
    scratch(|work| {
      let blank = template(work)?;
      let dir = work.join("accounts");
      fs::create_dir(&dir)?;
      let pending = dir.join("initial-keys");
      let keys = dir.join("keys.txt");
      let original = b"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\nbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb\n";
      LocalFiles::run(console_core_atomic_writes::create_private(
        &pending, original,
      ))?;
      let owner = disk::verifiers(original)?;
      let mut corrupted = owner;
      corrupted[511] ^= 1;
      for invalid in [disk::public()?, corrupted] {
        assert!(disk::provision(&dir, &blank, &invalid, None).is_err());
        assert!(!dir.join(SESSION).exists());
      }
      let installed = if after_disk {
        disk::provision(&dir, &blank, &owner, None)?;
        let current = disk::read(&dir.join(SESSION))?;
        fs::write(
          &pending,
          b"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\ncccccccccccccccccccccccccccccccc\n",
        )?;
        assert!(disk::accounts(&dir, &blank, Some(&current), &|_| {}).is_err());
        assert!(!keys.exists());
        fs::write(&pending, original)?;
        Some(current)
      } else {
        None
      };
      disk::accounts(&dir, &blank, installed.as_deref(), &|_| {})?;
      let current = disk::read(&dir.join(SESSION))?;
      disk::accounts(&dir, &blank, Some(&current), &|_| {})?;
      assert_eq!(disk::identity(&current)?, owner);
      assert_eq!(fs::read(&keys)?, original);
      assert_eq!(fs::metadata(&keys)?.mode() & 0o777, 0o600);
      assert!(!pending.exists());
      assert!(!dir.join("accounts.img").exists());
      assert!(disk::template(&dir.join(SESSION)).is_err());
      fs::remove_file(dir.join(SESSION))?;
      assert!(disk::accounts(&dir, &blank, None, &|_| {}).is_err());
      assert_eq!(fs::read(&keys)?, original);
      Ok(())
    })?;
  }
  Ok(())
}

#[test]
fn update_and_rollback_preserve_the_latest_home_and_refuse_loss() -> Result<()> {
  scratch(|work| {
    let path = template(work)?;
    let mut old = disk::template(&path)?;
    let mut next = old.clone();
    next[8192] ^= 1;
    disk::register(work, &next)?;
    old[4096] = 7;
    disk::publish(&work.join(SESSION), &old, &|_| {})?;
    disk::activate(work, next, Some(&old), Action::Update, &|_| {})?;
    let mut current = disk::read(&work.join(SESSION))?;
    assert_eq!(current[4096], 7);
    current[4096] = 9;
    current[19000] = 1;
    disk::publish(&work.join(SESSION), &current, &|_| {})?;
    let mut legacy = old.clone();
    put(&mut legacy, 1024, b"APPS0003")?;
    assert!(disk::activate(work, legacy, Some(&current), Action::Update, &|_| {}).is_err());
    let previous = disk::read(&work.join(disk::BACKUP))?;
    assert_eq!(previous, old);
    disk::activate(work, previous, Some(&current), Action::Rollback, &|_| {})?;
    let restored = disk::read(&work.join(SESSION))?;
    assert_eq!(restored[4096], 9);
    assert_eq!(restored[19000], 1);
    assert_eq!(disk::identifier(&restored)?, disk::identifier(&old)?);
    Ok(())
  })
}

#[test]
fn checkpoint_binds_the_machine_disk_and_memory() -> Result<()> {
  scratch(|work| {
    let cache = work.join("cache");
    fs::create_dir(&cache)?;
    let key = json!({"machine":"tcg"});
    let build = (b"clean".to_vec(), Some(1));
    let calls = std::cell::Cell::new(0);
    let save = |_: &[u8], path: &Path| -> Result<()> {
      calls.set(calls.get() + 1);
      fs::write(path, b"ready")?;
      Ok(())
    };
    for _ in 0..2 {
      vm::checkpoint(&cache, work, key.clone(), Some(build.clone()), save)?;
      assert_eq!(
        vm::checkpoint(&cache, work, key.clone(), None, save)?,
        build
      );
      fs::write(work.join("test.img"), b"dirty")?;
      vm::reset(work, &build.0)?;
      assert_eq!(fs::read(work.join("test.img"))?, b"clean");
    }
    assert_eq!(calls.get(), 1);
    assert!(vm::checkpoint(&cache, work, json!({"machine":"kvm"}), None, save).is_err());
    vm::checkpoint(
      &cache,
      work,
      key.clone(),
      Some((b"updated".to_vec(), Some(2))),
      save,
    )?;
    for item in ["ready.vm", "ready.img", "ready.json"] {
      fs::write(cache.join(item), b"damage")?;
      assert!(vm::checkpoint(&cache, work, key.clone(), None, save).is_err());
      vm::checkpoint(&cache, work, key.clone(), Some(build.clone()), save)?;
    }
    assert_eq!(calls.get(), 5);
    let manifest = cache.join("ready.json");
    let bytes = fs::read(&manifest)?;
    let mut saved: serde_json::Map<String, Value> = serde_json::from_slice(&bytes)?;
    assert!(saved.remove("probe").is_some());
    let updated = serde_json::to_vec(&saved)?;
    fs::write(&manifest, updated)?;
    assert!(vm::checkpoint(&cache, work, key, None, save).is_err());
    Ok(())
  })
}

#[test]
fn probe_has_one_checked_slot() -> Result<()> {
  for version in [1, 2] {
    let mut data = vec![0; 28 * 512];
    let payload = [0xb8, version, 0, 0, 0, 0xcd, 0x80, 0xeb, 0xf7];
    assert_eq!(vm::seed(&mut data, &payload)?, version);
    let sector = &data[25 * 512..26 * 512];
    assert_eq!(&sector[..8], b"CONF-001");
    assert_eq!(&sector[18..27], &payload);
    assert_eq!(&sector[480..], Sha256::digest(&sector[..480]).as_slice());
    assert!(
      data[..25 * 512]
        .iter()
        .chain(&data[26 * 512..])
        .all(|byte| *byte == 0)
    );
  }
  Ok(())
}

#[test]
fn scripts_require_exact_complete_new_lines() -> Result<()> {
  use vm::Receipt::{Incomplete, Matched, Unrelated};
  let mut log = io::Cursor::new(b"ok\nconsole-kernel: ok?\nconsole-kernel: ok".to_vec());
  assert_eq!(vm::receipt(&mut log, "ok")?, Unrelated);
  assert_eq!(vm::receipt(&mut log, "ok")?, Unrelated);
  let position = log.position();
  assert_eq!(vm::receipt(&mut log, "ok")?, Incomplete);
  assert_eq!(log.position(), position);
  log.get_mut().extend_from_slice(b"\r\n");
  assert_eq!(vm::receipt(&mut log, "ok")?, Matched);
  assert_eq!(vm::receipt(&mut log, "ok")?, Incomplete);
  let mut failed = io::Cursor::new(b"console-kernel: Native test exit 1\n");
  assert!(vm::receipt(&mut failed, "Native test exit 0").is_err());
  let mut oversized = io::Cursor::new(vec![b'x'; 65_536]);
  assert!(vm::receipt(&mut oversized, "ok").is_err());
  for bad in ["[]", "{}", r#"["x"]"#, r#"[["x",1]]"#, r#"[["x+","ok"]]"#] {
    assert!(vm::script(bad.as_bytes()).is_err());
  }
  vm::script(include_bytes!(
    "../../../../console-operating-system-consoleos/distribution/editor.json"
  ))?;
  Ok(())
}

#[test]
fn timed_evidence_needs_ten_ordered_receipts_and_elapsed_time() -> Result<()> {
  let receipts = (1..=10)
    .map(|i| format!("Awake session confirmed revision {i}"))
    .collect::<Vec<_>>();
  let log = |rows: &[String]| {
    format!(
      "P0-02 Awake accepted fresh input past minute 31\nDeliberate sign-out\nCold boot reopened revision 10\n{}",
      rows.join("\n")
    )
  };
  let full = Duration::from_secs(1860);
  acceptance::Suite("awake").validate(&log(&receipts), full)?;
  assert!(
    acceptance::Suite("awake")
      .validate(&log(&receipts), Duration::from_secs(1859))
      .is_err()
  );
  for wrong in [
    &receipts[..9],
    &receipts.iter().cloned().rev().collect::<Vec<_>>(),
    &[receipts.clone(), receipts.clone()].concat(),
  ] {
    assert!(
      acceptance::Suite("awake")
        .validate(&log(wrong), full)
        .is_err()
    );
  }
  Ok(())
}

#[test]
fn acceptance_status_uses_all_required_suites() {
  assert_eq!(acceptance::CASES.len(), 18);
  for status in [json!("pending"), Value::Null, json!(""), json!(1)] {
    let Ok(result) =
      acceptance::record(&json!({"installed":{"status":status}}), &["installed"], "");
    assert_eq!(result["status"], "fail");
  }
  for mut scenario in 0..3_usize.pow(8) {
    let mut suites = json!({});
    for (name, _) in acceptance::MARKERS {
      match scenario % 3 {
        1 => suites[*name] = json!({"status":"pass"}),
        2 => suites[*name] = json!({"status":"fail"}),
        _ => {}
      }
      scenario /= 3;
    }
    for &(_, needed, gap) in acceptance::CASES {
      let expected = if needed.iter().any(|name| suites[*name]["status"] == "fail") {
        "fail"
      } else if needed.iter().any(|name| suites.get(*name).is_none()) {
        "blocked"
      } else if gap.is_empty() {
        "pass"
      } else {
        "unsupported"
      };
      let Ok(result) = acceptance::record(&suites, needed, gap);
      assert_eq!(result["status"], expected);
    }
  }
}
