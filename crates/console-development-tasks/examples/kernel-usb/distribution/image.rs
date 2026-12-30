//! Build and independently read back the FAT16 ESP and its AMD64 EFI application.
use super::*;
use console_core_external_programs::{Program, command_for};
use console_core_number_conversion::{checked_index, fixed_index, index};
use console_repository::distribution::{CONSOLE_OS, FIRMWARE};

const SECOND_FAT: u32 = 65 * 512;
const ESP: u32 = 2048 * 512;
const ROOT: u32 = 129 * 512;
const DATA: u32 = 161 * 512;
const CLUSTER: u32 = 2048;
const BOOT: u32 = DATA + CLUSTER;
const KERNEL: u32 = BOOT + CLUSTER;
const FILE_LENGTH: u32 = BOOT + 64 + 28;
const TARGET: &str = CONSOLE_OS.target;

#[cfg_attr(
  dylint_lib = "explicit026_env_read_once",
  expect(
    explicit026_env_read_once,
    reason = "the ConsoleOS build driver selects the output directory shared by its nested Cargo build and audit"
  )
)]
fn build_directory() -> std::result::Result<PathBuf, Never> {
  Ok(
    std::env::var_os("CARGO_TARGET_DIR")
      .map_or_else(|| Path::new(OUT).join("host"), PathBuf::from),
  )
}

use disk::put;

fn file_attribute(length: u32) -> std::result::Result<u8, Never> {
  Ok(match length {
    0 => 0x10,
    _ => 0x20,
  })
}

fn entry(name: &[u8; 11], cluster: u16, length: u32) -> Result<[u8; 32]> {
  let mut entry = [0; 32];
  put(&mut entry, 0, name)?;
  let Ok(kind) = file_attribute(length);
  put(&mut entry, 11, &[kind])?;
  put(&mut entry, 26, &cluster.to_le_bytes())?;
  put(&mut entry, 28, &length.to_le_bytes())?;
  Ok(entry)
}

fn boot_sector(esp: &mut [u8]) -> Result<()> {
  put(esp, 0, b"\xeb\x3c\x90CONSOLE ")?;
  put(
    esp,
    11,
    &[0, 2, 4, 1, 0, 2, 0, 2, 0, 0, 0xf8, 64, 0, 63, 0, 255, 0],
  )?;
  put(esp, 28, &2048_u32.to_le_bytes())?;
  put(esp, 32, &65536_u32.to_le_bytes())?;
  put(esp, 36, b"\x80\0\x29\x01\0\0\0NO NAME    FAT16   ")?;
  put(esp, 510, b"\x55\xaa")
}

fn file_tables(esp: &mut [u8], clusters: u16) -> Result<()> {
  let end = clusters.checked_add(4).ok_or("FAT overflow")?;

  let Ok(second) = index(SECOND_FAT);

  for offset in [512, second] {
    let fat = esp.get_mut(offset..).ok_or("short FAT")?;
    let links = [0xfff8, 0xffff, 0xffff, 0xffff]
      .into_iter()
      .chain(5..end)
      .chain([0xffff]);

    for (slot, value) in fat.as_chunks_mut::<2>().0.iter_mut().zip(links) {
      *slot = value.to_le_bytes();
    }
  }

  Ok(())
}

fn directory(dir: &mut [u8], (cluster, parent): (u16, u16), child: &[u8; 32]) -> Result<()> {
  let current = entry(b".          ", cluster, 0)?;
  let above = entry(b"..         ", parent, 0)?;
  put(dir, 0, &current)?;
  put(dir, 32, &above)?;
  put(dir, 64, child)
}

fn directories(esp: &mut [u8], length: u32) -> Result<()> {
  let efi = entry(b"EFI        ", 2, 0)?;
  let boot = entry(b"BOOT       ", 3, 0)?;
  let executable = entry(b"BOOTX64 EFI", 4, length)?;
  put(esp, ROOT, &efi)?;
  let Ok(start) = index(DATA);
  let region = esp.get_mut(start..).ok_or("short directory")?;
  subdirectories(region, &boot, &executable)
}

fn subdirectories(region: &mut [u8], boot: &[u8; 32], executable: &[u8; 32]) -> Result<()> {
  let Ok(size) = index(CLUSTER);
  let (first, second) = region.split_at_mut_checked(size).ok_or("short directory")?;
  directory(first, (2, 0), boot)?;
  directory(second, (3, 2), executable)
}

fn cluster_count(length: u32) -> Result<u16> {
  let count = length.div_ceil(CLUSTER);
  (1..=16341)
    .contains(&count)
    .then_some(())
    .ok_or("kernel must fit EFI partition")?;
  u16::try_from(count).map_err(Failure::from)
}

fn partition(esp: &mut [u8], kernel: &[u8]) -> Result<()> {
  let length = u32::try_from(kernel.len())?;
  let clusters = cluster_count(length)?;
  boot_sector(esp)?;
  file_tables(esp, clusters)?;
  directories(esp, length)?;
  put(esp, KERNEL, kernel)
}

fn disk_header(image: &mut [u8]) -> Result<()> {
  put(image, 0, b"CONSOLE1")?;
  put(
    image,
    446,
    &[0, 254, 255, 255, 239, 254, 255, 255, 0, 8, 0, 0, 0, 0, 1, 0],
  )?;
  put(image, 510, b"\x55\xaa")?;
  let seat = disk::public()?;
  put(image, 512, &seat)?;
  put(image, 1024, disk::LAYOUT)?;
  disk::seed_volumes(image)
}

pub(super) fn disk_image(kernel: &[u8], program: &[u8]) -> Result<Vec<u8>> {
  (1..=4096)
    .contains(&program.len())
    .then_some(())
    .ok_or("invalid Calculator size")?;
  verify_pe(kernel)?;
  assemble(kernel, program)
}

fn assemble(kernel: &[u8], program: &[u8]) -> Result<Vec<u8>> {
  let Ok(mut image) = disk::empty_image();
  disk_header(&mut image)?;
  put(&mut image, 8192, program)?;
  let Ok(start) = index(ESP);
  let esp = image.get_mut(start..).ok_or("missing ESP")?;
  partition(esp, kernel)?;
  Ok(image)
}

fn field<const N: usize>(bytes: &[u8], at: u32) -> Result<[u8; N]> {
  let offset = checked_index(at)?;
  bytes
    .get(offset..)
    .and_then(|b| b.first_chunk::<N>())
    .copied()
    .ok_or_else(|| Failure::from("truncated header"))
}

fn word(bytes: &[u8], at: u32) -> Result<u16> {
  let raw = field(bytes, at)?;
  Ok(u16::from_le_bytes(raw))
}

fn integer(bytes: &[u8], at: u32) -> Result<u32> {
  let raw = field(bytes, at)?;
  Ok(u32::from_le_bytes(raw))
}

pub(super) fn kernel_bytes(image: &[u8]) -> Result<&[u8]> {
  let Ok(start) = index(ESP);
  let esp = image.get(start..).ok_or("missing ESP")?;
  let length = integer(esp, FILE_LENGTH)?;
  let end = checked_index(length)?;
  let Ok(kernel) = index(KERNEL);
  esp
    .get(kernel..)
    .and_then(|data| data.get(..end))
    .ok_or_else(|| Failure::from("truncated kernel"))
}

pub(super) fn firmware_disk(kernel: &[u8]) -> Result<Vec<u8>> {
  let mut disk = disk_image(kernel, &[0])?;
  put(&mut disk, 0, b"CONSWARM")?;
  let Ok(start) = index(ESP);
  let private = disk.get_mut(512..start).ok_or("short disk")?;
  private.fill(0);
  Ok(disk)
}

pub(super) fn executable(image: &[u8]) -> Result<&[u8]> {
  let kernel = kernel_bytes(image)?;
  let Ok(start) = index(ESP);
  let esp = image.get(start..).ok_or("missing ESP")?;
  let mut expected = vec![0; const { 65_536 * 512 }];
  partition(&mut expected, kernel)?;
  matches!(
    (kernel.len().is_multiple_of(512), expected == esp),
    (true, true)
  )
  .then_some(kernel)
  .ok_or_else(|| Failure::from("damaged FAT partition"))
}

const MACHINE: &str = "expected AMD64 PE32+";
const APPLICATION: &str = "expected aligned EFI application with NX and dynamic base";

fn optional_header(pe: &[u8]) -> Result<&[u8]> {
  pe.starts_with(b"PE\0\0\x64\x86")
    .then_some(())
    .ok_or(MACHINE)?;
  let size = word(pe, 20)?;
  (size == 240).then_some(()).ok_or(MACHINE)?;
  pe.get(24..).ok_or_else(|| Failure::from("short PE header"))
}

fn application(optional: &[u8]) -> Result<()> {
  let format = word(optional, 0)?;
  let directories = integer(optional, 108)?;
  let subsystem = word(optional, 68)?;
  let flags = word(optional, 70)?;
  let alignment = integer(optional, 36)?;
  ((format, directories, subsystem, flags & 0x140, alignment) == (0x20b, 16, 10, 0x140, 512))
    .then_some(())
    .ok_or_else(|| Failure::from(APPLICATION))
}

fn sections(optional: &[u8], count: u16) -> Result<&[u8]> {
  (count > 0).then_some(()).ok_or(APPLICATION)?;

  for offset in [120, 200, 208, 216] {
    let directory = field::<8>(optional, offset)?;
    (directory == [0; 8])
      .then_some(())
      .ok_or("unexpected import directory")?;
  }

  let length = u32::from(count)
    .checked_mul(40)
    .ok_or("section table overflow")?;
  let Ok(end) = index(length);
  optional
    .get(240..)
    .and_then(|rest| rest.get(..end))
    .ok_or_else(|| Failure::from("short section table"))
}

struct Section {
  size: u32,
  address: u32,
  length: u32,
  offset: u32,
  access: u32,
}

impl Section {
  fn parse(section: &[u8]) -> Result<Self> {
    let size = integer(section, 8)?;
    let address = integer(section, 12)?;
    let length = integer(section, 16)?;
    let offset = integer(section, 20)?;
    let access = integer(section, 36)?;
    Ok(Self {
      size,
      address,
      length,
      offset,
      access,
    })
  }

  fn entry_offset(&self, entry: u32) -> Result<Option<u32>> {
    match self.access & 0xa000_0000 {
      0xa000_0000 => Err(Failure::from("writable executable section")),
      0x2000_0000 => {
        let span = self.length.min(self.size);
        Ok(
          entry
            .checked_sub(self.address)
            .and_then(|offset| (offset < span).then_some(offset)),
        )
      }
      _ => Ok(None),
    }
  }
}

struct Layout {
  entry: u32,
  file_end: u32,
  next_address: u32,
  executable: bool,
}

impl Layout {
  fn start(optional: &[u8], offset: u32, table: &[u8]) -> Result<Self> {
    let entry = integer(optional, 16)?;
    let file_end = integer(optional, 60)?;
    let length = u32::try_from(table.len())?;
    let minimum = offset
      .checked_add(264)
      .and_then(|header| header.checked_add(length))
      .ok_or("PE header overflow")?;
    (file_end >= minimum)
      .then_some(())
      .ok_or("overlapping PE headers")?;
    Ok(Self {
      entry,
      file_end,
      next_address: 4096,
      executable: false,
    })
  }

  fn advance(&mut self, section: Section) -> Result<()> {
    let valid = [
      section.address.is_multiple_of(4096),
      section.length.is_multiple_of(512),
      section.address >= self.next_address,
      section.offset == self.file_end,
    ];
    valid
      .into_iter()
      .all(std::convert::identity)
      .then_some(())
      .ok_or("overlapping or unaligned section")?;
    let file_end = section
      .offset
      .checked_add(section.length)
      .ok_or("section overflow")?;
    let next_address = section
      .address
      .checked_add(section.length.max(section.size))
      .ok_or("address overflow")?;
    let location = section.entry_offset(self.entry)?;
    self.file_end = file_end;
    self.next_address = next_address;
    self.executable |= location.is_some();
    Ok(())
  }
}

fn verify_sections(pe: &[u8], offset: u32, file_length: u64) -> Result<()> {
  let count = word(pe, 6)?;
  let optional = optional_header(pe)?;
  application(optional)?;
  let table = sections(optional, count)?;
  let mut layout = Layout::start(optional, offset, table)?;
  layout.verify(table, file_length)
}

impl Layout {
  fn verify(&mut self, table: &[u8], length: u64) -> Result<()> {
    for section in table.chunks_exact(40) {
      let parsed = Section::parse(section)?;
      self.advance(parsed)?;
    }

    matches!(
      (u64::from(self.file_end) == length, self.executable),
      (true, true)
    )
    .then_some(())
    .ok_or_else(|| Failure::from("invalid PE size or entry point"))
  }
}

pub(super) fn verify_pe(kernel: &[u8]) -> Result<()> {
  let offset = integer(kernel, 60)?;
  let start = checked_index(offset)?;
  let pe = kernel.get(start..).ok_or("bad PE offset")?;
  kernel.starts_with(b"MZ").then_some(()).ok_or(MACHINE)?;
  let Ok(length) = fixed_index(kernel.len());
  verify_sections(pe, offset, length)
}

pub(super) fn audit(path: &Path) -> Result<()> {
  let image = disk::template(path)?;
  audit_bytes(&image)
}

pub(super) fn audit_bytes(image: &[u8]) -> Result<()> {
  let kernel = executable(image)?;
  verify_pe(kernel)?;
  let Ok(kernel_id) = digest(kernel);
  println!("Verified FAT layout and EFI executable SHA-256 {kernel_id}");
  scratch(|work| {
    let file = work.join("kernel.efi");
    LocalFiles::run(whole(&file, kernel))?;
    let Ok(mut timeout) = Program::Timeout.command();
    let Ok(target) = build_directory();
    checked(
      timeout
        .args(["600", "cargo", "run", "--quiet", "--locked", "--target-dir"])
        .arg(target)
        .args([
          "-p",
          "console-kernel",
          "--example",
          "kernel-entry-audit",
          "--",
        ])
        .arg(file)
        .arg("--scheduled"),
    )
  })
}

pub(super) fn compile(system: &Path, features: &str, target: &Path) -> Result<Vec<u8>> {
  let system_path = LocalFiles::run(filesystem::canonicalize(&system))?;
  let cargo = |operation: &str| {
    let Ok(mut command) = Program::Cargo.command();
    command
      .env("CONSOLE_SYSTEM", &system_path)
      .env("CARGO_TARGET_DIR", target)
      .args([
        operation,
        "--locked",
        "-p",
        FIRMWARE,
        "--target",
        TARGET,
        "--features",
        features,
      ]);
    command
  };
  check_dependencies(cargo("tree"))?;
  checked(cargo("build").arg("--release"))?;
  let executable = target.join(TARGET).join("release/console-kernel.efi");
  LocalFiles::run(filesystem::read(executable)).map_err(Failure::from)
}

fn check_dependencies(mut tree: Command) -> Result<()> {
  tree.args(["-e", "normal", "--prefix", "none", "--format", "{p}"]);
  let graph = console_core_processes::Effect::run(capture_command(COMMAND_BUDGET), &mut tree)?;

  match graph.status.code() {
    Some(0) => guest_packages(&graph.stdout),
    Some(_) | None => {
      let stderr = std::str::from_utf8(&graph.stderr)?;
      Err(Failure::from(format!(
        "guest dependency check failed {stderr}"
      )))
    }
  }
}

fn guest_packages(output: &[u8]) -> Result<()> {
  let lines = std::str::from_utf8(output)?;
  let forbidden = ["console-operating-system-linux", "rustix ", "libc "];
  let host = lines
    .lines()
    .find(|line| forbidden.iter().any(|prefix| line.starts_with(prefix)));

  match host {
    Some(line) => Err(Failure::from(format!(
      "host dependency in guest graph {line}"
    ))),
    None => Ok(()),
  }
}

pub(super) fn build(destination: &Path, features: &str) -> Result<()> {
  let out = Path::new(OUT);
  let _lock = lock(&out.join("image.lock"))?;
  let system = out.join("system");
  LocalFiles::run(filesystem::create_folders(&system))?;
  let program = calculator(out, &system)?;
  let Ok(target) = build_directory();
  let kernel = compile(&system, features, &target)?;
  publish_image(destination, &kernel, &program)
}

fn calculator(out: &Path, system: &Path) -> Result<Vec<u8>> {
  let source = Path::new("crates/console-application-calculator/native");
  let obj = out.join("calculator.o");
  let Ok(mut rustc) = Program::Rustc.command();
  checked(
    rustc
      .args([
        "--edition=2024",
        "--crate-type=lib",
        "--emit=obj",
        "--target=x86_64-unknown-linux-gnu",
        "-Copt-level=s",
        "-Cpanic=abort",
        "-Cno-redzone=yes",
        "-o",
      ])
      .arg(&obj)
      .arg(source.join("entry.rs")),
  )?;
  let linked = out.join("calculator.bin");
  let Ok(mut linker) = command_for("ld");
  checked(
    linker
      .args(["--no-undefined", "--oformat=binary", "-T"])
      .arg(source.join("link.ld"))
      .arg("-o")
      .arg(&linked)
      .arg(obj),
  )?;
  let program = LocalFiles::run(filesystem::read(&linked))?;

  install_calculator(&linked, &system.join("calculator"), &program)?;
  Ok(program)
}

fn install_calculator(linked: &Path, destination: &Path, program: &[u8]) -> Result<()> {
  let same = match LocalFiles::run(filesystem::read(destination)) {
    Ok(existing) => existing == program,
    Err(error) => {
      let missing = error.kind() == io::ErrorKind::NotFound;
      missing.then_some(false).ok_or(error)?
    }
  };

  match console_core_computer_concepts::Equality::from(same) {
    console_core_computer_concepts::Equality::Equal => {
      LocalFiles::run(filesystem::remove_file(linked))
    }
    console_core_computer_concepts::Equality::Unequal => {
      LocalFiles::run(filesystem::rename(linked, destination))
    }
  }
  .map_err(Failure::from)
}

fn publish_image(destination: &Path, kernel: &[u8], program: &[u8]) -> Result<()> {
  let image = disk_image(kernel, program)?;
  let output_directory = destination.parent().ok_or("missing image directory")?;
  disk::register(output_directory, &image)?;
  disk::publish(destination, &image, &|_| {})?;
  println!(
    "{} ({} bytes, kernel {} bytes)",
    destination.display(),
    image.len(),
    kernel.len()
  );
  Ok(())
}
