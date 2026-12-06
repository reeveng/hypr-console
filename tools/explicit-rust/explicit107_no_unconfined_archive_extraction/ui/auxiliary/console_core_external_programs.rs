pub enum Program {
    Tar,
    SevenZip,
}

impl Program {
    pub fn command(self) -> Result<std::process::Command, std::convert::Infallible> {
        Ok(std::process::Command::new(match self {
            Self::Tar => "tar",
            Self::SevenZip => "7z",
        }))
    }
}
