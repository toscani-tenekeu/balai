//! Running system programs. Every program gets an explicit argument list (nothing goes through a
//! shell, so values taken from a request can never be read as shell syntax), runs in its own process
//! group, and is killed with its whole group when its time runs out or its task is cancelled.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

#[derive(Debug, Clone, Default)]
pub struct Output {
    pub ok: bool,
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

#[derive(Clone, Default)]
pub struct Opts {
    pub timeout: Option<Duration>,
    pub env: Vec<(String, String)>,
    pub input: Option<String>,
    pub cwd: Option<PathBuf>,
}

impl Opts {
    pub fn secs(seconds: u64) -> Self {
        Opts { timeout: Some(Duration::from_secs(seconds)), ..Default::default() }
    }
    pub fn env(mut self, env: &[(&str, &str)]) -> Self {
        self.env.extend(env.iter().map(|(k, v)| (k.to_string(), v.to_string())));
        self
    }
}

/// Kills a program's whole process group when dropped before the program finished.
struct Group {
    pid: Option<i32>,
}

impl Drop for Group {
    fn drop(&mut self) {
        if let Some(pid) = self.pid {
            // SAFETY: kill with a negative pid signals the group the program leads; it has no other effect.
            unsafe {
                libc::kill(-pid, libc::SIGKILL);
            }
        }
    }
}

fn command(cmd: &[&str], opts: &Opts) -> Command {
    let mut c = Command::new(cmd[0]);
    c.args(&cmd[1..]);
    // With RC_SVCNAME set, OpenRC's own tools act as if they were called from inside that service.
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("RC_") {
            c.env_remove(key);
        }
    }
    c.env("LC_ALL", "C").env("LANG", "C");
    for (k, v) in &opts.env {
        c.env(k, v);
    }
    if let Some(dir) = &opts.cwd {
        c.current_dir(dir);
    }
    c.process_group(0)
        .stdin(if opts.input.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    c
}

fn failed(message: String) -> Output {
    Output { ok: false, code: -1, stdout: String::new(), stderr: message }
}

/// Runs a program and collects its output. Dropping the future kills the program.
pub async fn run(cmd: &[&str], opts: Opts) -> Output {
    let mut child = match command(cmd, &opts).spawn() {
        Ok(child) => child,
        Err(e) => return failed(format!("{}: {e}", cmd[0])),
    };
    let mut group = Group { pid: child.id().map(|p| p as i32) };
    if let (Some(input), Some(mut stdin)) = (opts.input.clone(), child.stdin.take()) {
        tokio::spawn(async move {
            let _ = stdin.write_all(input.as_bytes()).await;
        });
    }
    let timeout = opts.timeout.unwrap_or(Duration::from_secs(15));
    match tokio::time::timeout(timeout, child.wait_with_output()).await {
        Ok(Ok(out)) => {
            group.pid = None;
            Output {
                ok: out.status.success(),
                code: out.status.code().unwrap_or(-1),
                stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
                stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
            }
        }
        Ok(Err(e)) => failed(e.to_string()),
        Err(_) => failed(format!("{} took too long and was stopped.", cmd[0])),
    }
}

/// Splits on \n, \r\n and \r, keeping what is left after the last break for the next chunk.
fn split_lines(rest: &mut String, chunk: &str, out: &mut Vec<String>) {
    rest.push_str(chunk);
    let mut start = 0;
    let bytes = rest.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\n' || bytes[i] == b'\r' {
            let line = &rest[start..i];
            if !line.trim().is_empty() {
                out.push(line.to_string());
            }
            if bytes[i] == b'\r' && i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
                i += 1;
            }
            start = i + 1;
        }
        i += 1;
    }
    *rest = rest[start..].to_string();
}

/// Runs a program and hands each line of its output (both streams) to `on_line` as it comes.
pub async fn run_lines(cmd: &[&str], opts: Opts, mut on_line: impl FnMut(&str)) -> Output {
    let mut child = match command(cmd, &opts).spawn() {
        Ok(child) => child,
        Err(e) => return failed(format!("{}: {e}", cmd[0])),
    };
    let mut group = Group { pid: child.id().map(|p| p as i32) };
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    for pipe in [child.stdout.take().map(|p| Box::new(p) as Box<dyn tokio::io::AsyncRead + Unpin + Send>),
                 child.stderr.take().map(|p| Box::new(p) as Box<dyn tokio::io::AsyncRead + Unpin + Send>)]
        .into_iter()
        .flatten()
    {
        let tx = tx.clone();
        tokio::spawn(async move {
            let mut pipe = pipe;
            let mut buf = vec![0u8; 16 * 1024];
            let mut rest = String::new();
            let mut pending: Vec<u8> = Vec::new();
            loop {
                let n = match pipe.read(&mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                };
                pending.extend_from_slice(&buf[..n]);
                // Only whole UTF-8 characters are decoded; a split one waits for the next chunk.
                let valid = match std::str::from_utf8(&pending) {
                    Ok(_) => pending.len(),
                    Err(e) if e.error_len().is_none() => e.valid_up_to(),
                    Err(_) => pending.len(),
                };
                let text = String::from_utf8_lossy(&pending[..valid]).into_owned();
                pending.drain(..valid);
                let mut lines = Vec::new();
                split_lines(&mut rest, &text, &mut lines);
                for line in lines {
                    if tx.send(line).is_err() {
                        return;
                    }
                }
            }
            if !rest.trim().is_empty() {
                let _ = tx.send(rest);
            }
        });
    }
    drop(tx);
    let timeout = opts.timeout.unwrap_or(Duration::from_secs(15));
    let deadline = tokio::time::Instant::now() + timeout;
    let mut timed_out = false;
    loop {
        match tokio::time::timeout_at(deadline, rx.recv()).await {
            Ok(Some(line)) => on_line(&line),
            Ok(None) => break,
            Err(_) => {
                timed_out = true;
                break;
            }
        }
    }
    if timed_out {
        return failed(format!("{} took too long and was stopped.", cmd[0]));
    }
    match tokio::time::timeout_at(deadline, child.wait()).await {
        Ok(Ok(status)) => {
            group.pid = None;
            Output { ok: status.success(), code: status.code().unwrap_or(-1), ..Default::default() }
        }
        Ok(Err(e)) => failed(e.to_string()),
        Err(_) => failed(format!("{} took too long and was stopped.", cmd[0])),
    }
}

/// Runs a program and hands its standard output to `on_chunk` as raw bytes as they come.
/// Standard error is collected and returned.
pub async fn run_chunks(cmd: &[&str], opts: Opts, mut on_chunk: impl FnMut(&[u8])) -> Output {
    let mut child = match command(cmd, &opts).spawn() {
        Ok(child) => child,
        Err(e) => return failed(format!("{}: {e}", cmd[0])),
    };
    let mut group = Group { pid: child.id().map(|p| p as i32) };
    let mut stdout = child.stdout.take().expect("piped");
    let mut stderr = child.stderr.take().expect("piped");
    let errors = tokio::spawn(async move {
        let mut text = Vec::new();
        let _ = stderr.read_to_end(&mut text).await;
        String::from_utf8_lossy(&text).into_owned()
    });
    let timeout = opts.timeout.unwrap_or(Duration::from_secs(15));
    let deadline = tokio::time::Instant::now() + timeout;
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        match tokio::time::timeout_at(deadline, stdout.read(&mut buf)).await {
            Ok(Ok(0)) | Ok(Err(_)) => break,
            Ok(Ok(n)) => on_chunk(&buf[..n]),
            Err(_) => return failed(format!("{} took too long and was stopped.", cmd[0])),
        }
    }
    match tokio::time::timeout_at(deadline, child.wait()).await {
        Ok(Ok(status)) => {
            group.pid = None;
            let stderr = errors.await.unwrap_or_default();
            Output { ok: status.success(), code: status.code().unwrap_or(-1), stdout: String::new(), stderr }
        }
        Ok(Err(e)) => failed(e.to_string()),
        Err(_) => failed(format!("{} took too long and was stopped.", cmd[0])),
    }
}

/// Where a program is on the PATH, if it is installed.
pub fn which(program: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_else(|| "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin".into());
    std::env::split_paths(&path).map(|d| d.join(program)).find(|p| {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    })
}

pub fn has(program: &str) -> bool {
    which(program).is_some()
}

pub fn read_text(path: impl AsRef<Path>) -> String {
    std::fs::read(path).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default()
}

/// Non-empty, trimmed lines.
pub fn lines(text: &str) -> Vec<String> {
    text.split('\n').map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect()
}

/// Last meaningful line of a command's output, for showing to the user.
pub fn reason(result: &Output, fallback: &str) -> String {
    let mut all = lines(&result.stderr);
    all.extend(lines(&result.stdout));
    all.pop().unwrap_or_else(|| fallback.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splitting() {
        let mut rest = String::new();
        let mut out = Vec::new();
        split_lines(&mut rest, "a\r\nb\rc\n\nd", &mut out);
        assert_eq!(out, ["a", "b", "c"]);
        assert_eq!(rest, "d");
    }

    #[tokio::test]
    async fn running() {
        let out = run(&["sh", "-c", "echo hi; echo oops >&2; exit 3"], Opts::default()).await;
        assert!(!out.ok);
        assert_eq!(out.code, 3);
        assert_eq!(out.stdout.trim(), "hi");
        assert_eq!(reason(&out, "x"), "hi");
        let slow = run(&["sh", "-c", "sleep 5"], Opts { timeout: Some(Duration::from_millis(200)), ..Default::default() }).await;
        assert!(!slow.ok);
        let mut seen = Vec::new();
        let out = run_lines(&["sh", "-c", "printf 'one\\ntwo\\r'; echo three >&2"], Opts::default(), |l| seen.push(l.to_string())).await;
        assert!(out.ok);
        seen.sort();
        assert_eq!(seen, ["one", "three", "two"]);
        let missing = run(&["definitely-not-a-program-xyz"], Opts::default()).await;
        assert!(!missing.ok);
    }
}
