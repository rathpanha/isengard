//! Minimal JSON-RPC LSP client over stdio (no Tokio).

use std::collections::HashMap;
use std::collections::VecDeque;
use std::io::{BufRead as _, BufReader};
use std::process::{Child, ChildStdin, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use anyhow::{Context as _, anyhow, bail};
use lsp_types::notification::{Initialized, Notification as _};
use lsp_types::request::{Initialize, Request as _, Shutdown};
use lsp_types::{InitializeParams, InitializedParams};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::protocol::{read_message, write_message};
use super::registry::ResolvedServerSpec;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// Lines of server stderr kept to explain an unexpected exit.
const STDERR_TAIL: usize = 15;

type PendingTx = flume::Sender<Result<Value, String>>;
type PendingMap = HashMap<i64, PendingTx>;

#[derive(Debug)]
pub enum Incoming {
    Notification {
        method: String,
        params: Value,
    },
    /// Server → client request; caller must [`LspClient::respond`] or [`LspClient::respond_error`].
    ServerRequest {
        id: Value,
        method: String,
        params: Value,
    },
}

pub struct LspClient {
    stdin: Mutex<ChildStdin>,
    pending: Arc<Mutex<PendingMap>>,
    next_id: AtomicI64,
    child: Mutex<Child>,
    /// The server's answer to `initialize` (its capabilities).
    init_result: Value,
    alive: Arc<AtomicBool>,
    _reader: JoinHandle<()>,
}

impl LspClient {
    /// Spawn `spec.command`, initialize, and return the client plus an event channel.
    pub fn start(
        spec: &ResolvedServerSpec,
        init: InitializeParams,
    ) -> anyhow::Result<(Self, flume::Receiver<Incoming>)> {
        // Prefer app-local install, then PATH (see `install::resolve_command`).
        let command = super::install::resolve_command(&spec.command)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| spec.command.clone());

        // Catch rustup shims / missing components before we block on initialize.
        preflight(&command)?;

        // npm-packaged servers are `#!/usr/bin/env node` scripts: run them on Bun.
        let (program, args) = crate::runtime::run_on_bun(command.clone().into(), spec.args.clone());
        let mut child = crate::process::command(&program)
            .args(&args)
            .envs(spec.env.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| format!("spawn `{command}` (app-local or PATH)"))?;

        let stdin = child.stdin.take().context("LSP stdin")?;
        let stdout = child.stdout.take().context("LSP stdout")?;
        // Keep the server's stderr: a JVM / launcher that fails to start says
        // why only there. It goes to the log and into the "exited" error.
        let stderr_tail: Arc<Mutex<VecDeque<String>>> = Arc::default();
        let stderr_thread = child.stderr.take().map(|stderr| {
            let tail = stderr_tail.clone();
            let name = command.clone();
            thread::spawn(move || {
                for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                    log::warn!("{name} stderr: {line}");
                    if let Ok(mut tail) = tail.lock() {
                        if tail.len() == STDERR_TAIL {
                            tail.pop_front();
                        }
                        tail.push_back(line);
                    }
                }
            })
        });

        let pending: Arc<Mutex<PendingMap>> = Arc::new(Mutex::new(HashMap::new()));
        let alive = Arc::new(AtomicBool::new(true));
        let (incoming_tx, incoming_rx) = flume::unbounded();

        let pending_reader = pending.clone();
        let alive_reader = alive.clone();
        let reader = thread::Builder::new()
            .name("isengard-lsp-read".into())
            .spawn(move || {
                let mut reader = BufReader::new(stdout);
                while alive_reader.load(Ordering::SeqCst) {
                    let body = match read_message(&mut reader) {
                        Ok(Some(b)) => b,
                        Ok(None) => break,
                        Err(err) => {
                            log::warn!("LSP read error: {err:#}");
                            break;
                        }
                    };
                    if let Err(err) = dispatch_message(&body, &pending_reader, &incoming_tx) {
                        log::warn!("LSP dispatch: {err:#}");
                    }
                }
                alive_reader.store(false, Ordering::SeqCst);
                // stderr closes with the process; let it finish so the tail is complete.
                if let Some(thread) = stderr_thread {
                    let _ = thread.join();
                }
                let reason = exit_reason(&stderr_tail);
                // Fail any waiters so UI tasks don't hang.
                if let Ok(mut map) = pending_reader.lock() {
                    for (_, tx) in map.drain() {
                        let _ = tx.send(Err(reason.clone()));
                    }
                }
            })
            .context("spawn LSP reader thread")?;

        let mut client = Self {
            stdin: Mutex::new(stdin),
            pending,
            next_id: AtomicI64::new(1),
            child: Mutex::new(child),
            init_result: Value::Null,
            alive,
            _reader: reader,
        };

        client.init_result = client.request_raw(Initialize::METHOD, init)?;
        client.notify(Initialized::METHOD, InitializedParams {})?;

        Ok((client, incoming_rx))
    }

    /// OS process id of the server (memory probes in the Java baseline test).
    #[cfg(test)]
    pub fn pid(&self) -> Option<u32> {
        self.child.lock().ok().map(|c| c.id())
    }

    /// Commands the server offers `workspace/executeCommand` (from `initialize`).
    #[cfg(test)]
    pub fn execute_commands(&self) -> Vec<String> {
        self.init_result["capabilities"]["executeCommandProvider"]["commands"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|c| c.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }

    pub fn notify<P: Serialize>(&self, method: &str, params: P) -> anyhow::Result<()> {
        let msg = json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
        });
        self.write_json(&msg)
    }

    pub fn request<R>(&self, params: R::Params) -> anyhow::Result<R::Result>
    where
        R: lsp_types::request::Request,
        R::Params: Serialize,
        R::Result: DeserializeOwned,
    {
        let value = self.request_raw(R::METHOD, params)?;
        serde_json::from_value(value).context("decode LSP result")
    }

    pub fn request_raw<P: Serialize>(&self, method: &str, params: P) -> anyhow::Result<Value> {
        if !self.is_alive() {
            bail!("language server is not running");
        }
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = flume::bounded(1);
        self.pending
            .lock()
            .map_err(|_| anyhow!("LSP pending lock poisoned"))?
            .insert(id, tx);

        let msg = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        if let Err(err) = self.write_json(&msg) {
            self.pending.lock().ok().map(|mut m| m.remove(&id));
            return Err(err);
        }

        match rx.recv_timeout(REQUEST_TIMEOUT) {
            Ok(Ok(value)) => Ok(value),
            Ok(Err(msg)) => bail!("{msg}"),
            Err(_) => {
                self.pending.lock().ok().map(|mut m| m.remove(&id));
                bail!("LSP request `{method}` timed out")
            }
        }
    }

    pub fn respond(&self, id: Value, result: Value) -> anyhow::Result<()> {
        self.write_json(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": result,
        }))
    }

    pub fn respond_error(&self, id: Value, message: &str) -> anyhow::Result<()> {
        self.write_json(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": -32601, "message": message },
        }))
    }

    pub fn shutdown(&self) {
        if !self.is_alive() {
            return;
        }
        let _ = self.request::<Shutdown>(());
        let _ = self.notify("exit", json!(null));
        self.alive.store(false, Ordering::SeqCst);
        if let Ok(mut child) = self.child.lock() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn write_json(&self, value: &Value) -> anyhow::Result<()> {
        let body = serde_json::to_vec(value).context("serialize LSP message")?;
        let mut stdin = self
            .stdin
            .lock()
            .map_err(|_| anyhow!("LSP stdin lock poisoned"))?;
        write_message(&mut *stdin, &body).context("write LSP message")?;
        Ok(())
    }
}

impl Drop for LspClient {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// "language server exited", plus the last stderr lines when it printed any.
fn exit_reason(tail: &Mutex<VecDeque<String>>) -> String {
    let lines: Vec<String> = tail
        .lock()
        .map(|t| t.iter().filter(|l| !l.trim().is_empty()).cloned().collect())
        .unwrap_or_default();
    if lines.is_empty() {
        "language server exited".into()
    } else {
        format!("language server exited: {}", lines.join(" | "))
    }
}

fn preflight(command: &str) -> anyhow::Result<()> {
    let path = std::path::Path::new(command);
    if !path.is_file() {
        // Basename only — try resolve (app-local then PATH).
        let resolved = super::install::resolve_command(command).ok_or_else(|| {
            anyhow!(
                "`{command}` not found (app-local or PATH) — use Install or install it yourself"
            )
        })?;
        return preflight(&resolved.to_string_lossy());
    }
    // rustup installs a PATH shim that exists before the real component.
    // App-local downloads are real binaries — skip the shim check for those.
    let basename = path.file_name().and_then(|n| n.to_str()).unwrap_or(command);
    if basename == "rust-analyzer" && !super::install::is_app_local("rust-analyzer") {
        let status = crate::process::command(command)
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .context("`rust-analyzer --version`")?;
        if !status.success() {
            bail!(
                "`rust-analyzer` is not installed — use Install in Isengard or `rustup component add rust-analyzer`"
            );
        }
    }
    Ok(())
}

fn dispatch_message(
    body: &[u8],
    pending: &Mutex<PendingMap>,
    incoming: &flume::Sender<Incoming>,
) -> anyhow::Result<()> {
    let msg: Value = serde_json::from_slice(body).context("parse LSP JSON")?;
    let method = msg.get("method").and_then(|m| m.as_str());
    let id = msg.get("id").cloned();

    if let Some(method) = method {
        if let Some(id) = id {
            // Server request
            let params = msg.get("params").cloned().unwrap_or(Value::Null);
            let _ = incoming.send(Incoming::ServerRequest {
                id,
                method: method.to_string(),
                params,
            });
        } else {
            let params = msg.get("params").cloned().unwrap_or(Value::Null);
            let _ = incoming.send(Incoming::Notification {
                method: method.to_string(),
                params,
            });
        }
        return Ok(());
    }

    // Response to our request
    let Some(id_val) = id else {
        bail!("LSP message with neither method nor id");
    };
    let id = id_val
        .as_i64()
        .or_else(|| id_val.as_u64().map(|u| u as i64))
        .context("LSP response id")?;
    let tx = pending
        .lock()
        .map_err(|_| anyhow!("pending lock poisoned"))?
        .remove(&id);
    let Some(tx) = tx else {
        log::debug!("LSP response for unknown id {id}");
        return Ok(());
    };
    if let Some(err) = msg.get("error") {
        let message = err
            .get("message")
            .and_then(|m| m.as_str())
            .unwrap_or("LSP error")
            .to_string();
        let _ = tx.send(Err(message));
    } else {
        let result = msg.get("result").cloned().unwrap_or(Value::Null);
        let _ = tx.send(Ok(result));
    }
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// A launcher that dies at start-up (bad JVM, missing jar…) explains itself
    /// only on stderr; that text must reach the error the user sees.
    #[test]
    fn exit_error_carries_the_servers_stderr() {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("server.sh");
        std::fs::write(
            &script,
            "#!/bin/sh\necho 'Unsupported class file version' >&2\nexit 1\n",
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let spec = ResolvedServerSpec {
            command: script.to_string_lossy().into_owned(),
            args: vec![],
            language_id: "java".into(),
            env: vec![],
        };
        let err = LspClient::start(&spec, InitializeParams::default())
            .err()
            .expect("server exits before initialize");
        let text = format!("{err:#}");
        assert!(text.contains("Unsupported class file version"), "{text}");
    }
}
