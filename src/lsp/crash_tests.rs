//! A server that dies on its own is noticed and marked failed.
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use std::time::Duration;

use super::client::LspClient;
use super::host::initialize_params;
use super::registry::ResolvedServerSpec;
use super::{LspEvent, LspHost, ProgressPhase};

/// Answers `initialize`, takes `initialized`, then dies like a crash.
const CRASHING_SERVER: &str = r#"#!/usr/bin/env python3
import sys, json
def read():
    headers = {}
    line = sys.stdin.buffer.readline()
    while line.strip():
        k, v = line.decode().split(":", 1)
        headers[k.lower()] = v.strip()
        line = sys.stdin.buffer.readline()
    return json.loads(sys.stdin.buffer.read(int(headers["content-length"])))
def send(o):
    b = json.dumps(o).encode()
    sys.stdout.buffer.write(b"Content-Length: %d\r\n\r\n" % len(b) + b)
    sys.stdout.buffer.flush()
msg = read()
send({"jsonrpc": "2.0", "id": msg["id"], "result": {"capabilities": {}}})
read()
sys.exit(3)
"#;

#[test]
fn a_crashed_server_is_marked_failed_once() {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("crashing-ls");
    std::fs::write(&script, CRASHING_SERVER).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let spec = ResolvedServerSpec {
        command: script.to_string_lossy().into_owned(),
        args: vec![],
        language_id: "x".into(),
        env: vec![],
    };
    let init = initialize_params(&[dir.path().to_path_buf()], &spec.command).unwrap();
    let (client, incoming) = LspClient::start(&spec, init).expect("fake server starts");
    let mut host = LspHost::default();
    let client = host.finish_start(&spec, client, incoming).unwrap();
    let id = Arc::as_ptr(&client) as usize;
    let key = spec.process_key().to_string();

    let events = host.events();
    let reported = loop {
        match events.recv_timeout(Duration::from_secs(10)) {
            Ok(LspEvent::Exited { server, id }) => break (server, id),
            Ok(_) => continue,
            Err(_) => panic!("the exit was never reported"),
        }
    };
    assert_eq!(reported, (key.clone(), id));

    assert!(
        !host.server_exited(&key, id.wrapping_add(8)),
        "a report about another process is ignored"
    );
    assert!(host.server_exited(&key, id));
    assert_eq!(
        host.progress(&key).map(|p| p.phase),
        Some(ProgressPhase::Error)
    );
    assert!(host.client_for_key(&key).is_none());
    assert!(!host.server_exited(&key, id), "reported once");
}
