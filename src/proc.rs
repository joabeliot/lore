// Running child processes for inspect / verify steps (ADR 0001 finding F8).
//
// The old `run_cmd` piped stdout/stderr but only read them after the child
// exited: a child writing more than the pipe buffer (~64 KB, e.g. `flutter
// test`) blocked forever and hit the timeout. And on timeout it killed only
// the direct child, leaving grandchildren (test runners, servers) running.
//
// Here both pipes are drained on their own threads while we wait, the child
// leads its own process group, and a timeout kills the whole group.

use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct ProcResult {
    /// Exit code; None when killed by a signal (including our timeout).
    pub code: Option<i32>,
    pub timed_out: bool,
    /// stdout then stderr, lossily decoded.
    pub output: String,
    #[allow(dead_code)] // recorded by inspect's verify steps (LOR-4)
    pub duration_ms: u64,
}

impl ProcResult {
    pub fn success(&self) -> bool {
        !self.timed_out && self.code == Some(0)
    }

    /// The last `n` lines of output — what a record or a report keeps.
    pub fn tail(&self, n: usize) -> String {
        let lines: Vec<&str> = self.output.lines().collect();
        lines[lines.len().saturating_sub(n)..].join("\n")
    }
}

/// Run `program args` in `cwd`, killing its whole process group after `timeout`.
pub fn run(cwd: &str, program: &str, args: &[&str], timeout: Duration) -> Result<ProcResult, String> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let started = Instant::now();
    let mut child = cmd.spawn().map_err(|e| format!("Failed to spawn {}: {}", program, e))?;

    let (tx, rx) = mpsc::channel::<(usize, Vec<u8>)>();
    for (i, pipe) in [
        child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>),
        child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>),
    ]
    .into_iter()
    .enumerate()
    {
        let tx = tx.clone();
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut p) = pipe {
                let _ = p.read_to_end(&mut buf);
            }
            let _ = tx.send((i, buf));
        });
    }
    drop(tx);

    let pid = child.id();
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if started.elapsed() >= timeout => {
                timed_out = true;
                kill_group(pid);
                break child.wait().ok();
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => return Err(format!("Error waiting for {}: {}", program, e)),
        }
    };

    // The leader is gone. Anything it left running in its group still holds
    // the pipes open; give it a moment, then end it so the readers finish.
    let mut bufs: [Vec<u8>; 2] = [Vec::new(), Vec::new()];
    let mut got = 0;
    let mut deadline = Instant::now() + Duration::from_millis(500);
    let mut killed_stragglers = false;
    while got < 2 {
        match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok((i, b)) => {
                bufs[i] = b;
                got += 1;
            }
            Err(mpsc::RecvTimeoutError::Timeout) if !killed_stragglers => {
                kill_group(pid);
                killed_stragglers = true;
                deadline = Instant::now() + Duration::from_secs(5);
            }
            Err(_) => break,
        }
    }

    let output = String::from_utf8_lossy(&bufs[0]).to_string() + &String::from_utf8_lossy(&bufs[1]);
    Ok(ProcResult {
        code: status.and_then(|s| s.code()),
        timed_out,
        output,
        duration_ms: started.elapsed().as_millis() as u64,
    })
}

#[cfg(unix)]
fn kill_group(pid: u32) {
    // The child called setpgid(0, 0), so its pgid is its pid.
    unsafe {
        libc::kill(-(pid as i32), libc::SIGKILL);
    }
}

#[cfg(not(unix))]
fn kill_group(_pid: u32) {}

/// The old interface: Ok(output) on exit 0, Err(output or reason) otherwise.
pub fn run_cmd(cwd: &str, program: &str, args: &[&str], timeout_secs: Option<u64>) -> Result<String, String> {
    let r = run(cwd, program, args, Duration::from_secs(timeout_secs.unwrap_or(120)))?;
    if r.timed_out {
        Err(format!(
            "Command timed out after {}s: {} {:?}\n{}",
            timeout_secs.unwrap_or(120),
            program,
            args,
            r.tail(40)
        ))
    } else if r.success() {
        Ok(r.output)
    } else {
        Err(r.output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_child_writing_megabytes_finishes() {
        // Far past the ~64 KB pipe buffer that used to wedge run_cmd.
        let r = run(
            ".",
            "sh",
            &["-c", "head -c 5000000 /dev/zero | tr '\\0' x; echo; echo done >&2"],
            Duration::from_secs(20),
        )
        .unwrap();
        assert!(r.success(), "{:?} {}", r.code, r.tail(3));
        assert!(r.output.len() > 5_000_000);
        assert!(r.output.ends_with("done\n"));
        assert!(r.duration_ms < 15_000);
    }

    #[test]
    fn a_timeout_kills_grandchildren_too() {
        // The grandchild's pid is printed, then the shell waits on it.
        let r = run(
            ".",
            "sh",
            &["-c", "sleep 60 & echo $!; wait"],
            Duration::from_millis(500),
        )
        .unwrap();
        assert!(r.timed_out);
        assert!(!r.success());
        let grandchild: i32 = r.output.lines().next().unwrap().trim().parse().unwrap();
        std::thread::sleep(Duration::from_millis(100));
        let alive = unsafe { libc::kill(grandchild, 0) } == 0;
        assert!(!alive, "grandchild {grandchild} survived the timeout");
    }

    #[test]
    fn a_background_straggler_does_not_hang_a_finished_command() {
        let r = run(".", "sh", &["-c", "sleep 60 & echo started"], Duration::from_secs(30)).unwrap();
        assert!(r.success());
        assert!(r.duration_ms < 10_000, "took {}ms", r.duration_ms);
    }

    #[test]
    fn exit_codes_and_missing_programs() {
        let r = run(".", "sh", &["-c", "echo nope >&2; exit 3"], Duration::from_secs(5)).unwrap();
        assert_eq!(r.code, Some(3));
        assert_eq!(r.output.trim(), "nope");
        assert!(run(".", "definitely-not-a-program-xyz", &[], Duration::from_secs(5)).is_err());
        assert!(run_cmd(".", "sh", &["-c", "exit 1"], Some(5)).is_err());
        assert_eq!(run_cmd(".", "sh", &["-c", "echo hi"], Some(5)).unwrap(), "hi\n");
    }
}
