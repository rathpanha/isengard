//! The few `docker` CLI calls behind the sidebar's Docker view: list every
//! container, start some, stop some. All of them block, so call them off the
//! UI thread.
use std::io::ErrorKind;
use std::path::Path;

const FORMAT: &str = "{{.ID}}\t{{.Names}}\t{{.Image}}\t{{.State}}\t{{.Status}}\t\
                      {{.Label \"com.docker.compose.project\"}}";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Container {
    pub id: String,
    pub name: String,
    pub image: String,
    /// `created`, `running`, `paused`, `restarting`, `exited`, `removing`, `dead`.
    pub state: String,
    /// Docker's own summary, such as `Up 2 hours (healthy)`.
    pub status: String,
    /// Compose project, `None` for a container started on its own.
    pub project: Option<String>,
}

impl Container {
    /// The name without the `<project>-` prefix Compose adds.
    pub fn short_name(&self) -> &str {
        self.project
            .as_deref()
            .and_then(|p| self.name.strip_prefix(p))
            .and_then(|rest| rest.strip_prefix(['-', '_']))
            .unwrap_or(&self.name)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Start,
    Stop,
}

impl Op {
    /// Whether `docker start` / `docker stop` makes sense for `container`.
    pub fn applies_to(self, container: &Container) -> bool {
        match self {
            Op::Start => matches!(container.state.as_str(), "created" | "exited"),
            Op::Stop => matches!(
                container.state.as_str(),
                "running" | "paused" | "restarting"
            ),
        }
    }

    fn verb(self) -> &'static str {
        match self {
            Op::Start => "start",
            Op::Stop => "stop",
        }
    }
}

/// Every container of the engine, running or not: by compose project, then
/// name, with the ones outside a project last.
pub fn list(program: &Path) -> Result<Vec<Container>, String> {
    run(program, &["ps", "-a", "--no-trunc", "--format", FORMAT]).map(|out| parse(&out))
}

/// `docker start|stop <ids…>`. Docker tries every id even when one fails.
pub fn act(program: &Path, op: Op, ids: &[String]) -> Result<(), String> {
    let mut args = vec![op.verb()];
    args.extend(ids.iter().map(String::as_str));
    run(program, &args).map(drop)
}

/// Memory and CPU of one running container.
#[derive(Clone, Debug, PartialEq)]
pub struct Stat {
    pub name: String,
    /// Bytes, without the reclaimable file cache (as `docker stats` counts it).
    pub mem: u64,
    /// Percent of one core.
    pub cpu: f32,
}

/// Whether there is an engine worth asking unprompted. On Linux, any `docker`
/// call starts a socket-activated daemon, so it must already be running.
pub fn engine_running() -> bool {
    !cfg!(target_os = "linux") || Path::new("/var/run/docker.pid").exists()
}

/// `docker stats` of the running containers. Takes about two seconds.
pub fn stats(program: &Path) -> Result<Vec<Stat>, String> {
    const FORMAT: &str = "{{.Name}}\t{{.MemUsage}}\t{{.CPUPerc}}";
    run(program, &["stats", "--no-stream", "--format", FORMAT]).map(|out| parse_stats(&out))
}

/// Lines such as `web\t449.8MiB / 30.95GiB\t7.01%`; unreadable ones (a
/// container that just stopped shows `--`) are left out.
fn parse_stats(out: &str) -> Vec<Stat> {
    out.lines()
        .filter_map(|line| {
            let mut fields = line.split('\t');
            let name = fields.next()?.to_string();
            let mem = parse_size(fields.next()?.split('/').next()?.trim())?;
            let cpu = fields.next()?.trim().strip_suffix('%')?.parse().ok()?;
            Some(Stat { name, mem, cpu })
        })
        .collect()
}

/// `18.94MiB` in bytes.
fn parse_size(text: &str) -> Option<u64> {
    let unit_at = text.find(|c: char| c.is_ascii_alphabetic())?;
    let (number, unit) = text.split_at(unit_at);
    let scale: u64 = match unit {
        "B" => 1,
        "KiB" => 1 << 10,
        "MiB" => 1 << 20,
        "GiB" => 1 << 30,
        "TiB" => 1 << 40,
        _ => return None,
    };
    Some((number.parse::<f64>().ok()? * scale as f64) as u64)
}

/// The arguments for one call. Linux has a native engine, so it is asked for
/// even when Docker Desktop's context is the selected one.
fn full_args<'a>(args: &[&'a str]) -> Vec<&'a str> {
    let context: &[&str] = if cfg!(target_os = "linux") {
        &["--context", "default"]
    } else {
        &[]
    };
    context.iter().chain(args).copied().collect()
}

fn run(program: &Path, args: &[&str]) -> Result<String, String> {
    let out = crate::process::command(program)
        .args(full_args(args))
        .output()
        .map_err(|e| match e.kind() {
            ErrorKind::NotFound => "Docker isn't installed (no `docker` command).".to_string(),
            _ => format!("Couldn't run docker: {e}"),
        })?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(error_message(&String::from_utf8_lossy(&out.stderr)))
    }
}

/// One short line out of what docker printed on stderr.
fn error_message(stderr: &str) -> String {
    if stderr.contains("permission denied") {
        return "Permission denied. Add your user to the `docker` group, then log in again."
            .to_string();
    }
    let line = stderr
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("docker failed");
    let line = line
        .strip_prefix("Error response from daemon: ")
        .unwrap_or(line);
    match line.char_indices().nth(200) {
        Some((end, _)) => format!("{}…", &line[..end]),
        None => line.to_string(),
    }
}

fn parse(out: &str) -> Vec<Container> {
    let mut list: Vec<Container> = out
        .lines()
        .filter_map(|line| {
            let mut fields = line.split('\t');
            let mut next = || fields.next().map(str::to_string);
            Some(Container {
                id: next().filter(|id| !id.is_empty())?,
                name: next()?,
                image: short_image(next()?),
                state: next()?,
                status: next()?,
                project: next().filter(|p| !p.is_empty()),
            })
        })
        .collect();
    list.sort_by(|a, b| {
        (a.project.is_none(), &a.project, &a.name).cmp(&(b.project.is_none(), &b.project, &b.name))
    });
    list
}

/// An image whose tag moved on is listed by its full digest: cut that to the
/// usual 12 characters.
fn short_image(image: String) -> String {
    match image.strip_prefix("sha256:").and_then(|hex| hex.get(..12)) {
        Some(short) => short.to_string(),
        None => image,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn container(state: &str) -> Container {
        Container {
            id: "1".into(),
            name: "shop-db-1".into(),
            image: "postgres:16".into(),
            state: state.into(),
            status: String::new(),
            project: Some("shop".into()),
        }
    }

    #[test]
    fn parses_and_sorts_by_project_then_name() {
        let out = "c\tloner\tredis\trunning\tUp 1 second\t\n\
                   b\tweb-b-1\tnginx\texited\tExited (0)\tweb\n\
                   a\tapp-a-1\tnginx\trunning\tUp\tapp\n\
                   \n";
        let list = parse(out);
        let names: Vec<_> = list.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["app-a-1", "web-b-1", "loner"]);
        assert_eq!(list[0].project.as_deref(), Some("app"));
        assert_eq!(list[0].short_name(), "a-1");
        assert_eq!(list[2].project, None);
        assert_eq!(list[2].short_name(), "loner");
    }

    #[test]
    fn a_digest_image_is_shortened() {
        let out = "a\tx\tsha256:7f4da0fc94bcece205a8c0b6\texited\tExited (0)\t\n";
        assert_eq!(parse(out)[0].image, "7f4da0fc94bc");
    }

    #[test]
    fn start_and_stop_follow_the_state() {
        for (state, start, stop) in [
            ("created", true, false),
            ("exited", true, false),
            ("running", false, true),
            ("paused", false, true),
            ("restarting", false, true),
            ("dead", false, false),
            ("removing", false, false),
        ] {
            let c = container(state);
            assert_eq!(Op::Start.applies_to(&c), start, "{state}");
            assert_eq!(Op::Stop.applies_to(&c), stop, "{state}");
        }
    }

    #[test]
    fn reads_memory_and_cpu_from_stats() {
        let out = "web\t449.8MiB / 30.95GiB\t7.01%\n\
                   db\t1.5GiB / 30.95GiB\t0.00%\n\
                   gone\t-- / --\t--\n";
        let stats = parse_stats(out);
        assert_eq!(stats.len(), 2);
        assert_eq!(stats[0].mem, (449.8 * 1048576.) as u64);
        assert_eq!(stats[0].cpu, 7.01);
        assert_eq!((stats[1].name.as_str(), stats[1].mem), ("db", 3 << 29));
        assert_eq!(parse_size("512B"), Some(512));
        assert_eq!(parse_size("2KiB"), Some(2048));
    }

    /// Real engine, read only:
    /// `cargo test -- --ignored --nocapture real_engine_stats`.
    #[test]
    #[ignore]
    fn real_engine_stats() {
        for stat in stats(Path::new("docker")).unwrap() {
            println!("{stat:?}");
        }
    }

    #[test]
    fn linux_asks_the_native_engine() {
        let args = full_args(&["stop", "a"]);
        if cfg!(target_os = "linux") {
            assert_eq!(args, ["--context", "default", "stop", "a"]);
        } else {
            assert_eq!(args, ["stop", "a"]);
        }
    }

    #[test]
    fn errors_are_one_short_line() {
        assert_eq!(
            error_message("Error response from daemon: port is taken\nfailed to start\n"),
            "port is taken"
        );
        assert!(error_message("permission denied while trying to connect").contains("group"));
        assert_eq!(error_message(&"x".repeat(500)).chars().count(), 201);
        let missing = list(Path::new("/nonexistent/docker")).unwrap_err();
        assert!(missing.contains("isn't installed"), "{missing}");
    }

    /// Real engine. Only touches the containers named in
    /// `ISENGARD_DOCKER_TEST_IDS` (space separated), which must be stopped:
    /// `cargo test -- --ignored --nocapture real_engine_starts_and_stops`.
    #[test]
    #[ignore]
    fn real_engine_starts_and_stops() {
        let program = Path::new("docker");
        let ids: Vec<String> = std::env::var("ISENGARD_DOCKER_TEST_IDS")
            .expect("ISENGARD_DOCKER_TEST_IDS")
            .split_whitespace()
            .map(str::to_string)
            .collect();
        let states = || -> Vec<String> {
            let all = list(program).unwrap();
            ids.iter()
                .map(|id| all.iter().find(|c| &c.id == id).expect("id").state.clone())
                .collect()
        };
        println!("before: {:?}", states());
        act(program, Op::Start, &ids).unwrap();
        assert!(states().iter().all(|s| s == "running"), "{:?}", states());
        println!("started: {:?}", states());
        act(program, Op::Stop, &ids).unwrap();
        assert!(states().iter().all(|s| s == "exited"), "{:?}", states());
        println!("stopped: {:?}", states());
        let bad = act(program, Op::Start, &["isengard-no-such".to_string()]).unwrap_err();
        println!("unknown id: {bad}");
    }
}
