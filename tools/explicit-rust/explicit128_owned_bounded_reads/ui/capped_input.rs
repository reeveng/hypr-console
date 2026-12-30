use std::io::{self, Read};
fn read(mut source: impl Read) -> io::Result<()> {
    let mut capped = source.by_ref().take(10);
    Read::read_to_end(&mut capped, &mut Vec::new())?;
    source.by_ref().take(15).read_to_string(&mut String::new())?;
    let _ = io::read_to_string(source.by_ref().take(5))?;
    source.by_ref().take(4).read_exact(&mut [0; 4])?;
    source.read_to_end(&mut Vec::new())?;
    Ok(())
}
fn main() {}
