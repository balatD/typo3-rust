//! The compiler in a process of its own: a stylesheet that does not end or uses too much stack does not
//! stop the server.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::{OnceLock, mpsc};
use std::time::{Duration, Instant};

use super::compiler::{Job, Output, compile};

const VARIABLE: &str = "TYPO3_RUST_SCSS";
const LIMITS: Limits = Limits {
    time: Duration::from_secs(30),
    memory: 1024 * 1024 * 1024,
};
/// How often the memory is looked at.
const INTERVAL: Duration = Duration::from_millis(100);
/// Of the answer: the CSS as JSON.
const MAXIMUM_ANSWER: u64 = 64 * 1024 * 1024;
/// Bootstrap nests deeper than a normal stack allows without optimization.
const STACK: usize = 64 * 1024 * 1024;

static PROGRAM: OnceLock<PathBuf> = OnceLock::new();

#[derive(Clone, Copy)]
struct Limits {
    time: Duration,
    /// In bytes. macOS does not let `RLIMIT_AS` be set, and on Linux it counts what an allocator only reserves.
    memory: u64,
}

/// The start of `main()`: compiles and returns the exit code when this process was started for it.
/// Otherwise the program is started again for every stylesheet; without this call it is compiled in the
/// same process.
pub fn main() -> Option<ExitCode> {
    if std::env::var_os(VARIABLE).is_none() {
        if let Ok(program) = std::env::current_exe() {
            let _ = PROGRAM.set(program);
        }
        return None;
    }
    let answer = || -> Result<(), String> {
        let job = serde_json::from_reader(std::io::stdin()).map_err(|error| error.to_string())?;
        let output = with_stack(job)?;
        let answer = serde_json::to_vec(&output).map_err(|error| error.to_string())?;
        let mut stdout = std::io::stdout();
        stdout.write_all(&answer).map_err(|error| error.to_string())
    };
    Some(match answer() {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    })
}

fn with_stack(job: Job) -> Result<Output, String> {
    let thread = std::thread::Builder::new().stack_size(STACK);
    let thread = thread.spawn(move || compile(&job));
    let thread = thread.map_err(|error| error.to_string())?;
    thread.join().map_err(|_| "the compiler failed".to_string())
}

/// Compiles in the other process, and stops it after the limit.
pub fn run(job: Job) -> Output {
    let result = match PROGRAM.get() {
        None => with_stack(job),
        Some(program) => start(program, &job, LIMITS),
    };
    result.unwrap_or_else(|error| Output {
        css: Err(error),
        files: Vec::new(),
    })
}

fn start(program: &Path, job: &Job, limits: Limits) -> Result<Output, String> {
    let text = |error: std::io::Error| format!("the compiler cannot be started: {error}");
    let mut child = Command::new(program)
        .env_clear()
        .env(VARIABLE, "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(text)?;
    let input = serde_json::to_vec(job).map_err(|error| error.to_string())?;
    if let Some(mut stdin) = child.stdin.take() {
        // Without its input the process fails, which is noticed below
        let _ = stdin.write_all(&input);
    }
    let (sender, receiver) = mpsc::channel();
    if let Some(stdout) = child.stdout.take() {
        std::thread::spawn(move || {
            let mut answer = Vec::new();
            let _ = stdout.take(MAXIMUM_ANSWER).read_to_end(&mut answer);
            let _ = sender.send(answer);
        });
    }
    let begin = Instant::now();
    let answer = loop {
        match receiver.recv_timeout(INTERVAL.min(limits.time)) {
            Ok(answer) => break Ok(answer),
            Err(_) if begin.elapsed() >= limits.time => {
                let seconds = limits.time.as_secs();
                break Err(format!(
                    "the stylesheet was not ready after {seconds} seconds"
                ));
            }
            Err(_) if memory(child.id()).is_some_and(|used| used > limits.memory) => {
                let limit = limits.memory / 1024 / 1024;
                break Err(format!(
                    "the stylesheet needs more than {limit} MB of memory"
                ));
            }
            Err(_) => {}
        }
    };
    let _ = child.kill();
    let _ = child.wait();
    let answer = answer?;
    serde_json::from_slice(&answer)
        .map_err(|_| "the compiler stopped, the stylesheet may call itself without end".into())
}

/// The bytes of memory a process uses.
#[cfg(target_os = "linux")]
fn memory(process: u32) -> Option<u64> {
    let status = std::fs::read_to_string(format!("/proc/{process}/status")).ok()?;
    let used = status
        .lines()
        .find_map(|line| line.strip_prefix("VmRSS:"))?;
    let kilobytes: u64 = used.trim().strip_suffix("kB")?.trim().parse().ok()?;
    Some(kilobytes * 1024)
}

#[cfg(not(target_os = "linux"))]
fn memory(process: u32) -> Option<u64> {
    let process = process.to_string();
    let output = Command::new("/bin/ps")
        .args(["-o", "rss=", "-p", &process])
        .output()
        .ok()?;
    let kilobytes: u64 = String::from_utf8(output.stdout).ok()?.trim().parse().ok()?;
    Some(kilobytes * 1024)
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    #[test]
    fn a_compiler_that_does_not_end_or_answer_is_an_error() {
        let directory = tempfile::tempdir().unwrap();
        let program = directory.path().join("compiler");
        let job = Job {
            file: "/a.scss".into(),
            packages: Vec::new(),
            variables: Vec::new(),
        };
        let run = |script: &str| {
            std::fs::write(&program, format!("#!/bin/sh\n{script}\n")).unwrap();
            let permissions = std::fs::Permissions::from_mode(0o755);
            std::fs::set_permissions(&program, permissions).unwrap();
            let limits = Limits {
                time: Duration::from_secs(1),
                memory: 64 * 1024 * 1024,
            };
            start(&program, &job, limits).unwrap_err()
        };
        let begin = Instant::now();
        assert!(run("exec /bin/sleep 20").contains("not ready after 1 seconds"));
        assert!(begin.elapsed() < Duration::from_secs(10));
        // Doubles a text
        let error = run("a=xxxxxxxxxxxxxxxx; while :; do a=$a$a; done");
        assert!(error.contains("more than 64 MB"), "{error}");
        assert!(run("kill -ABRT $$").contains("the compiler stopped"));
        assert!(run("echo x").contains("the compiler stopped"));
    }
}
