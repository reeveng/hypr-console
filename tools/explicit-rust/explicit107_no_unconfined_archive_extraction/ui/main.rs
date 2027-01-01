// aux-build:console_program_executables.rs
// aux-build:console_device_external_programs.rs
// aux-build:tar.rs
// aux-build:zip.rs
extern crate console_device_external_programs;
extern crate tar;
extern crate zip;

use console_device_external_programs::{ExternalCommand as _, Program};
use std::process::Command;

fn main() {
    let Ok(mut tar) = Program::Tar.command();
    let Ok(mut seven) = Program::SevenZip.command();

    tar.args(["-tzf", "archive.tar"]);
    tar.arg("-cf");
    //~v WARN EXPLICIT107_NO_UNCONFINED_ARCHIVE_EXTRACTION
    tar.args(["--zstd", "-xf"]);

    seven.args(["l", "x"]);
    //~v WARN EXPLICIT107_NO_UNCONFINED_ARCHIVE_EXTRACTION
    seven.args(["-bso0", "x", "--", "archive.zip"]);
    //~v WARN EXPLICIT107_NO_UNCONFINED_ARCHIVE_EXTRACTION
    Command::new("/usr/bin/tar").current_dir("target").arg("--extract");
    //~v WARN EXPLICIT107_NO_UNCONFINED_ARCHIVE_EXTRACTION
    Command::arg(&mut Command::new("7z"), "e");
    Command::new("echo").arg("--extract");
    Command::new("tar").args(["-tf", "--", "-x"]);

    let mut archive = tar::Archive;
    archive.entries();
    //~v WARN EXPLICIT107_NO_UNCONFINED_ARCHIVE_EXTRACTION
    archive.unpack("target");
    //~v WARN EXPLICIT107_NO_UNCONFINED_ARCHIVE_EXTRACTION
    tar::Entry.unpack_in("target");
    //~v WARN EXPLICIT107_NO_UNCONFINED_ARCHIVE_EXTRACTION
    zip::read::ZipArchive.extract("target");
}
