// edition:2024
// aux-build:console_core_schema.rs
#![allow(dead_code)]

extern crate console_core_schema;
use console_core_schema::Schema as Codec;
use std::path::{Path, PathBuf};

enum Mode { Read, Write, Unknown }

fn mode(text: &str) -> Option<Mode> {
    match text {
        "r" => Some(Mode::Read),
        "w" => Some(Mode::Write),
        _ => None,
    }
}

fn command(text: &str) -> Result<Mode, ()> {
    match text {
        "read" => Ok(Mode::Read),
        "write" => Ok(Mode::Write),
        _ => Err(()),
    }
}

fn direct(text: &str) -> Mode {
    match text {
        "r" => Mode::Read,
        "w" => Mode::Write,
        _ => Mode::Unknown,
    }
}

struct Fields;
impl Codec for Fields {
    type Value = Vec<String>;
    fn read(&self, encoded: &str) -> Self::Value {
        encoded.split(',').map(str::to_owned).collect()
    }
}

trait Schema { fn fields(&self, input: &str) -> Vec<String>; }
impl Schema for Fields {
    fn fields(&self, input: &str) -> Vec<String> {
        input.split(',').map(str::to_string).collect()
    }
}

struct Custom;
impl Custom {
    fn to_str(&self) -> Option<&str> { None }
    fn split(&self, _: char) -> std::str::Split<'static, char> { "".split(',') }
}

fn examples(path: PathBuf, text: &str) {
    let _ = path.to_str().map(str::to_owned);
    let _ = Option::map(Path::to_str(&path), str::to_string);
    let _ = path.as_os_str().to_str().map(String::from);
    let _: Option<String> = path.to_str().map(Into::into);
    let _ = path.to_str().map(str::to_owned).ok_or("expected UTF-8");
    let _ = path.to_str().map(str::to_string).ok_or_else(|| "expected UTF-8");
    let _ = path.to_str().ok_or("expected UTF-8");
    let _ = path.display().to_string();
    let _ = path.to_str().map(str::len);
    let _ = Custom.to_str().map(str::to_owned);

    const FIELD: &str = "\t";
    let _: Vec<_> = text.split('|').collect();
    let _: Vec<_> = str::split(text, FIELD).map(str::trim).collect();
    let _ = Iterator::collect::<Vec<_>>(text.split(';'));
    let _: Vec<_> = Custom.split(',').collect();
    let _: Vec<_> = text.split(' ').collect();
    let _: Vec<_> = text.split(',').map(str::len).collect();
    let _: Vec<_> = text.as_bytes().split(|b| *b == b',').collect();
    let _ = text.split(',').count();
    let _ = match text {
        "r" => "read",
        "w" => "write",
        _ => text,
    };
    let _ = match text {
        "r" if !path.is_absolute() => Mode::Read,
        "w" => Mode::Write,
        _ => Mode::Unknown,
    };
}

fn main() {}
