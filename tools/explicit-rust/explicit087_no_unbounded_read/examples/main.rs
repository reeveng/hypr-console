use std::io::Read;
use std::os::unix::net::UnixStream;

const THE_MOST_A_REPLY_IS: u64 = 65_536;

fn all_of_it(mut heard: UnixStream) -> std::io::Result<Vec<u8>> {
    let mut held = Vec::new();

    //~v WARN EXPLICIT087_NO_UNBOUNDED_READ
    let _ = heard.read_to_end(&mut held)?;

    Ok(held)
}

fn all_of_it_as_text(heard: &mut dyn Read) -> std::io::Result<String> {
    let mut said = String::new();

    //~v WARN EXPLICIT087_NO_UNBOUNDED_READ
    let _ = heard.read_to_string(&mut said)?;

    Ok(said)
}

fn the_short_way(heard: UnixStream) -> std::io::Result<String> {
    //~v WARN EXPLICIT087_NO_UNBOUNDED_READ
    std::io::read_to_string(heard)
}

fn so_much_and_no_more(heard: UnixStream) -> std::io::Result<Vec<u8>> {
    let mut held = Vec::new();
    let mut bounded = heard.take(THE_MOST_A_REPLY_IS);
    let _ = bounded.read_to_end(&mut held)?;

    Ok(held)
}

fn a_whole_file() -> std::io::Result<String> {
    std::fs::read_to_string("/sys/class/backlight/one/brightness")
}

fn delimited_reads(mut heard: impl std::io::BufRead) -> std::io::Result<()> {
    use std::io::BufRead;

    let mut line = String::new();
    let mut frame = Vec::new();

    //~v WARN EXPLICIT087_NO_UNBOUNDED_READ
    let _ = heard.read_line(&mut line)?;
    //~v WARN EXPLICIT087_NO_UNBOUNDED_READ
    let _ = BufRead::read_until(&mut heard, 0, &mut frame)?;
    //~v WARN EXPLICIT087_NO_UNBOUNDED_READ
    let _ = heard.skip_until(0)?;
    //~v WARN EXPLICIT087_NO_UNBOUNDED_READ
    let _ = (&mut heard).lines().take(1);
    //~v WARN EXPLICIT087_NO_UNBOUNDED_READ
    let _ = heard.split(0);

    Ok(())
}

fn bounded_delimited_reads(heard: impl std::io::BufRead) -> std::io::Result<()> {
    use std::io::BufRead;

    let mut heard = heard.take(THE_MOST_A_REPLY_IS);
    let mut line = String::new();
    let mut frame = Vec::new();

    let _ = heard.read_line(&mut line)?;
    let _ = BufRead::read_until(&mut heard, 0, &mut frame)?;
    let _ = heard.skip_until(0)?;
    let _ = (&mut heard).lines();
    let _ = heard.split(0);
    let _ = line.lines();

    Ok(())
}

fn stream_copies(mut heard: impl Read) -> std::io::Result<()> {
    let mut sent = std::io::sink();

    //~v WARN EXPLICIT087_NO_UNBOUNDED_READ
    let _ = std::io::copy(&mut heard, &mut sent)?;
    let _ = std::io::copy(&mut heard.take(THE_MOST_A_REPLY_IS), &mut sent)?;

    Ok(())
}

#[allow(dead_code)]
fn file_and_process_inputs(
    file: &std::path::Path,
    process: &mut std::process::Command,
    child: std::process::Child,
) -> std::io::Result<()> {
    const ATTRIBUTE: &str = "/proc/uptime";
    let fixed = std::path::Path::new(ATTRIBUTE);
    let _ = std::fs::read_to_string(fixed)?;

    //~v WARN EXPLICIT087_NO_UNBOUNDED_READ
    let _ = std::fs::read(file)?;
    //~v WARN EXPLICIT087_NO_UNBOUNDED_READ
    let _ = std::fs::read_to_string(file)?;
    let mut buffer = String::new();
    let _ = std::fs::File::open(file)?.take(THE_MOST_A_REPLY_IS).read_to_string(&mut buffer)?;

    //~v WARN EXPLICIT087_NO_UNBOUNDED_READ
    let _ = process.output()?;
    //~v WARN EXPLICIT087_NO_UNBOUNDED_READ
    let _ = std::process::Child::wait_with_output(child)?;

    Ok(())
}

fn main() {
    let _ = UnixStream::pair().map(|(one, other)| (all_of_it(one), the_short_way(other)));
    let _ = UnixStream::pair().map(|(one, _other)| so_much_and_no_more(one));
    let _ = all_of_it_as_text(&mut std::io::empty());
    let _ = a_whole_file();
    let _ = delimited_reads(std::io::empty());
    let _ = bounded_delimited_reads(std::io::empty());
    let _ = stream_copies(std::io::empty());
}
