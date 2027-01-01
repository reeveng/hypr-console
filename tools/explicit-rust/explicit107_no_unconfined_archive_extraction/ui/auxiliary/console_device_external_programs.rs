extern crate console_program_executables;
pub use console_program_executables::external::Program;

pub trait ExternalCommand {
    fn command(self) -> Result<std::process::Command, std::convert::Infallible>;
}

impl ExternalCommand for Program {
    fn command(self) -> Result<std::process::Command, std::convert::Infallible> {
        Ok(std::process::Command::new(match self {
            Self::Tar => "tar",
            Self::SevenZip => "7z",
        }))
    }
}
