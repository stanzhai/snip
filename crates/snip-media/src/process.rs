//! Spawning ffmpeg / ffprobe the way LosslessCut does through execa: buffered output, a per-process
//! cancel flag, an optional timeout, line callbacks on stdout and stderr, and `SIGTERM` → `SIGKILL`
//! after 5 s when cancelled or timed out.

use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// A line callback that owns what it needs (send it channels or `Arc<Mutex<_>>`).
pub type LineCallback = Box<dyn FnMut(&str) + Send + 'static>;

/// Where the ffmpeg and ffprobe executables are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FfPaths {
    pub ffmpeg: PathBuf,
    pub ffprobe: PathBuf,
}

impl FfPaths {
    fn exe(name: &str) -> String {
        if cfg!(windows) { format!("{name}.exe") } else { name.to_owned() }
    }

    /// Resolution order, as LosslessCut: a custom directory (setting `customFfPath`), then the bundled
    /// binaries ([`Self::bundled_dir`]), then `PATH` (a Finder-launched app has no Homebrew there).
    pub fn discover(custom_dir: Option<&Path>) -> Result<Self, String> {
        let (ffmpeg, ffprobe) = (Self::exe("ffmpeg"), Self::exe("ffprobe"));
        if let Some(dir) = custom_dir {
            let p = Self { ffmpeg: dir.join(&ffmpeg), ffprobe: dir.join(&ffprobe) };
            if p.ffmpeg.is_file() {
                return Ok(p);
            }
        }
        if let Some(base) = std::env::current_exe().ok().and_then(|exe| exe.parent().map(Path::to_path_buf)).and_then(|dir| Self::bundled_dir(&dir)) {
            // The bundled Linux/Windows builds are shared-library builds: their `.so`/`.dll` files
            // sit next to the executables, which a child process only finds through the loader path.
            prepend_library_path(&base);
            return Ok(Self { ffmpeg: base.join(&ffmpeg), ffprobe: base.join(&ffprobe) });
        }
        Ok(Self { ffmpeg: PathBuf::from(ffmpeg), ffprobe: PathBuf::from(ffprobe) })
    }

    /// The first directory beside an executable in `exe_dir` that holds ffmpeg: LosslessCut's
    /// `ffmpeg/` and `resources/`, the executable's own directory, or — a macOS bundle, whose
    /// executable is in `Contents/MacOS` and whose `Contents/Resources` is the bundle's.
    fn bundled_dir(exe_dir: &Path) -> Option<PathBuf> {
        let bundle_resources = exe_dir.parent().unwrap_or(exe_dir).join("Resources");
        [exe_dir.join("ffmpeg"), exe_dir.join("resources"), exe_dir.join("Resources"), bundle_resources, exe_dir.to_path_buf()]
            .into_iter()
            .find(|base| base.join(Self::exe("ffmpeg")).is_file())
    }

    /// Whether both executables can be started (`checkFfExists`).
    pub fn exists(&self) -> bool {
        self.ffmpeg.is_file() && self.ffprobe.is_file()
    }
}

/// Puts `dir` in front of the dynamic loader's search path so the bundled ffmpeg finds its shared
/// libraries (LosslessCut's electron-builder does this with `rpath`/`LD_LIBRARY_PATH` wrappers). Set
/// process-wide, so every ffmpeg/ffprobe child inherits it.
fn prepend_library_path(dir: &Path) {
    let Some(dir) = dir.to_str() else { return };
    let key = if cfg!(target_os = "macos") { "DYLD_LIBRARY_PATH" } else { "LD_LIBRARY_PATH" };
    let existing = std::env::var(key).unwrap_or_default();
    let joined = if existing.is_empty() { dir.to_owned() } else { format!("{dir}:{existing}") };
    // SAFETY: `discover` runs once at startup, before any thread that reads the environment exists.
    unsafe { std::env::set_var(key, joined) };
}

/// A cooperative cancel flag, shared by every process started under it (LosslessCut `abortFfmpegs`).
#[derive(Debug, Clone, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum FfError {
    /// The executable could not be started.
    Spawn { cmd: String, message: String },
    /// The process exited non-zero.
    Failed { cmd: String, exit_code: Option<i32>, stderr: String },
    /// Killed after `timeout`.
    TimedOut { cmd: String },
    /// Cancelled through [`Cancel`].
    Cancelled { cmd: String },
}

impl FfError {
    pub fn cmd(&self) -> &str {
        match self {
            FfError::Spawn { cmd, .. } | FfError::Failed { cmd, .. } | FfError::TimedOut { cmd } | FfError::Cancelled { cmd } => cmd,
        }
    }

    /// LosslessCut `isOutOfSpaceError`.
    pub fn is_out_of_space(&self) -> bool {
        matches!(self, FfError::Failed { stderr, .. } if stderr.contains("No space left on device"))
    }

    /// LosslessCut `isMuxNotSupported`.
    pub fn is_mux_not_supported(&self) -> bool {
        static RE: std::sync::LazyLock<regex::Regex> =
            std::sync::LazyLock::new(|| regex::Regex::new(r"Could not write header .*incorrect codec parameters .*Invalid argument").expect("valid regex"));
        matches!(self, FfError::Failed { stderr, .. } if RE.is_match(stderr))
    }

    /// `true` when the user cancelled (or the process was killed), as LosslessCut `isAbortedError`.
    pub fn is_aborted(&self) -> bool {
        matches!(self, FfError::Cancelled { .. })
    }
}

impl std::fmt::Display for FfError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FfError::Spawn { cmd, message } => write!(f, "Could not start {cmd}: {message}"),
            FfError::Failed { cmd, exit_code, stderr } => write!(f, "{cmd} failed (exit code {exit_code:?}): {}", stderr.trim()),
            FfError::TimedOut { cmd } => write!(f, "{cmd} timed out"),
            FfError::Cancelled { cmd } => write!(f, "{cmd} was cancelled"),
        }
    }
}

impl std::error::Error for FfError {}

/// Everything a finished process produced.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FfOutput {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub exit_code: Option<i32>,
}

impl FfOutput {
    pub fn stdout_string(&self) -> String {
        String::from_utf8_lossy(&self.stdout).into_owned()
    }

    pub fn stderr_string(&self) -> String {
        String::from_utf8_lossy(&self.stderr).into_owned()
    }
}

/// Options for [`run`] and [`spawn`].
#[derive(Default)]
pub struct RunOptions {
    pub env: Vec<(String, String)>,
    /// Bytes written to the child's stdin before it is closed.
    pub stdin: Option<Vec<u8>>,
    pub timeout: Option<Duration>,
    pub cancel: Option<Cancel>,
    /// Called for every line on stdout (`\n`, `\r\n` or a lone `\r` end a line).
    pub stdout_lines: Option<LineCallback>,
    /// Called for every line on stderr.
    pub stderr_lines: Option<LineCallback>,
    /// Keep at most this much of stdout/stderr in memory (progress lines add up); `None` keeps everything.
    pub max_capture: Option<usize>,
    /// Do not capture stdout at all: the caller reads it through [`Spawned::stdout`].
    pub stream_stdout: bool,
}

const DEFAULT_MAX_CAPTURE: usize = 4 * 1024 * 1024;
const KILL_GRACE: Duration = Duration::from_secs(5);

/// The command line as shown to the user (LosslessCut `getFfCommandLine`).
pub fn command_line(exe: &Path, args: &[String]) -> String {
    let name = exe.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| exe.display().to_string());
    snip_core::export::get_ff_command_line(&name, args, cfg!(windows))
}

/// Splits ffmpeg output into lines: `\n`, `\r\n` and a lone `\r` all end a line.
pub fn split_lines(buf: &[u8]) -> Vec<String> {
    let mut lines = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while i < buf.len() {
        match buf[i] {
            b'\n' => {
                lines.push(String::from_utf8_lossy(&buf[start..i]).into_owned());
                start = i + 1;
            }
            b'\r' => {
                lines.push(String::from_utf8_lossy(&buf[start..i]).into_owned());
                start = i + 1;
                if buf.get(start) == Some(&b'\n') {
                    start += 1;
                    i += 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    lines
}

/// Reads a pipe line by line, reporting each line and keeping at most `cap` bytes of the raw output.
/// Collects a child's output: raw bytes when no line callback is given (an image, a frame), else
/// as text, line by line. The text path rewrites what it collects (lossy UTF-8, line ends joined to
/// `\n`), so it must never carry a picture.
fn pump<R: Read + Send + 'static>(reader: R, cap: usize, mut on_line: Option<LineCallback>) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut collected: Vec<u8> = Vec::new();
        let mut reader = BufReader::new(reader);
        let mut chunk = [0_u8; 16 * 1024];
        if on_line.is_none() {
            loop {
                match reader.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if collected.len() < cap {
                            let room = cap - collected.len();
                            collected.extend_from_slice(&chunk[..n.min(room)]);
                        }
                    }
                }
            }
            return collected;
        }
        let mut pending: Vec<u8> = Vec::new();
        let mut skip_lf = false;
        fn emit(pending: &mut Vec<u8>, collected: &mut Vec<u8>, cap: usize, on_line: &mut Option<LineCallback>) {
            let line = String::from_utf8_lossy(pending).into_owned();
            pending.clear();
            if let Some(cb) = on_line.as_mut() {
                cb(&line);
            }
            if collected.len() < cap {
                collected.extend_from_slice(line.as_bytes());
                collected.push(b'\n');
            }
        }
        loop {
            let n = match reader.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
            for &b in &chunk[..n] {
                if skip_lf {
                    skip_lf = false;
                    if b == b'\n' {
                        continue;
                    }
                }
                if b == b'\n' || b == b'\r' {
                    skip_lf = b == b'\r';
                    emit(&mut pending, &mut collected, cap, &mut on_line);
                } else {
                    pending.push(b);
                }
            }
        }
        if !pending.is_empty() {
            emit(&mut pending, &mut collected, cap, &mut on_line);
        }
        collected
    })
}

/// A running process. Dropping it kills the process.
pub struct Spawned {
    child: Child,
    /// Present only when `stream_stdout` was set.
    pub stdout: Option<ChildStdout>,
    pumps: Vec<std::thread::JoinHandle<Vec<u8>>>,
    stdout_pump: Option<std::thread::JoinHandle<Vec<u8>>>,
    cancel: Option<Cancel>,
    deadline: Option<Instant>,
    cmd: String,
    terminated: Option<Instant>,
}

impl Spawned {
    pub fn command_line(&self) -> &str {
        &self.cmd
    }

    pub fn id(&self) -> u32 {
        self.child.id()
    }

    /// Requests a graceful stop (SIGTERM); ffmpeg then writes a proper trailer.
    pub fn terminate(&mut self) {
        if self.terminated.is_none() {
            self.terminated = Some(Instant::now());
            #[cfg(unix)]
            // SAFETY: plain kill(2) on our own child process.
            unsafe {
                libc::kill(self.child.id() as i32, libc::SIGTERM);
            }
            #[cfg(not(unix))]
            {
                let _ = self.child.kill();
            }
        }
    }

    /// Kills the process outright (SIGKILL / TerminateProcess).
    pub fn kill(&mut self) {
        self.terminated = Some(Instant::now() - KILL_GRACE);
        let _ = self.child.kill();
    }

    /// Waits for the process, honouring the cancel flag and the timeout. Stdout is accumulated unless the
    /// caller set `stream_stdout` (then it must have read [`Spawned::stdout`] first).
    pub fn wait(mut self) -> Result<FfOutput, FfError> {
        let mut aborted: Option<FfError> = None;
        loop {
            if aborted.is_none() {
                if self.cancel.as_ref().is_some_and(Cancel::is_cancelled) {
                    self.terminate();
                    aborted = Some(FfError::Cancelled { cmd: self.cmd.clone() });
                } else if self.deadline.is_some_and(|d| Instant::now() >= d) {
                    self.terminate();
                    aborted = Some(FfError::TimedOut { cmd: self.cmd.clone() });
                }
            }
            if self.terminated.is_some_and(|t| t.elapsed() >= KILL_GRACE) {
                self.kill();
            }
            match self.child.try_wait() {
                Ok(Some(status)) => {
                    let stdout = self.stdout_pump.take().and_then(|h| h.join().ok()).unwrap_or_default();
                    let stderr = self.pumps.pop().and_then(|h| h.join().ok()).unwrap_or_default();
                    let output = FfOutput { stdout, stderr, exit_code: status.code() };
                    return match aborted {
                        Some(err) => Err(err),
                        None if output.exit_code == Some(0) => Ok(output),
                        None => Err(FfError::Failed { cmd: self.cmd.clone(), exit_code: output.exit_code, stderr: output.stderr_string() }),
                    };
                }
                Ok(None) => {}
                Err(e) => return Err(FfError::Spawn { cmd: self.cmd.clone(), message: e.to_string() }),
            }
            std::thread::sleep(Duration::from_millis(15));
        }
    }
}

impl Drop for Spawned {
    fn drop(&mut self) {
        self.terminate();
        // Give ffmpeg a moment to write its trailer, then kill.
        let deadline = Instant::now() + Duration::from_millis(300);
        while Instant::now() < deadline {
            if self.child.try_wait().map(|s| s.is_some()).unwrap_or(true) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        self.kill();
        let _ = self.child.wait();
    }
}

/// Starts a process and pumps its stderr (and stdout unless `stream_stdout`) in background threads.
pub fn spawn(exe: &Path, args: &[String], opts: RunOptions) -> Result<Spawned, FfError> {
    let cmd = command_line(exe, args);
    let mut command = Command::new(exe);
    command.args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    for (k, v) in &opts.env {
        command.env(k, v);
    }
    let mut child = command.spawn().map_err(|e| FfError::Spawn { cmd: cmd.clone(), message: e.to_string() })?;
    let stdin = child.stdin.take();
    match (stdin, opts.stdin) {
        (Some(mut stdin), Some(input)) => {
            std::thread::spawn(move || {
                let _ = stdin.write_all(&input);
            });
        }
        (Some(stdin), None) => drop(stdin),
        _ => {}
    }
    let cap = opts.max_capture.unwrap_or(DEFAULT_MAX_CAPTURE);
    let pumps = vec![pump(child.stderr.take().expect("stderr piped"), cap, opts.stderr_lines)];
    let (stdout, stdout_pump) = match (opts.stream_stdout, child.stdout.take()) {
        (true, Some(stdout)) => (Some(stdout), None),
        (false, Some(stdout)) => (None, Some(pump(stdout, cap, opts.stdout_lines))),
        (_, None) => (None, None),
    };
    Ok(Spawned { child, stdout, pumps, stdout_pump, cancel: opts.cancel, deadline: opts.timeout.map(|t| Instant::now() + t), cmd, terminated: None })
}

/// Runs a process to completion with stdout captured (and optionally reported line by line).
pub fn run(exe: &Path, args: &[String], opts: RunOptions) -> Result<FfOutput, FfError> {
    spawn(exe, args, RunOptions { stream_stdout: false, ..opts })?.wait()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths() -> FfPaths {
        FfPaths::discover(None).unwrap()
    }

    #[test]
    fn splits_progress_lines() {
        assert_eq!(split_lines(b"a\rframe=1\ntime=2\r\n"), vec!["a", "frame=1", "time=2"]);
    }

    #[test]
    fn runs_ok_and_fails() {
        let paths = paths();
        let err = run(&paths.ffmpeg, &["-hide_banner".into(), "-i".into(), "/nonexistent".into()], RunOptions::default()).unwrap_err();
        assert!(matches!(err, FfError::Failed { .. }), "{err:?}");
        let out = run(&paths.ffmpeg, &["-hide_banner".into(), "-version".into()], RunOptions::default()).unwrap();
        assert!(out.stdout_string().contains("ffmpeg version"));
    }

    #[test]
    fn cancel_and_timeout() {
        let paths = paths();
        let cancel = Cancel::new();
        let cancel2 = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            cancel2.cancel();
        });
        let err = run(&paths.ffmpeg, &["-hide_banner".into(), "-f".into(), "lavfi".into(), "-i".into(), "testsrc=size=64x64".into(), "-f".into(), "null".into(), "-".into()], RunOptions { cancel: Some(cancel), ..RunOptions::default() }).unwrap_err();
        assert!(matches!(err, FfError::Cancelled { .. }), "{err:?}");
        let err = run(&paths.ffmpeg, &["-hide_banner".into(), "-f".into(), "lavfi".into(), "-i".into(), "testsrc=size=64x64".into(), "-f".into(), "null".into(), "-".into()], RunOptions { timeout: Some(Duration::from_millis(300)), ..RunOptions::default() }).unwrap_err();
        assert!(matches!(err, FfError::TimedOut { .. }), "{err:?}");
    }

    #[test]
    fn bundled_beside_the_executable() {
        let root = std::env::temp_dir().join(format!("snip-bundled-{}", std::process::id()));
        let macos = root.join("Snip.app/Contents/MacOS");
        let resources = root.join("Snip.app/Contents/Resources");
        std::fs::create_dir_all(&macos).unwrap();
        std::fs::create_dir_all(&resources).unwrap();
        assert_eq!(FfPaths::bundled_dir(&macos), None, "nothing bundled: PATH");

        // the bundle: Contents/Resources beside Contents/MacOS, not under it
        std::fs::write(resources.join(FfPaths::exe("ffmpeg")), b"").unwrap();
        assert_eq!(FfPaths::bundled_dir(&macos), Some(resources));

        // LosslessCut's portable layout beside the executable comes first
        std::fs::create_dir_all(macos.join("ffmpeg")).unwrap();
        std::fs::write(macos.join("ffmpeg").join(FfPaths::exe("ffmpeg")), b"").unwrap();
        assert_eq!(FfPaths::bundled_dir(&macos), Some(macos.join("ffmpeg")));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn stderr_lines_arrive() {
        let paths = paths();
        let lines = Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = lines.clone();
        run(&paths.ffmpeg, &["-hide_banner".into(), "-f".into(), "lavfi".into(), "-i".into(), "testsrc=size=64x64:rate=10".into(), "-t".into(), "0.5".into(), "-f".into(), "null".into(), "-".into()], RunOptions {
            stderr_lines: Some(Box::new(move |line| sink.lock().unwrap().push(line.to_owned()))),
            ..RunOptions::default()
        }).unwrap();
        let lines = lines.lock().unwrap();
        assert!(lines.iter().any(|l| l.contains("frame=")), "{lines:?}");
    }
}
