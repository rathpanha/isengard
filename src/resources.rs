//! RAM / CPU used by the editor and by what it started: one row per terminal
//! tab (shell + everything it runs), language server, and the agent.
//!
//! [`Sampler`] reads the process table; [`attribute`] is the pure part that
//! splits it into rows, so it is tested with a made-up table.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

/// What a process (and its descendants) is counted under.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Bucket {
    /// The editor process itself.
    Editor,
    /// A language server, by its key (`jdtls`, `rust-analyzer`, …).
    Server(String),
    /// The agent subprocess.
    Agent,
    /// A service / Maven / Gradle task tab (terminal tab id).
    Task(usize),
    /// A plain shell tab (terminal tab id).
    Shell(usize),
    /// Anything else we started.
    Other,
}

/// One process, as read from the OS.
#[derive(Debug, Clone)]
pub struct ProcInfo {
    pub pid: u32,
    pub ppid: u32,
    pub name: String,
    /// Space-joined command line (may be empty when unreadable).
    pub cmd: String,
    /// Resident memory in bytes.
    pub mem: u64,
    /// Percent of the whole machine (all cores busy = 100).
    pub cpu: f32,
    /// Process start time (seconds since the epoch): with the pid it tells a
    /// process from a later one that reused the pid.
    pub start: u64,
    /// Exited but not yet reaped: gone as far as a port is concerned.
    pub zombie: bool,
}

/// A process we may have to end later: its pid and start time.
pub type Pid = (u32, u64);

/// A process whose whole subtree belongs to `bucket`.
#[derive(Debug, Clone)]
pub struct Root {
    pub bucket: Bucket,
    pub pid: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub bucket: Bucket,
    pub mem: u64,
    pub cpu: f32,
    pub procs: usize,
    /// The biggest non-shell process, e.g. `node (next)` or `java`.
    pub top: Option<String>,
    /// Every process counted in this row.
    pub pids: Vec<Pid>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Usage {
    pub rows: Vec<Row>,
}

impl Usage {
    pub fn total_mem(&self) -> u64 {
        self.rows.iter().map(|r| r.mem).sum()
    }

    pub fn total_cpu(&self) -> f32 {
        self.rows.iter().map(|r| r.cpu).sum()
    }

    /// What the UI shows (MB and whole percent); an unchanged value needs no repaint.
    pub fn signature(&self) -> Vec<(Bucket, u64, u32)> {
        self.rows
            .iter()
            .map(|r| {
                (
                    r.bucket.clone(),
                    r.mem / (1024 * 1024),
                    (r.cpu * 10.).round() as u32,
                )
            })
            .collect()
    }

    /// Like [`Self::signature`], limited to the rows `keep` accepts.
    pub fn signature_of(&self, keep: impl Fn(&Bucket) -> bool) -> Vec<(Bucket, u64, u32)> {
        self.signature()
            .into_iter()
            .filter(|(bucket, ..)| keep(bucket))
            .collect()
    }

    pub fn row(&self, bucket: &Bucket) -> Option<&Row> {
        self.rows.iter().find(|r| &r.bucket == bucket)
    }
}

const SHELLS: &[&str] = &[
    "sh",
    "bash",
    "zsh",
    "fish",
    "dash",
    "cmd",
    "conhost",
    "openconsole",
    "powershell",
    "pwsh",
];

fn is_shell(name: &str) -> bool {
    let name = name.to_lowercase();
    let stem = name.strip_suffix(".exe").unwrap_or(&name);
    SHELLS.contains(&stem)
}

/// `node (next)` for interpreters (first non-flag argument), else the name.
fn describe(p: &ProcInfo) -> String {
    let name = p.name.strip_suffix(".exe").unwrap_or(&p.name);
    let interpreter = ["node", "python", "python3", "ruby", "deno", "bun", "php"];
    if interpreter.contains(&name)
        && let Some(arg) = p
            .cmd
            .split_whitespace()
            .skip(1)
            .find(|a| !a.starts_with('-'))
    {
        let file = arg.rsplit(['/', '\\']).next().unwrap_or(arg);
        return format!("{name} ({file})");
    }
    name.to_string()
}

fn agent_like(p: &ProcInfo) -> bool {
    let text = format!("{} {}", p.name, p.cmd).to_lowercase();
    ["claude", "codex", "acp"].iter().any(|k| text.contains(k))
}

/// Split the process table into rows. `me` is the editor's pid; every row but
/// `Editor` is a subtree of `me`. A pid claimed by an earlier root is not
/// counted again.
pub fn attribute(table: &[ProcInfo], me: u32, roots: &[Root]) -> Usage {
    let by_pid: HashMap<u32, &ProcInfo> = table.iter().map(|p| (p.pid, p)).collect();
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    for p in table {
        children.entry(p.ppid).or_default().push(p.pid);
    }
    let mut owner: HashMap<u32, Bucket> = HashMap::new();
    let claim = |owner: &mut HashMap<u32, Bucket>, root: u32, bucket: &Bucket| {
        let mut stack = vec![root];
        while let Some(pid) = stack.pop() {
            if !by_pid.contains_key(&pid) || owner.contains_key(&pid) || pid == me {
                continue;
            }
            owner.insert(pid, bucket.clone());
            stack.extend(children.get(&pid).into_iter().flatten().copied());
        }
    };
    for root in roots {
        claim(&mut owner, root.pid, &root.bucket);
    }
    // What is left under the editor: the agent, or something we do not know.
    for child in children.get(&me).into_iter().flatten() {
        if owner.contains_key(child) {
            continue;
        }
        let bucket = if agent_like(by_pid[child]) {
            Bucket::Agent
        } else {
            Bucket::Other
        };
        claim(&mut owner, *child, &bucket);
    }
    if by_pid.contains_key(&me) {
        owner.insert(me, Bucket::Editor);
    }

    let mut rows: Vec<Row> = Vec::new();
    let mut index: HashMap<Bucket, usize> = HashMap::new();
    let mut top_mem: HashMap<Bucket, u64> = HashMap::new();
    // Stable order: by pid, so rows do not jump around between samples.
    let mut pids: Vec<u32> = owner.keys().copied().collect();
    pids.sort_unstable();
    for pid in pids {
        let (p, bucket) = (by_pid[&pid], &owner[&pid]);
        let at = *index.entry(bucket.clone()).or_insert_with(|| {
            rows.push(Row {
                bucket: bucket.clone(),
                mem: 0,
                cpu: 0.,
                procs: 0,
                top: None,
                pids: Vec::new(),
            });
            rows.len() - 1
        });
        let row = &mut rows[at];
        row.mem += p.mem;
        row.cpu += p.cpu;
        row.procs += 1;
        if !is_daemon(p) {
            row.pids.push((p.pid, p.start));
        }
        if *bucket != Bucket::Editor
            && !is_shell(&p.name)
            && top_mem.get(bucket).is_none_or(|best| p.mem >= *best)
        {
            top_mem.insert(bucket.clone(), p.mem);
            row.top = Some(describe(p));
        }
    }
    Usage { rows }
}

/// Build daemons are meant to outlive the task that started them (the next
/// build reuses them), so they are never part of "what to stop".
fn is_daemon(p: &ProcInfo) -> bool {
    [
        "org.gradle.launcher.daemon",
        "org.mvndaemon.mvnd.daemon",
        "KotlinCompileDaemon",
    ]
    .iter()
    .any(|k| p.cmd.contains(k))
}

/// `root` and everything below it, except build daemons.
pub fn descendants(table: &[ProcInfo], root: u32) -> Vec<Pid> {
    let mut children: HashMap<u32, Vec<&ProcInfo>> = HashMap::new();
    for p in table {
        children.entry(p.ppid).or_default().push(p);
    }
    let mut out: Vec<Pid> = Vec::new();
    let mut stack = vec![root];
    while let Some(pid) = stack.pop() {
        if out.iter().any(|(seen, _)| *seen == pid) {
            continue;
        }
        if let Some(p) = table.iter().find(|p| p.pid == pid) {
            if is_daemon(p) {
                continue;
            }
            out.push((p.pid, p.start));
        }
        stack.extend(children.get(&pid).into_iter().flatten().map(|c| c.pid));
    }
    out
}

/// Which of `pids` still run (same pid *and* start time, not a zombie).
pub fn alive(table: &[ProcInfo], pids: &[Pid]) -> Vec<Pid> {
    pids.iter()
        .copied()
        .filter(|(pid, start)| {
            table
                .iter()
                .any(|p| p.pid == *pid && p.start == *start && !p.zombie)
        })
        .collect()
}

/// Memory above the starting level that makes a trim worth doing.
const TRIM_ABOVE: u64 = 512 * 1024 * 1024;
/// A trim walks every allocator arena, so it is not done on every sample.
const TRIM_EVERY: Duration = Duration::from_secs(30);

/// Whether to hand freed memory back to the OS. `floor` is the editor's size at
/// start, `since_last` the time since the previous trim (`None`: never).
fn should_trim(mem: u64, floor: u64, since_last: Option<Duration>) -> bool {
    mem >= floor.saturating_add(TRIM_ABOVE) && since_last.is_none_or(|t| t >= TRIM_EVERY)
}

/// glibc keeps what the editor frees (one arena per thread), so after a spike
/// the process stays big. Other allocators are left alone.
fn trim_heap() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: `malloc_trim` is thread safe and only releases free memory.
    unsafe {
        libc::malloc_trim(0);
    }
}

/// Reads the OS process table. CPU % needs two reads, so the first sample shows 0.
pub struct Sampler {
    sys: System,
    /// Logical cores: `sysinfo` reports percent of one core, we show the machine.
    cores: f32,
    /// The editor's memory at the first sample.
    floor: Option<u64>,
    trimmed: Option<Instant>,
}

impl Sampler {
    pub fn new() -> Self {
        Self {
            sys: System::new(),
            cores: std::thread::available_parallelism().map_or(1, |n| n.get()) as f32,
            floor: None,
            trimmed: None,
        }
    }

    pub fn table(&mut self) -> Vec<ProcInfo> {
        self.sys.refresh_processes_specifics(
            ProcessesToUpdate::All,
            ProcessRefreshKind::new()
                .with_cpu()
                .with_memory()
                .with_cmd(UpdateKind::OnlyIfNotSet),
        );
        self.sys
            .processes()
            .iter()
            // Linux lists every thread as a process of its own, each with the
            // whole process's memory: counting them would multiply the RAM.
            .filter(|(_, p)| p.thread_kind().is_none())
            .map(|(pid, p)| ProcInfo {
                pid: pid.as_u32(),
                ppid: p.parent().map_or(0, |p| p.as_u32()),
                name: p.name().to_string_lossy().into_owned(),
                cmd: p
                    .cmd()
                    .iter()
                    .map(|a| a.to_string_lossy())
                    .collect::<Vec<_>>()
                    .join(" "),
                mem: p.memory(),
                cpu: p.cpu_usage() / self.cores,
                start: p.start_time(),
                zombie: p.status() == sysinfo::ProcessStatus::Zombie,
            })
            .collect()
    }

    /// `root` and its descendants right now.
    pub fn descendants_of(&mut self, root: u32) -> Vec<Pid> {
        descendants(&self.table(), root)
    }

    /// The subset of `pids` that still run.
    pub fn alive(&mut self, pids: &[Pid]) -> Vec<Pid> {
        alive(&self.table(), pids)
    }

    pub fn sample(&mut self, roots: &[Root]) -> Usage {
        let table = self.table();
        let usage = attribute(&table, std::process::id(), roots);
        if let Some(editor) = usage.row(&Bucket::Editor) {
            self.trim_if_grown(editor.mem);
        }
        usage
    }

    fn trim_if_grown(&mut self, mem: u64) {
        let floor = *self.floor.get_or_insert(mem);
        if should_trim(mem, floor, self.trimmed.map(|t| t.elapsed())) {
            trim_heap();
            self.trimmed = Some(Instant::now());
        }
    }
}

/// `310 MB`, `1.9 GB`.
pub fn fmt_bytes(bytes: u64) -> String {
    const MB: f64 = 1024. * 1024.;
    let mb = bytes as f64 / MB;
    if mb >= 1024. {
        format!("{:.1} GB", mb / 1024.)
    } else {
        format!("{} MB", mb.round() as u64)
    }
}

/// `14%`, `4.5%` (percent of the whole machine; one decimal below 10%).
pub fn fmt_cpu(cpu: f32) -> String {
    if cpu < 9.95 {
        format!("{cpu:.1}%")
    } else {
        format!("{}%", cpu.round() as u32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1024 * 1024;

    fn p(pid: u32, ppid: u32, name: &str, cmd: &str, mem_mb: u64, cpu: f32) -> ProcInfo {
        ProcInfo {
            pid,
            ppid,
            name: name.into(),
            cmd: cmd.into(),
            mem: mem_mb * MB,
            cpu,
            start: u64::from(pid) * 10,
            zombie: false,
        }
    }

    fn table() -> Vec<ProcInfo> {
        vec![
            p(1, 0, "init", "", 10, 0.),
            p(100, 1, "isengard", "", 300, 3.),
            // service tab: sh -> mvn (java) -> app (java)
            p(200, 100, "sh", "", 2, 0.),
            p(201, 200, "java", "java mvn", 250, 5.),
            p(202, 201, "java", "java app", 600, 20.),
            // plain tab: zsh -> npm -> node (next dev) -> worker
            p(300, 100, "zsh", "", 6, 0.),
            p(301, 300, "npm", "npm run dev", 60, 0.),
            p(
                302,
                301,
                "node",
                "node /x/node_modules/.bin/next dev",
                700,
                9.,
            ),
            p(303, 302, "node", "node worker.js", 80, 1.),
            // language server
            p(400, 100, "java", "java jdtls", 800, 1.),
            // agent
            p(500, 100, "node", "node claude-agent-acp", 240, 0.),
            // unknown child, and a process outside our tree
            p(600, 100, "mystery", "", 5, 0.),
            p(900, 1, "chrome", "", 4000, 50.),
        ]
    }

    fn roots() -> Vec<Root> {
        vec![
            Root {
                bucket: Bucket::Task(1),
                pid: 200,
            },
            Root {
                bucket: Bucket::Shell(2),
                pid: 300,
            },
            Root {
                bucket: Bucket::Server("jdtls".into()),
                pid: 400,
            },
        ]
    }

    #[test]
    fn splits_the_tree_into_rows() {
        let usage = attribute(&table(), 100, &roots());
        let mem = |b: Bucket| usage.row(&b).unwrap().mem / MB;
        assert_eq!(mem(Bucket::Editor), 300);
        assert_eq!(mem(Bucket::Task(1)), 2 + 250 + 600);
        assert_eq!(mem(Bucket::Shell(2)), 6 + 60 + 700 + 80);
        assert_eq!(mem(Bucket::Server("jdtls".into())), 800);
        assert_eq!(mem(Bucket::Agent), 240);
        assert_eq!(mem(Bucket::Other), 5);
    }

    #[test]
    fn nothing_is_counted_twice_or_from_outside() {
        let usage = attribute(&table(), 100, &roots());
        let total = 300 + 852 + 846 + 800 + 240 + 5;
        assert_eq!(usage.total_mem() / MB, total);
        assert_eq!(usage.rows.iter().map(|r| r.procs).sum::<usize>(), 13 - 2);
        assert_eq!(usage.total_cpu(), 3. + 25. + 10. + 1.);
        // A root listed twice keeps its first owner.
        let mut twice = roots();
        twice.push(Root {
            bucket: Bucket::Other,
            pid: 200,
        });
        let again = attribute(&table(), 100, &twice);
        assert_eq!(again.total_mem(), usage.total_mem());
    }

    #[test]
    fn names_the_biggest_non_shell_process() {
        let usage = attribute(&table(), 100, &roots());
        let top = |b: Bucket| usage.row(&b).unwrap().top.clone();
        assert_eq!(top(Bucket::Shell(2)).as_deref(), Some("node (next)"));
        assert_eq!(top(Bucket::Task(1)).as_deref(), Some("java"));
        assert_eq!(top(Bucket::Editor), None);
    }

    #[test]
    fn an_idle_shell_is_just_the_shell() {
        let table = vec![
            p(100, 1, "isengard", "", 300, 0.),
            p(300, 100, "zsh", "", 6, 0.),
        ];
        let usage = attribute(
            &table,
            100,
            &[Root {
                bucket: Bucket::Shell(1),
                pid: 300,
            }],
        );
        let row = usage.row(&Bucket::Shell(1)).unwrap();
        assert_eq!((row.mem / MB, row.top.as_deref()), (6, None));
    }

    #[test]
    fn descendants_follow_parent_links_only() {
        let all = descendants(&table(), 300);
        let mut pids: Vec<u32> = all.iter().map(|(pid, _)| *pid).collect();
        pids.sort_unstable();
        assert_eq!(pids, [300, 301, 302, 303]);
        assert!(descendants(&table(), 4242).is_empty());
    }

    #[test]
    fn build_daemons_are_not_part_of_the_tree() {
        let mut t = table();
        t.push(p(
            210,
            200,
            "java",
            "java org.gradle.launcher.daemon.bootstrap.GradleDaemon 8.5",
            400,
            0.,
        ));
        t.push(p(211, 210, "java", "java worker", 100, 0.));
        let pids: Vec<u32> = descendants(&t, 200).iter().map(|(p, _)| *p).collect();
        assert!(!pids.contains(&210) && !pids.contains(&211));
        assert!(pids.contains(&202));
    }

    #[test]
    fn a_reused_pid_or_a_zombie_is_not_alive() {
        let mut t = table();
        let tree = descendants(&t, 200);
        assert_eq!(alive(&t, &tree).len(), 3);
        // pid 201 now belongs to a newer process; 202 exited but is unreaped.
        t.iter_mut().find(|p| p.pid == 201).unwrap().start += 1;
        t.iter_mut().find(|p| p.pid == 202).unwrap().zombie = true;
        assert_eq!(alive(&t, &tree), vec![(200, 2000)]);
        t.retain(|p| p.pid != 200);
        assert!(alive(&t, &tree).is_empty());
    }

    #[test]
    fn formats_sizes_and_cpu() {
        assert_eq!(fmt_bytes(310 * MB), "310 MB");
        assert_eq!(fmt_bytes(1946 * MB), "1.9 GB");
        assert_eq!(fmt_cpu(13.6), "14%");
        assert_eq!(fmt_cpu(0.15), "0.2%");
        assert_eq!(fmt_cpu(4.46), "4.5%");
    }

    /// Real processes: our own child shows up under its pid, with memory.
    #[cfg(unix)]
    #[test]
    fn finds_a_real_child_process() {
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let mut sampler = Sampler::new();
        let usage = sampler.sample(&[Root {
            bucket: Bucket::Task(7),
            pid: child.id(),
        }]);
        let _ = child.kill();
        let _ = child.wait();
        let row = usage.row(&Bucket::Task(7)).expect("child row");
        assert!(row.mem > 0 && row.procs >= 1);
        assert_eq!(row.top.as_deref(), Some("sleep"));
        assert!(usage.row(&Bucket::Editor).unwrap().mem > 0);
    }

    /// A shell with two children is counted as the sum of the three, matching
    /// what `/proc` says (guards against double counting threads).
    #[cfg(target_os = "linux")]
    #[test]
    fn matches_proc_for_a_process_tree() {
        let rss_kb = |pid: u32| -> u64 {
            let status = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
            let line = status.lines().find(|l| l.starts_with("VmRSS:")).unwrap();
            line.split_whitespace().nth(1).unwrap().parse().unwrap()
        };
        let mut sh = std::process::Command::new("sh")
            .args(["-c", "sleep 30 & sleep 30 & wait"])
            .spawn()
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(500));
        let mut sampler = Sampler::new();
        let table = sampler.table();
        let root = sh.id();
        let usage = attribute(
            &table,
            std::process::id(),
            &[Root {
                bucket: Bucket::Task(1),
                pid: root,
            }],
        );
        let row = usage.row(&Bucket::Task(1)).unwrap().clone();
        let kids: Vec<u32> = table
            .iter()
            .filter(|p| p.ppid == root)
            .map(|p| p.pid)
            .collect();
        let expect: u64 = std::iter::once(root)
            .chain(kids.iter().copied())
            .map(rss_kb)
            .sum::<u64>()
            * 1024;
        let _ = sh.kill();
        let _ = sh.wait();
        assert_eq!(kids.len(), 2, "two sleeps under the shell");
        assert_eq!(row.procs, 3);
        let diff = row.mem.abs_diff(expect);
        assert!(diff < 256 * 1024, "sampler {} vs /proc {expect}", row.mem);
    }

    #[test]
    fn trims_only_a_grown_heap_and_not_too_often() {
        let floor = 200 * MB;
        assert!(!should_trim(floor + 511 * MB, floor, None));
        assert!(should_trim(floor + 512 * MB, floor, None));
        let soon = Some(Duration::from_secs(29));
        assert!(!should_trim(floor + 2000 * MB, floor, soon));
        assert!(should_trim(floor + 2000 * MB, floor, Some(TRIM_EVERY)));
    }

    /// Freed blocks between live ones stay resident until a trim.
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    #[test]
    fn a_trim_returns_freed_memory() {
        let rss = || {
            let mut sampler = Sampler::new();
            let usage = sampler.sample(&[]);
            usage.row(&Bucket::Editor).unwrap().mem
        };
        // Under the mmap threshold, so these come from an arena.
        let mut blocks: Vec<Vec<u8>> = (0..8192).map(|_| vec![1u8; 64 * 1024]).collect();
        let keep = blocks.split_off(8191);
        let full = rss();
        drop(blocks);
        trim_heap();
        let after = rss();
        assert!(
            after + 300 * MB < full,
            "{} -> {} MB",
            full / MB,
            after / MB
        );
        std::hint::black_box(keep);
    }

    /// By hand: `cargo test -- --ignored --nocapture sample_cost`.
    #[test]
    #[ignore]
    fn sample_cost() {
        let mut sampler = Sampler::new();
        sampler.sample(&[]);
        let start = std::time::Instant::now();
        let runs = 20;
        let mut procs = 0;
        for _ in 0..runs {
            procs = sampler.table().len();
        }
        println!("{procs} processes, {:?} per sample", start.elapsed() / runs);
    }
}
