use std::net::{SocketAddr, TcpStream};
use std::os::unix::process::CommandExt as _;
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
pub struct Remote {
    pub ssh: String,
    pub forward: Vec<(u16, String, u16)>,
}

fn settings() -> Value {
    let file = std::env::home_dir().map(|home| home.join(".tau/settings.json"));
    file.and_then(|f| std::fs::read_to_string(f).ok()).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

fn forward(entry: &Value) -> Option<(u16, String, u16)> {
    if let Some(port) = entry.as_u64() {
        let port = u16::try_from(port).ok()?;
        return Some((port, "localhost".into(), port));
    }
    let parts: Vec<&str> = entry.as_str()?.split(':').collect();
    match parts[..] {
        [port] => Some((port.parse().ok()?, "localhost".into(), port.parse().ok()?)),
        [local, remote] => Some((local.parse().ok()?, "localhost".into(), remote.parse().ok()?)),
        [local, host, remote] => Some((local.parse().ok()?, host.into(), remote.parse().ok()?)),
        _ => None,
    }
}

pub fn configured() -> Option<Remote> {
    let remote = &settings()["remote"];
    let ssh = remote["ssh"].as_str().filter(|s| !s.trim().is_empty())?.to_string();
    let forward = remote["forward"].as_array().into_iter().flatten().filter_map(forward).collect();
    Some(Remote { ssh, forward })
}

static STARTED: OnceLock<Option<Remote>> = OnceLock::new();

pub fn start() {
    STARTED.get_or_init(|| {
        let remote = configured()?;
        if remote.forward.is_empty() {
            return Some(remote);
        }
        let keep = remote.clone();
        std::thread::Builder::new().name("ssh tunnel".into()).spawn(move || tunnel(&keep)).ok()?;
        Some(remote)
    });
}

fn tunnel(remote: &Remote) {
    let mut wait = Duration::from_secs(1);
    loop {
        let began = Instant::now();
        let mut command = Command::new("ssh");
        command.args(["-N", "-T", "-o", "BatchMode=yes", "-o", "ExitOnForwardFailure=yes", "-o", "ServerAliveInterval=15", "-o", "ServerAliveCountMax=3"]);
        for (local, host, port) in &remote.forward {
            command.arg("-L").arg(format!("127.0.0.1:{local}:{host}:{port}"));
        }
        command.arg(&remote.ssh).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).process_group(0);
        match command.spawn() {
            Ok(child) => {
                let pgid = child.id() as i32;
                crate::reaper::watch(pgid);
                let output = child.wait_with_output();
                crate::reaper::forget(pgid);
                if let Ok(output) = output {
                    let said = String::from_utf8_lossy(&output.stderr);
                    let said = said.trim();
                    eprintln!("tau: the ssh tunnel to {} ended{}{said}", remote.ssh, if said.is_empty() { "" } else { ": " });
                }
            }
            Err(e) => eprintln!("tau: couldn't start ssh: {e}"),
        }
        wait = if began.elapsed() > Duration::from_secs(60) { Duration::from_secs(1) } else { (wait * 2).min(Duration::from_secs(30)) };
        std::thread::sleep(wait);
    }
}

pub fn ready(within: Duration) -> bool {
    let Some(Some(remote)) = STARTED.get() else { return true };
    let Some((port, _, _)) = remote.forward.first() else { return true };
    let at = SocketAddr::from(([127, 0, 0, 1], *port));
    let until = Instant::now() + within;
    loop {
        if TcpStream::connect_timeout(&at, Duration::from_millis(200)).is_ok() {
            return true;
        }
        if Instant::now() >= until {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}
