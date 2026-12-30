// edition:2024
// aux-build:console_core_never.rs
#![allow(dead_code)]

extern crate console_core_never;
use console_core_never::Never;

type Word = Result<&'static str, Never>;

enum Side {
    Left,
    Right,
}

impl Side {
    const fn label(self) -> Word {
        Ok(match self {
            Self::Left => "Left",
            Self::Right => "Right",
        })
    }

    fn key(self) -> Result<&'static str, Never> {
        match self {
            Side::Right => Ok("R"),
            Side::Left => Ok("L"),
        }
    }

    fn borrowed(&self) -> Word {
        Ok(match self {
            Self::Left => "Left",
            Self::Right => "Right",
        })
    }

    fn fallback(self) -> Word {
        Ok(match self {
            Self::Left => "Left",
            _ => "Right",
        })
    }

    fn another_error(self) -> Result<&'static str, ()> {
        Ok(match self {
            Self::Left => "Left",
            Self::Right => "Right",
        })
    }

    fn calculated(self) -> Word {
        Ok(match self {
            Self::Left => "Left".trim(),
            Self::Right => "Right",
        })
    }
}

enum Value {
    Present(u8),
    Absent,
}

impl Value {
    fn label(self) -> Word {
        Ok(match self {
            Self::Present(_) => "present",
            Self::Absent => "absent",
        })
    }
}

trait Named {
    fn name(self) -> Word;
}

impl Named for Side {
    fn name(self) -> Word {
        Ok(match self {
            Self::Left => "Left",
            Self::Right => "Right",
        })
    }
}

macro_rules! generated {
    () => {
        impl Side {
            fn generated(self) -> Word {
                Ok(match self {
                    Self::Left => "Left",
                    Self::Right => "Right",
                })
            }
        }
    };
}

generated!();

fn main() {}
