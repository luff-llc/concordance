//! Nonblocking stdio lets one step deadline cover input, both output streams and exit.
use crate::Result;
use std::{
    io::{self, PipeReader, PipeWriter, Read, Write},
    process::{Child, Command, ExitStatus},
    time::{Duration, Instant},
};

const OUTPUT_LIMIT: usize = 1024 * 1024;

pub(super) struct Process {
    child: Child,
    input: Option<PipeWriter>,
    output: Option<PipeReader>,
    error: Option<PipeReader>,
    cleaned: bool,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    stdout_bytes: usize,
    stderr_bytes: usize,
}

impl Process {
    pub fn run<T>(mut command: Command, observe: impl FnOnce(Self) -> Result<T>) -> Result<T> {
        let temp_parent = command
            .get_current_dir()
            .and_then(std::path::Path::parent)
            .ok_or("missing chain working directory")?;
        let mut home = crate::chains::Temp::under(temp_parent)?;
        command.env("HOME", &home.0);
        // observe owns the process; its Drop terminates and waits for the child
        // before we remove anything it wrote. Keep both errors if cleanup fails.
        let observed = Self::spawn(command).and_then(observe);
        if let Err(error) = home.remove() {
            let failure = format!("could not remove step HOME ({})", error.kind());
            return Err(match observed {
                Ok(_) => failure.into(),
                Err(original) => format!("{original}; {failure}").into(),
            });
        }
        observed
    }

    #[cfg(unix)]
    fn spawn(mut command: Command) -> Result<Self> {
        use std::os::unix::process::CommandExt;
        let (stdin, input) = io::pipe()?;
        let (output, stdout) = io::pipe()?;
        let (error, stderr) = io::pipe()?;
        let child = command
            .process_group(0)
            .stdin(stdin)
            .stdout(stdout)
            .stderr(stderr)
            .spawn()?;
        Ok(Self {
            child,
            cleaned: false,
            input: Some(input),
            output: Some(output),
            error: Some(error),
            stdout: vec![],
            stderr: vec![],
            stdout_bytes: 0,
            stderr_bytes: 0,
        })
    }

    #[cfg(not(unix))]
    fn spawn(_: Command) -> Result<Self> {
        Err("chain execution requires Unix process groups".into())
    }

    fn pump(&mut self, deadline: Instant) -> Result<bool> {
        if Instant::now() >= deadline {
            return Err("step timed out".into());
        }
        let stdout = read_ready(&mut self.output, &mut self.stdout, &mut self.stdout_bytes)?;
        let stderr = read_ready(&mut self.error, &mut self.stderr, &mut self.stderr_bytes)?;
        Ok(stdout || stderr)
    }

    /// Charge output the server has already written to this call, even when
    /// its reply arrives with multiple chunks still pending on stderr.
    pub fn drain_ready(&mut self, deadline: Instant) -> Result<()> {
        while self.pump(deadline)? {}
        Ok(())
    }

    fn idle(deadline: Instant) {
        std::thread::sleep(
            Duration::from_millis(2).min(deadline.saturating_duration_since(Instant::now())),
        );
    }

    pub fn send(&mut self, mut data: &[u8], deadline: Instant) -> Result<()> {
        while !data.is_empty() {
            let progress = self.pump(deadline)?;
            let input = self.input.as_mut().ok_or("closed process input")?;
            if !ready(input, true)? {
                if !progress {
                    Self::idle(deadline);
                }
                continue;
            }
            // A single writer with a writable pipe can issue an atomic write of
            // PIPE_BUF bytes. POSIX guarantees PIPE_BUF is at least 512.
            match input.write(&data[..data.len().min(512)]) {
                Ok(0) => return Err("closed process input".into()),
                Ok(n) => data = &data[n..],
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    if !progress {
                        Self::idle(deadline);
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e.into()),
            }
        }
        Ok(())
    }

    pub fn wait(&mut self, deadline: Instant) -> Result<ExitStatus> {
        self.input.take();
        loop {
            let progress = self.pump(deadline)?;
            if self.output.is_none() && self.error.is_none() && exited(self)? {
                return Ok(self.finish()?);
            }
            if !progress {
                Self::idle(deadline);
            }
        }
    }

    fn finish(&mut self) -> io::Result<ExitStatus> {
        if self.cleaned {
            return self.child.wait();
        }
        self.cleaned = true;
        #[cfg(unix)]
        let targets = terminate_tree(self.child.id() as i32);
        let _ = self.child.kill();
        // Reap the leader before probing. A zombie still answers signal 0.
        let status = self.child.wait();
        #[cfg(unix)]
        wait_for_exit(targets);
        status
    }

    pub fn line(&mut self, deadline: Instant) -> Result<Vec<u8>> {
        // Scan each byte at most once even if the server writes one byte at a time.
        let mut searched = 0;
        loop {
            let progress = self.pump(deadline)?;
            if let Some(index) = self.stdout[searched..].iter().position(|&b| b == b'\n') {
                return Ok(self.stdout.drain(..=searched + index).collect());
            }
            if self.output.is_none() {
                return Err("MCP server closed its output".into());
            }
            searched = self.stdout.len();
            if !progress {
                Self::idle(deadline);
            }
        }
    }
}

fn read_ready(
    stream: &mut Option<PipeReader>,
    out: &mut Vec<u8>,
    total: &mut usize,
) -> Result<bool> {
    let Some(reader) = stream else {
        return Ok(false);
    };
    if !ready(reader, false)? {
        return Ok(false);
    }
    let mut chunk = [0; 8192];
    match reader.read(&mut chunk) {
        Ok(0) => {
            stream.take();
            Ok(true)
        }
        Ok(size) => {
            *total += size;
            if *total > OUTPUT_LIMIT {
                return Err("output-limit exceeded (1 MiB per stream per step)".into());
            }
            out.extend_from_slice(&chunk[..size]);
            Ok(true)
        }
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
            ) =>
        {
            Ok(false)
        }
        Err(e) => Err(e.into()),
    }
}

#[cfg(unix)]
fn ready(fd: &impl std::os::fd::AsRawFd, write: bool) -> io::Result<bool> {
    #[repr(C)]
    struct PollFd {
        fd: i32,
        events: i16,
        revents: i16,
    }
    #[cfg(target_os = "linux")]
    type Nfds = std::os::raw::c_ulong;
    #[cfg(not(target_os = "linux"))]
    type Nfds = u32;
    unsafe extern "C" {
        fn poll(fds: *mut PollFd, count: Nfds, timeout: i32) -> i32;
    }

    let mut item = PollFd {
        fd: fd.as_raw_fd(),
        events: if write {
            4 /* POLLOUT */
        } else {
            1 /* POLLIN */
        },
        revents: 0,
    };
    // SAFETY: poll gets one live descriptor and one correctly sized result slot.
    match unsafe { poll(&mut item, 1, 0) } {
        -1 => {
            let e = io::Error::last_os_error();
            if e.kind() == io::ErrorKind::Interrupted {
                Ok(false)
            } else {
                Err(e)
            }
        }
        n => Ok(n > 0),
    }
}
#[cfg(not(unix))]
fn ready<T>(_: &T, _: bool) -> io::Result<bool> {
    Err(io::ErrorKind::Unsupported.into())
}

/// Observe completion without freeing the leader's PID. Cleanup can then signal
/// the process group before wait() releases the identity the group was named for.
#[cfg(any(
    target_vendor = "apple",
    target_os = "linux",
    target_os = "freebsd",
    target_os = "dragonfly",
    target_os = "netbsd",
    target_os = "openbsd"
))]
fn exited(process: &mut Process) -> io::Result<bool> {
    #[cfg(any(target_os = "freebsd", target_os = "dragonfly"))]
    type WaitId = i64;
    #[cfg(not(any(target_os = "freebsd", target_os = "dragonfly")))]
    type WaitId = u32;
    #[cfg(target_os = "netbsd")]
    type IdType = i32;
    #[cfg(not(target_os = "netbsd"))]
    type IdType = u32;
    unsafe extern "C" {
        fn waitid(kind: IdType, pid: WaitId, info: *mut SigInfo, flags: i32) -> i32;
    }
    // siginfo_t starts with an int signal number on these systems. The rest
    // of this aligned buffer is larger than any of their siginfo_t layouts.
    #[repr(C, align(16))]
    struct SigInfo {
        signo: i32,
        rest: [u8; 252],
    }
    const WNOHANG: i32 = 1;
    #[cfg(target_vendor = "apple")]
    const WAIT_FLAGS: (IdType, i32, i32) = (1, 4, 0x20);
    #[cfg(target_os = "linux")]
    const WAIT_FLAGS: (IdType, i32, i32) = (1, 4, 0x01000000);
    #[cfg(any(target_os = "freebsd", target_os = "dragonfly"))]
    const WAIT_FLAGS: (IdType, i32, i32) = (0, 16, 8);
    #[cfg(target_os = "netbsd")]
    const WAIT_FLAGS: (IdType, i32, i32) = (1, 0x20, 0x00010000);
    #[cfg(target_os = "openbsd")]
    const WAIT_FLAGS: (IdType, i32, i32) = (2, 4, 0x10);
    let (p_pid, w_exited, w_nowait) = WAIT_FLAGS;
    let mut info = SigInfo {
        signo: 0,
        rest: [0; 252],
    };
    let pid = process.child.id();
    #[cfg(any(target_os = "freebsd", target_os = "dragonfly"))]
    let pid = i64::from(pid);
    // SAFETY: the kernel writes only its siginfo_t into aligned writable storage.
    if unsafe { waitid(p_pid, pid, &mut info, w_exited | WNOHANG | w_nowait) } == -1 {
        let e = io::Error::last_os_error();
        if e.kind() == io::ErrorKind::Interrupted {
            return Ok(false);
        }
        return Err(e);
    }
    Ok(info.signo != 0)
}

#[cfg(not(any(
    target_vendor = "apple",
    target_os = "linux",
    target_os = "freebsd",
    target_os = "dragonfly",
    target_os = "netbsd",
    target_os = "openbsd"
)))]
fn exited(process: &mut Process) -> io::Result<bool> {
    if process.child.try_wait()?.is_some() {
        // try_wait has released the PID. finish() must never signal it.
        process.cleaned = true;
    }
    Ok(process.cleaned)
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.finish();
    }
}

#[cfg(unix)]
unsafe extern "C" {
    fn kill(pid: i32, signal: i32) -> i32;
}

#[cfg(unix)]
fn terminate_tree(root: i32) -> std::collections::HashSet<i32> {
    use std::collections::HashSet;

    #[cfg(any(
        target_os = "macos",
        all(
            target_os = "linux",
            any(target_arch = "sparc", target_arch = "sparc64")
        )
    ))]
    const STOP: i32 = 17;
    #[cfg(all(
        target_os = "linux",
        any(
            target_arch = "mips",
            target_arch = "mips64",
            target_arch = "mips32r6",
            target_arch = "mips64r6"
        )
    ))]
    const STOP: i32 = 23;
    #[cfg(all(
        target_os = "linux",
        not(any(
            target_arch = "sparc",
            target_arch = "sparc64",
            target_arch = "mips",
            target_arch = "mips64",
            target_arch = "mips32r6",
            target_arch = "mips64r6"
        ))
    ))]
    const STOP: i32 = 19;

    // Freeze the group before walking it. A stopped parent cannot start another
    // child or reap a PID while we are inspecting the tree.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    unsafe {
        kill(-root, STOP);
    }
    // Keep the immediate server alive while discovering descendants that started
    // their own group or session. Killing it first would reparent those children.
    let mut todo = vec![root];
    let mut seen = HashSet::new();
    while let Some(pid) = todo.pop() {
        if !seen.insert(pid) {
            continue;
        }
        for child in children(pid) {
            // Freeze detached members too, before discovering their children.
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            unsafe {
                kill(child, STOP);
            }
            todo.push(child);
        }
    }
    seen.remove(&root);
    for &pid in &seen {
        // SAFETY: these positive IDs came from the descendant walk.
        unsafe { kill(pid, 9) };
    }
    // SAFETY: the group was created at spawn and its leader has not been reaped.
    unsafe { kill(-root, 9) };
    seen.insert(-root);
    seen
}

#[cfg(unix)]
fn wait_for_exit(mut targets: std::collections::HashSet<i32>) {
    let deadline = Instant::now() + Duration::from_millis(200);
    loop {
        // Signal 0 only probes existence, even if an ID has since been reused.
        targets.retain(|&target| {
            const ESRCH: i32 = 3;
            (unsafe { kill(target, 0) }) == 0
                || io::Error::last_os_error().raw_os_error() != Some(ESRCH)
        });
        if targets.is_empty() || Instant::now() >= deadline {
            break;
        }
        Process::idle(deadline);
    }
}

#[cfg(target_os = "macos")]
fn children(pid: i32) -> Vec<i32> {
    unsafe extern "C" {
        fn proc_listchildpids(parent: i32, buffer: *mut i32, bytes: i32) -> i32;
    }
    let mut list = vec![0; 16];
    loop {
        // SAFETY: the buffer has room for exactly the supplied byte count.
        let count = unsafe {
            proc_listchildpids(
                pid,
                list.as_mut_ptr(),
                std::mem::size_of_val(list.as_slice()) as i32,
            )
        }
        .max(0) as usize;
        if count < list.len() {
            list.truncate(count);
            // Darwin may return zeroed entries during process exit. PID 0 is
            // never an owned child and has special meaning to kill(2).
            list.retain(|&child| child > 0);
            return list;
        }
        list.resize(list.len() * 2, 0);
    }
}

#[cfg(target_os = "linux")]
fn children(pid: i32) -> Vec<i32> {
    // Each task lists the children it forked, including non-main server threads.
    std::fs::read_dir(format!("/proc/{pid}/task"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|task| std::fs::read_to_string(task.path().join("children")).ok())
        .flat_map(|ids| {
            ids.split_whitespace()
                .filter_map(|n| n.parse::<i32>().ok())
                .collect::<Vec<_>>()
        })
        .filter(|&pid| pid > 0)
        .collect()
}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
fn children(_: i32) -> Vec<i32> {
    vec![]
}
