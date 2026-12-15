//! End-to-end checks with independent NAS, viewer and simulator processes.
#![cfg(test)]
#[path = "daemon/maps.rs"]
mod maps;

use serde_json::Value;
use std::{
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Child, Command, Stdio},
    sync::mpsc,
    time::Duration,
};

struct Running {
    child: Child,
    lines: mpsc::Receiver<String>,
    reader: Option<std::thread::JoinHandle<()>>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.child.kill().ok();
        self.child.wait().ok();
        if let Some(reader) = self.reader.take() {
            reader.join().ok();
        }
    }
}

fn command(root: &Path, name: &str, op: &str) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_earth3d-mirror"));
    command
        .current_dir(root)
        .env_remove("SIMULATE_OFFLINE_SCENERY")
        .args(["--state", &format!("state-{name}"), op]);
    command
}

impl Running {
    fn start(command: &mut Command) -> Self {
        let mut child = command
            .stdout(Stdio::piped())
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let reader = BufReader::new(child.stdout.take().unwrap());
        let (tx, lines) = mpsc::channel();
        let reader = std::thread::Builder::new()
            .name("mirror-test-output".into())
            .spawn(move || {
                for line in reader.lines() {
                    if tx.send(line.unwrap()).is_err() {
                        break;
                    }
                }
            })
            .unwrap();
        Self {
            child,
            lines,
            reader: Some(reader),
        }
    }

    fn event(&self) -> Value {
        let line = self.lines.recv_timeout(Duration::from_secs(15)).unwrap();
        serde_json::from_str(&line).unwrap()
    }

    fn approve(&mut self) {
        self.child
            .stdin
            .as_mut()
            .unwrap()
            .write_all(b"TRUST\n")
            .unwrap();
    }

    fn success(&mut self) {
        assert!(self.child.wait().unwrap().success());
    }
}

fn pair(root: &Path, name: &str) {
    let mut server = Running::start(command(root, "host", "pair").args([
        "--peer",
        name,
        "--listen",
        "127.0.0.1:0",
    ]));
    let endpoint = server.event();
    let mut client = Running::start(command(root, name, "pair").args([
        "--peer",
        "nas",
        "--connect",
        endpoint["listening"].as_str().unwrap(),
    ]));
    let prompt = server.event();
    assert_eq!(
        prompt["compare"]
            .as_str()
            .unwrap()
            .split_whitespace()
            .count(),
        8
    );
    assert_eq!(prompt["compare"], client.event()["compare"]);
    server.approve();
    client.approve();
    assert_eq!(server.event()["enrolled"], name);
    assert_eq!(client.event()["enrolled"], "nas");
    client.success();
    server.success();
}

fn serve(root: &Path, limit: u64) -> Command {
    let mut cmd = command(root, "host", "serve");
    cmd.args([
        "--root",
        "host",
        "--app",
        "nas",
        "--peer",
        "viewer",
        "--peer",
        "simulator",
        "--layer",
        "model-city:mesh",
        "--layer",
        "model-city:buildings",
        "--listen",
        "127.0.0.1:0",
        "--hours",
        "1",
        "--rate-mib",
        "16",
        "--max-bytes",
        &limit.to_string(),
        "--allow-lan",
        "--external-power",
        "--unmetered",
    ]);
    cmd
}

fn refresh(root: &Path, name: &str, addr: &Value, size: u64) -> Running {
    Running::start(command(root, name, "refresh").args([
        "--root",
        name,
        "--app",
        name,
        "--region",
        "model-city",
        "--peer",
        "nas",
        "--connect",
        addr["listening"].as_str().unwrap(),
        "--publisher",
        "origin",
        "--max-bytes",
        &size.to_string(),
    ]))
}

#[test]
#[ignore = "release throughput with a generated regional MVT and MLT pair"]
fn concurrent_regional_installs() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let count = 65_536;
    let size = maps::prepare(root, count);
    pair(root, "viewer");
    pair(root, "simulator");
    install_both(root, size, count);
}

fn install_both(root: &Path, size: u64, count: u32) {
    let output = command(root, "host", "layers")
        .args(["--root", "host", "--app", "nas", "--offline"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let layers: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(layers["eligible"].as_array().unwrap().len(), 2);
    let mut server = Running::start(&mut serve(root, 2 * size));
    let addr = server.event();
    let started = std::time::Instant::now();
    let mut clients = Vec::new();
    for name in ["simulator", "viewer"] {
        clients.push((name, refresh(root, name, &addr, size)));
    }
    let result = server.event();
    let elapsed = started.elapsed();
    let mut hits = 0;
    for (name, mut client) in clients {
        let event = client.event();
        let report = &event["refresh"];
        assert_eq!(report["accepted_bytes"], size);
        assert_eq!(report["publisher_requests"], 0);
        assert_eq!(report["publisher_bytes"], 0);
        let blocks = report["mirror_hits"].as_u64().unwrap();
        assert!(blocks >= 2);
        hits += blocks;
        client.success();
        maps::verify(root, name);
        if count > 1 {
            assert!(blocks > 2);
            writeln!(
                std::io::stdout(),
                "{}",
                serde_json::json!({"client":name, "refresh":report})
            )
            .unwrap();
        }
    }
    let stats = &result["stopped"];
    assert_eq!(stats["blocks"], hits);
    assert_eq!(stats["completed_bytes"], 2 * size);
    assert_eq!(stats["charged_bytes"], 2 * size);
    assert_eq!(stats["rejected"], 0);
    server.success();
    assert!(elapsed.as_nanos() * (16 << 20) >= u128::from(2 * size) * 1_000_000_000);
    if count > 1 {
        writeln!(std::io::stdout(), "{}", serde_json::json!({"buildings":count, "serve_us":elapsed.as_micros(),"limit_mib_s":16,"server":stats})).unwrap();
    }
}

#[test]
fn one_nas_serves_compiled_vector_and_mesh_layers_to_two_separate_libraries() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let size = maps::prepare(root, 1);
    pair(root, "viewer");
    pair(root, "simulator");
    install_both(root, size, 1);
    let mut again = Running::start(&mut serve(root, size));
    assert_eq!(again.event()["clients"], 2);
    let forgotten = command(root, "host", "forget")
        .args(["--peer", "viewer", "--offline"])
        .output()
        .unwrap();
    assert!(forgotten.status.success());
    assert_eq!(again.event()["stopped"]["charged_bytes"], 0);
    again.success();
    assert!(!serve(root, size).output().unwrap().status.success());
}

#[test]
fn offline_mode_blocks_enrollment_before_creating_identity() {
    let tmp = tempfile::tempdir().unwrap();
    let result = command(tmp.path(), "host", "pair")
        .args(["--peer", "laptop", "--listen", "127.0.0.1:0", "--offline"])
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(result.stdout.is_empty());
    assert!(!tmp.path().join("state-host").exists());
}
