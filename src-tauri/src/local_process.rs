use crate::{
    acp, git,
    model::{error, Result, Run, RunChange, TestSummary},
    store::Store,
};
use serde::Deserialize;
use std::{
    collections::HashMap,
    env, fs,
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, TryRecvError},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

const LOG_LINE_BYTES: usize = 8 * 1024;
const PROCESS_LINE_BYTES: usize = 512 * 1024;
type Sink = Arc<dyn Fn(RunChange) + Send + Sync>;

#[derive(Clone, Default)]
pub struct ProcessManager {
    runs: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
}

#[derive(Clone, Copy)]
pub enum Protocol {
    Cursor,
    Codex,
    Claude,
    Playwright,
    Acp,
}

pub struct Launch {
    pub command: Command,
    pub protocol: Protocol,
    pub report_dir: Option<tempfile::TempDir>,
    pub acp: Option<acp::Session>,
    pub test_commit: Option<String>,
    pub test_profile: Option<crate::model::TestProfile>,
}

impl ProcessManager {
    pub fn start(&self, store: Store, run: Run, mut launch: Launch, sink: Sink) -> Result<Run> {
        let mut active = self.runs.lock().map_err(error)?;
        store.add_run(&run)?;
        launch
            .command
            .stdin(if launch.acp.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        own_process_group(&mut launch.command);
        let mut child = match launch.command.spawn() {
            Ok(child) => child,
            Err(cause) => {
                record(
                    &store,
                    &sink,
                    &run,
                    "system",
                    "error",
                    &format!("Could not start process: {cause}"),
                );
                store.finish_run(&run.id, "failed", None, None)?;
                publish(&sink, &run);
                return store.run(&run.workspace_id, &run.id);
            }
        };
        let cancelled = Arc::new(AtomicBool::new(false));
        active.insert(run.id.clone(), cancelled.clone());
        drop(active);
        publish(&sink, &run);

        let manager = self.clone();
        let running = run.clone();
        let (sender, receiver) = mpsc::sync_channel(128);
        if let Some(stdout) = child.stdout.take() {
            let sender = sender.clone();
            thread::spawn(move || pump(stdout, "stdout", sender));
        }
        if let Some(stderr) = child.stderr.take() {
            let sender = sender.clone();
            thread::spawn(move || pump(stderr, "stderr", sender));
        }
        drop(sender);

        thread::spawn(move || {
            let mut observer = Observer {
                store: &store,
                sink: &sink,
                run: &running,
                protocol: launch.protocol,
                provider_failed: false,
            };
            let mut disconnected = false;
            let mut session = launch.acp;
            let mut input = child.stdin.take().map(NonblockingInput);
            let input_setup = input.as_ref().map(NonblockingInput::configure).transpose();
            let setup = input_setup
                .map_err(error)
                .and_then(|_| match (&mut session, &mut input) {
                    (Some(session), Some(input)) => session.start(input),
                    (Some(_), None) => Err("ACP stdin is unavailable.".into()),
                    _ => Ok(()),
                });
            if let Err(cause) = &setup {
                observer.log("system", "error", cause);
            }
            let (mut status, code) = loop {
                if setup.is_err() || session.as_ref().is_some_and(acp::Session::pending_timeout) {
                    if setup.is_ok() {
                        observer.log(
                            "system",
                            "error",
                            "ACP initialization or session setup timed out.",
                        );
                    }
                    terminate(&mut child);
                    let _ = child.wait();
                    break ("failed", None);
                }
                if cancelled.load(Ordering::Acquire) {
                    if let (Some(session), Some(input)) = (&session, &mut input) {
                        session.cancel(input);
                    }
                    terminate(&mut child);
                    let code = child.wait().ok().and_then(|status| status.code());
                    break ("cancelled", code);
                }
                match child.try_wait() {
                    Ok(Some(exit)) if session.is_none() => {
                        break (
                            if exit.success() {
                                "succeeded"
                            } else {
                                "failed"
                            },
                            exit.code(),
                        )
                    }
                    Ok(Some(exit)) if disconnected => {
                        observer.log(
                            "system",
                            "error",
                            "ACP exited without finishing its prompt.",
                        );
                        break ("failed", exit.code());
                    }
                    Err(cause) => {
                        observer.log(
                            "system",
                            "error",
                            &format!("Could not wait for process: {cause}"),
                        );
                        terminate(&mut child);
                        let _ = child.wait();
                        break ("failed", None);
                    }
                    Ok(_) => {}
                }
                match receiver.recv_timeout(Duration::from_millis(40)) {
                    Ok((stream, line, clipped))
                        if stream == "stdout" && session.is_some() && input.is_some() =>
                    {
                        if line.trim().is_empty() {
                            continue;
                        }
                        let update = if clipped {
                            Err("ACP event exceeded the stream limit.".into())
                        } else {
                            session
                                .as_mut()
                                .unwrap()
                                .accept(input.as_mut().unwrap(), &line)
                        };
                        match update {
                            Ok(Some(acp::Update::Text(text))) => {
                                observer.log("stdout", "assistant", &text)
                            }
                            Ok(Some(acp::Update::Activity(text))) => {
                                observer.log("stdout", "activity", text)
                            }
                            Ok(Some(acp::Update::Complete)) => {
                                drop(input.take());
                                if !matches!(child.try_wait(), Ok(Some(_))) {
                                    terminate(&mut child);
                                    let _ = child.wait();
                                }
                                break ("succeeded", None);
                            }
                            Ok(None) => {}
                            Err(cause) => {
                                observer.log("system", "error", &cause);
                                if !matches!(child.try_wait(), Ok(Some(_))) {
                                    terminate(&mut child);
                                    let _ = child.wait();
                                }
                                break ("failed", None);
                            }
                        }
                    }
                    Ok(line) => observer.line(line),
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        disconnected = true;
                        thread::sleep(Duration::from_millis(40));
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                }
            };
            // Drain output already written, without waiting forever on pipes inherited by descendants.
            let deadline = Instant::now() + Duration::from_secs(2);
            while !disconnected && Instant::now() < deadline {
                match receiver.try_recv() {
                    Ok(line) if session.is_none() || line.0 == "stderr" => observer.line(line),
                    Ok(_) => {}
                    Err(TryRecvError::Disconnected) => disconnected = true,
                    Err(TryRecvError::Empty) => thread::sleep(Duration::from_millis(10)),
                }
            }
            if !disconnected {
                observer.log(
                    "system",
                    "info",
                    "Stopped collecting output from process descendants.",
                );
            }
            if observer.provider_failed && status == "succeeded" {
                status = "failed";
            }
            let report = launch.report_dir.as_ref().and_then(|dir| {
                if status == "cancelled" {
                    return None;
                }
                match test_summary(&dir.path().join("results.json")) {
                    Ok(mut report) => {
                        if status == "succeeded" && report.failed > 0 {
                            status = "failed";
                        }
                        if status == "succeeded" && report.passed > 0 && report.flaky == 0 {
                            report.verified_commit = launch.test_commit.filter(|commit| {
                                git::clean_commit(Path::new(&running.cwd)).as_ref() == Some(commit)
                            });
                        }
                        report.profile = launch.test_profile.clone();
                        match save_report(dir.path(), &running.id) {
                            Ok(()) => report.report_saved = true,
                            Err(cause) => observer.log("system", "error", &format!("Could not retain Playwright report: {cause}")),
                        }
                        Some(report)
                    }
                    Err(cause) => {
                        observer.log(
                            "system",
                            "error",
                            &format!("Playwright report unavailable: {cause}"),
                        );
                        status = "failed";
                        None
                    }
                }
            });
            observer.log("system", "status", &format!("Run {status}."));
            if let Err(cause) = store.finish_run(&running.id, status, code, report) {
                eprintln!("Could not persist run result: {cause}");
            }
            if let Ok(mut active) = manager.runs.lock() {
                active.remove(&running.id);
            }
            publish(&sink, &running);
        });
        Ok(run)
    }

    pub fn cancel(&self, run_id: &str) -> Result<()> {
        if let Some(cancelled) = self.runs.lock().map_err(error)?.get(run_id) {
            cancelled.store(true, Ordering::Release);
        }
        Ok(())
    }

    pub fn shutdown(&self) {
        if let Ok(active) = self.runs.lock() {
            for cancelled in active.values() {
                cancelled.store(true, Ordering::Release);
            }
        }
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            if self.runs.lock().is_ok_and(|runs| runs.is_empty()) {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
    }
}

fn publish(sink: &Sink, run: &Run) {
    sink(RunChange {
        workspace_id: run.workspace_id.clone(),
        run_id: run.id.clone(),
        event: None,
    });
}

fn record(store: &Store, sink: &Sink, run: &Run, stream: &str, kind: &str, message: &str) {
    let mut end = message.len().min(LOG_LINE_BYTES);
    while !message.is_char_boundary(end) {
        end -= 1;
    }
    let limited = if end < message.len() {
        format!("{} …", &message[..end])
    } else {
        message.to_owned()
    };
    match store.event(&run.id, stream, kind, &limited) {
        Ok(event) => sink(RunChange {
            workspace_id: run.workspace_id.clone(),
            run_id: run.id.clone(),
            event: Some(event),
        }),
        Err(cause) => eprintln!("Could not persist run event: {cause}"),
    }
}

type Line = (&'static str, String, bool);

fn pump(reader: impl Read, stream: &'static str, sender: mpsc::SyncSender<Line>) {
    let mut reader = BufReader::new(reader);
    let mut line = Vec::new();
    let mut clipped = false;
    while let Ok(buffer) = reader.fill_buf() {
        if buffer.is_empty() {
            if !line.is_empty() {
                let _ = sender.send((stream, String::from_utf8_lossy(&line).into_owned(), clipped));
            }
            break;
        }
        let newline = buffer.iter().position(|byte| *byte == b'\n');
        let end = newline.unwrap_or(buffer.len());
        let remaining = PROCESS_LINE_BYTES.saturating_sub(line.len());
        line.extend_from_slice(&buffer[..end.min(remaining)]);
        clipped |= end > remaining;
        reader.consume(end + usize::from(newline.is_some()));
        if newline.is_some() {
            let text = String::from_utf8_lossy(&line)
                .trim_end_matches('\r')
                .to_owned();
            if sender.send((stream, text, clipped)).is_err() {
                break;
            }
            line.clear();
            clipped = false;
        }
    }
}

struct Observer<'a> {
    store: &'a Store,
    sink: &'a Sink,
    run: &'a Run,
    protocol: Protocol,
    provider_failed: bool,
}

impl Observer<'_> {
    fn log(&self, stream: &str, kind: &str, message: &str) {
        record(self.store, self.sink, self.run, stream, kind, message);
    }

    fn line(&mut self, (stream, line, clipped): Line) {
        if line.trim().is_empty() {
            return;
        }
        if stream == "stderr" || matches!(self.protocol, Protocol::Playwright) {
            self.log(
                stream,
                "output",
                &if clipped { format!("{line} …") } else { line },
            );
            return;
        }
        if clipped {
            self.log(stream, "info", "Skipped an oversized provider event.");
            return;
        }
        let Ok(event) = serde_json::from_str::<serde_json::Value>(&line) else {
            self.log(stream, "output", &line);
            return;
        };
        let kind = event["type"].as_str().unwrap_or("event");
        match kind {
            "system" if event["subtype"] == "init" => {
                self.log(stream, "session", "Provider session initialized.")
            }
            "thread.started" => self.log(stream, "session", "Provider session initialized."),
            "assistant" => {
                if let Some(content) = event["message"]["content"].as_array() {
                    for block in content.iter().filter(|block| block["type"] == "text") {
                        if let Some(text) = block["text"].as_str() {
                            self.log(stream, "assistant", text);
                        }
                    }
                }
            }
            "item.completed" if event["item"]["type"] == "agent_message" => {
                if let Some(text) = event["item"]["text"].as_str() {
                    self.log(stream, "assistant", text);
                }
            }
            "item.started" | "item.completed" => {
                let item = event["item"]["type"].as_str().unwrap_or("item");
                self.log(stream, "activity", &format!("{kind} · {item}"));
            }
            "tool_call" | "turn.started" | "turn.completed" => self.log(stream, "activity", kind),
            "turn.failed" | "error" => {
                self.provider_failed |= kind == "turn.failed";
                let detail = event["error"]["message"]
                    .as_str()
                    .or_else(|| event["message"].as_str())
                    .unwrap_or(kind);
                self.log(stream, "error", detail);
            }
            "result" => {
                self.provider_failed |= event["is_error"] == true;
                self.log(
                    stream,
                    "status",
                    event["subtype"]
                        .as_str()
                        .unwrap_or("Provider returned a result."),
                );
            }
            _ => {}
        }
    }
}

#[derive(Deserialize)]
struct PlaywrightReport {
    stats: PlaywrightStats,
}

#[derive(Deserialize)]
struct PlaywrightStats {
    expected: u64,
    unexpected: u64,
    flaky: u64,
    skipped: u64,
    duration: f64,
}

const REPORT_LIMIT: u64 = 32 * 1024 * 1024;

pub fn test_summary(path: &Path) -> Result<TestSummary> {
    let file = fs::File::open(path).map_err(error)?;
    if file.metadata().map_err(error)?.len() > REPORT_LIMIT {
        return Err("JSON report exceeds 32 MiB.".into());
    }
    let report: PlaywrightReport =
        serde_json::from_reader(file.take(REPORT_LIMIT)).map_err(error)?;
    let stats = report.stats;
    Ok(TestSummary {
        passed: stats.expected,
        failed: stats.unexpected,
        flaky: stats.flaky,
        skipped: stats.skipped,
        duration_ms: stats.duration.round() as u64,
        verified_commit: None,
        profile: None,
        report_saved: false,
    })
}

fn save_report(dir: &Path, run_id: &str) -> Result<()> {
    let path = dir.canonicalize().map_err(error)?.join("results.json");
    if path.canonicalize().map_err(error)? != path {
        return Err("The report path must be a regular file in the run's output directory.".into());
    }
    let reports = dir.parent().ok_or("Missing report directory.")?.join("reports");
    fs::create_dir_all(&reports).map_err(error)?;
    let target = reports.join(format!("{run_id}.json"));
    let mut staged = tempfile::NamedTempFile::new_in(&reports).map_err(error)?;
    copy_report(&path, &mut staged)?;
    staged.persist_noclobber(target).map_err(error)?;
    Ok(())
}

pub fn copy_report(path: &Path, output: &mut impl std::io::Write) -> Result<()> {
    let file = fs::File::open(path).map_err(error)?;
    if !file.metadata().map_err(error)?.is_file() || file.metadata().map_err(error)?.len() > REPORT_LIMIT {
        return Err("Playwright report is unavailable or exceeds 32 MiB.".into());
    }
    let count = std::io::copy(&mut file.take(REPORT_LIMIT + 1), output).map_err(error)?;
    if count > REPORT_LIMIT {
        return Err("Playwright report exceeds 32 MiB.".into());
    }
    Ok(())
}

pub fn search_paths() -> Vec<PathBuf> {
    let mut paths: Vec<_> = env::var_os("PATH")
        .iter()
        .flat_map(env::split_paths)
        .filter(|path| path.is_absolute())
        .collect();
    if let Some(home) = env::home_dir() {
        paths.extend(
            [
                ".local/bin",
                ".cargo/bin",
                ".bun/bin",
                "Library/pnpm",
                ".volta/bin",
            ]
            .map(|part| home.join(part)),
        );
    }
    if cfg!(unix) {
        paths
            .extend(["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"].map(PathBuf::from));
    }
    paths
}

pub fn find_program(name: &str) -> Option<PathBuf> {
    find_on_path(name, &search_paths())
}

pub fn find_on_path(name: &str, paths: &[PathBuf]) -> Option<PathBuf> {
    paths
        .iter()
        .map(|directory| directory.join(name))
        .find(|path| executable(path))
}

pub fn executable(path: &Path) -> bool {
    let Ok(meta) = path.metadata() else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

pub fn local_command(executable: &Path, cwd: &Path) -> Command {
    let mut command = Command::new(executable);
    command.env_clear().current_dir(cwd);
    for name in [
        "HOME",
        "USER",
        "LOGNAME",
        "TMPDIR",
        "TMP",
        "TEMP",
        "USERPROFILE",
        "APPDATA",
        "LOCALAPPDATA",
        "SYSTEMROOT",
        "LANG",
        "LC_ALL",
        "PLAYWRIGHT_BROWSERS_PATH",
    ] {
        if let Some(value) = env::var_os(name) {
            command.env(name, value);
        }
    }
    if let Ok(path) = env::join_paths(search_paths()) {
        command.env("PATH", path);
    }
    command.env("NO_COLOR", "1").env("GIT_TERMINAL_PROMPT", "0");
    command
}

struct NonblockingInput(std::process::ChildStdin);

impl NonblockingInput {
    fn configure(&self) -> std::io::Result<()> {
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            let fd = self.0.as_raw_fd();
            // The owned stdin pipe is opened for this child only.
            let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
            if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0
            {
                return Err(std::io::Error::last_os_error());
            }
        }
        Ok(())
    }
}

impl std::io::Write for NonblockingInput {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            let mut fd = libc::pollfd {
                fd: self.0.as_raw_fd(),
                events: libc::POLLOUT,
                revents: 0,
            };
            // The poll descriptor lives on the stack and is valid for this call.
            match unsafe { libc::poll(&mut fd, 1, 1500) } {
                0 => {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "ACP agent did not read its input.",
                    ))
                }
                -1 => return Err(std::io::Error::last_os_error()),
                _ => {}
            }
        }
        self.0.write(data)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.0.flush()
    }
}

pub fn own_process_group(command: &mut Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    #[cfg(not(unix))]
    let _ = command;
}

pub fn terminate(child: &mut Child) {
    #[cfg(unix)]
    // child was spawned in a new process group with its PID as group ID.
    unsafe {
        libc::kill(-(child.id() as i32), libc::SIGKILL);
    }
    let _ = child.kill();
}
