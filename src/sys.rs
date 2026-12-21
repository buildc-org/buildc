pub fn restore_sigpipe() {
    // SAFETY: SIG_DFL installs no handler, so no handler can run asynchronously against this process.
    unsafe { libc::signal(libc::SIGPIPE, libc::SIG_DFL) };
}

pub(crate) fn privileged() -> bool {
    // SAFETY: geteuid takes no argument and cannot fail, so the block has no precondition to keep.
    (unsafe { libc::geteuid() }) == 0
}

static INTERRUPTS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

extern "C" fn interrupted(_: libc::c_int) {
    INTERRUPTS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
}

pub(crate) struct Signals {
    interrupt: libc::sigaction,
    pipe: libc::sigaction,
}

impl Signals {
    /// The counter and the signal actions are process-wide. Only one Signals value lives at a time.
    pub(crate) fn caught() -> Result<Self, String> {
        INTERRUPTS.store(0, std::sync::atomic::Ordering::SeqCst);
        let handler = interrupted as extern "C" fn(libc::c_int) as libc::sighandler_t;
        Ok(Self {
            interrupt: replaced(libc::SIGINT, handler)?,
            // A write to a plugin that has already exited then returns an error and does not end buildc.
            pipe: replaced(libc::SIGPIPE, libc::SIG_IGN)?,
        })
    }

    pub(crate) fn interrupts(&self) -> usize {
        INTERRUPTS.load(std::sync::atomic::Ordering::SeqCst)
    }
}

impl Drop for Signals {
    fn drop(&mut self) {
        restored(libc::SIGINT, &self.interrupt);
        restored(libc::SIGPIPE, &self.pipe);
    }
}

fn replaced(signal: libc::c_int, handler: libc::sighandler_t) -> Result<libc::sigaction, String> {
    // SAFETY: libc::sigaction is a plain C struct. All zero bytes form a valid action with an empty signal mask.
    let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
    action.sa_sigaction = handler;
    action.sa_flags = libc::SA_RESTART;
    // SAFETY: libc::sigaction is a plain C struct. All zero bytes form a valid action with an empty signal mask.
    let mut before: libc::sigaction = unsafe { std::mem::zeroed() };
    // SAFETY: action and before outlive the call. The installed handler `interrupted` only adds to an atomic counter. An atomic add is async-signal-safe.
    let done = unsafe { libc::sigaction(signal, &action, &mut before) };
    match done {
        0 => Ok(before),
        _ => Err(format!(
            "cannot catch signal {signal}: {}",
            std::io::Error::last_os_error()
        )),
    }
}

fn restored(signal: libc::c_int, before: &libc::sigaction) {
    // SAFETY: before holds an action that an earlier sigaction call returned. A null old-action pointer asks the kernel to report nothing back.
    let done = unsafe { libc::sigaction(signal, before, std::ptr::null_mut()) };
    if done != 0 {
        eprintln!(
            "buildc could not restore signal {signal}: {}",
            std::io::Error::last_os_error()
        );
    }
}

pub(crate) fn signal_group(leader: u32, signal: libc::c_int) -> std::io::Result<()> {
    let group = libc::pid_t::try_from(leader)
        .map_err(|_| std::io::Error::from_raw_os_error(libc::ESRCH))?;
    // SAFETY: killpg reads no memory. A wrong group yields an error code.
    let done = unsafe { libc::killpg(group, signal) };
    match done {
        0 => Ok(()),
        _ => Err(std::io::Error::last_os_error()),
    }
}

#[cfg(test)]
mod tests {
    use super::{signal_group, Signals};

    fn action_of(signal: libc::c_int) -> libc::sighandler_t {
        // SAFETY: current is a valid zeroed sigaction. A null new-action pointer changes no action.
        let mut current: libc::sigaction = unsafe { std::mem::zeroed() };
        // SAFETY: current is a valid zeroed sigaction. A null new-action pointer changes no action.
        let done = unsafe { libc::sigaction(signal, std::ptr::null(), &mut current) };
        assert_eq!(done, 0, "the kernel reports the action of signal {signal}");
        current.sa_sigaction
    }

    #[test]
    fn a_ctrl_c_while_a_plugin_runs_is_counted_and_the_old_actions_come_back() {
        let interrupt_before = action_of(libc::SIGINT);
        let pipe_before = action_of(libc::SIGPIPE);
        let signals = Signals::caught().expect("buildc catches the signals");
        assert_eq!(action_of(libc::SIGPIPE), libc::SIG_IGN);
        // SAFETY: Signals::caught installed the counting handler before this call.
        unsafe { libc::raise(libc::SIGINT) };
        // SAFETY: Signals::caught installed the counting handler before this call.
        unsafe { libc::raise(libc::SIGINT) };
        assert_eq!(signals.interrupts(), 2);
        drop(signals);
        assert_eq!(action_of(libc::SIGINT), interrupt_before);
        assert_eq!(action_of(libc::SIGPIPE), pipe_before);
    }

    #[test]
    fn a_group_signal_reaches_a_live_group_and_reports_a_missing_one() {
        use std::os::unix::process::CommandExt;
        let mut child = std::process::Command::new("sleep")
            .arg("10")
            .process_group(0)
            .spawn()
            .expect("the test starts sleep");
        assert!(signal_group(child.id(), 0).is_ok());
        signal_group(child.id(), libc::SIGKILL).expect("the test ends its own sleep");
        child.wait().expect("the test waits for its own sleep");
        let missing = signal_group(child.id(), 0).expect_err("the group is gone");
        assert_eq!(missing.raw_os_error(), Some(libc::ESRCH));
    }
}
