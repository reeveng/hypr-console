use super::{Command, Result, peer, run};
use console_network_service::driver_fixture::{Operation, SESSION};
use std::io::{Read, Write};
use std::{fs, time::Duration};

fn command(program: &str, arguments: &[&str]) -> Result<()> {
  run(Command::new(format!("/bin/{program}")).args(arguments))
}

pub(super) fn start() -> Result<()> {
  for (kind, path) in [("proc", "/proc"), ("sysfs", "/sys"), ("devtmpfs", "/dev")] {
    command("mount", &["-t", kind, kind, path])?;
  }

  command("stty", &["-F", "/dev/ttyS0", "raw", "-echo"])?;

  if !fs::read_to_string("/proc/cmdline")?
    .split_whitespace()
    .any(|arg| arg == "console_driver_fixture")
  {
    return Err("not a driver fixture".into());
  }

  match radio() {
    Ok(()) => {}
    Err(error) => println!("DRIVER error {error}"),
  }

  fs::write("/proc/sysrq-trigger", "o")?;
  std::thread::sleep(Duration::from_secs(2));
  Ok(())
}

fn radio() -> Result<()> {
  for module in fs::read_to_string("/modules")?.lines() {
    command("insmod", &[module])?;
  }

  command("ip", &["netns", "add", "peer"])?;
  command("iw", &["phy", "phy1", "set", "netns", "name", "peer"])?;
  command(
    "ip",
    &["-n", "peer", "addr", "add", "192.0.2.1/24", "dev", "wlan1"],
  )?;
  command("ip", &["addr", "add", "192.0.2.2/24", "dev", "wlan0"])?;
  let network = r#"ssid="Console-Test"
proto=RSN
pairwise=CCMP
key_mgmt=WPA-PSK
psk="fixture-only""#;
  fs::write(
    "/ap.conf",
    format!("ap_scan=2\np2p_disabled=1\nnetwork={{\n{network}\nmode=2\nfrequency=2412\n}}\n"),
  )?;
  fs::write(
    "/sta.conf",
    format!(
      "p2p_disabled=1\nctrl_interface=/run/wpa\nnetwork={{\n{network}\nscan_freq=2412\n}}\n"
    ),
  )?;
  command(
    "ip",
    &[
      "netns",
      "exec",
      "peer",
      "/bin/wpa_supplicant",
      "-B",
      "-f/ap.log",
      "-Dnl80211",
      "-iwlan1",
      "-c/ap.conf",
    ],
  )?;
  let mut server = Command::new("/bin/ip")
    .args(["netns", "exec", "peer", "/init", "peer"])
    .spawn()?;
  session(&mut server)
}

fn session(server: &mut std::process::Child) -> Result<()> {
  println!("DRIVER ready");
  let mut serial = fs::OpenOptions::new()
    .read(true)
    .write(true)
    .open("/dev/ttyS0")?;

  for step in SESSION {
    let mut request = [0];
    serial.read_exact(&mut request)?;
    let Ok(expected) = step.request();

    if request != [expected] {
      return Err("unexpected request".into());
    }

    let reply = match step {
      Operation::Join => {
        command(
          "wpa_supplicant",
          &["-B", "-f/sta.log", "-Dnl80211", "-iwlan0", "-c/sta.conf"],
        )?;
        wait_for("wpa_state=COMPLETED")?;
        b'j'
      }
      Operation::Fetch => peer::fetch(1)?,
      Operation::Suspend => {
        transition("disconnect", "wpa_state=DISCONNECTED")?;
        b's'
      }
      Operation::Resume => {
        transition("reconnect", "wpa_state=COMPLETED")?;
        b'r'
      }
      Operation::Refresh => peer::fetch(2)?,
      Operation::Stop => {
        if !server.wait()?.success() {
          return Err("peer failed".into());
        }

        b'x'
      }
    };
    writeln!(serial, "DRIVER {}", char::from(reply))?;
  }

  Ok(())
}

fn station(action: &str) -> Result<String> {
  let output = Command::new("/bin/wpa_cli")
    .args(["-p/run/wpa", "-iwlan0", action])
    .output()?;

  if !output.status.success() {
    return Err(format!("station {action} failed").into());
  }

  Ok(String::from_utf8(output.stdout)?)
}

fn transition(action: &str, state: &str) -> Result<()> {
  if station(action)?.trim() != "OK" {
    return Err("radio command rejected".into());
  }

  wait_for(state)
}

fn wait_for(state: &str) -> Result<()> {
  for _ in 0..85 {
    if station("status")?.lines().any(|line| line == state) {
      return Ok(());
    }

    std::thread::sleep(Duration::from_millis(100));
  }

  Err(format!("radio timed out waiting for {state}").into())
}
