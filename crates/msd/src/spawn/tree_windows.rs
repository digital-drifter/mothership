//! Killing a session's whole process tree on Windows with a Job object.

use portable_pty::Child;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject, TerminateJobObject,
};
use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SET_QUOTA, PROCESS_TERMINATE};

/// The program a session runs and everything it started, held in a Job object. Closing the job
/// (on drop) kills any survivors, so a daemon that dies takes its sessions with it.
pub struct ProcessTree {
    child: Box<dyn Child + Send + Sync>,
    pid: u32,
    job: HANDLE,
}

// SAFETY: a Job object handle may be used from any thread.
unsafe impl Send for ProcessTree {}

impl ProcessTree {
    pub(super) fn new(child: Box<dyn Child + Send + Sync>) -> std::io::Result<ProcessTree> {
        let pid = child
            .process_id()
            .ok_or_else(|| std::io::Error::other("the child has no process id"))?;
        // SAFETY: the calls follow their documented contracts; handles are closed on failure.
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job.is_null() {
                return Err(std::io::Error::last_os_error());
            }
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let ok = SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const _,
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
            if ok == 0 {
                let err = std::io::Error::last_os_error();
                CloseHandle(job);
                return Err(err);
            }
            // The child has been running since before it joins the job, so a grandchild it
            // started in that short window would not be in the job. That race is accepted.
            let process = OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, 0, pid);
            if process.is_null() {
                let err = std::io::Error::last_os_error();
                CloseHandle(job);
                return Err(err);
            }
            let assigned = AssignProcessToJobObject(job, process);
            let err = std::io::Error::last_os_error();
            CloseHandle(process);
            if assigned == 0 {
                CloseHandle(job);
                return Err(err);
            }
            Ok(ProcessTree { child, pid, job })
        }
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// Terminates every process in the job. Safe to call again, or after the process exited.
    pub fn kill_tree(&mut self) {
        // SAFETY: the handle is valid until drop. Terminating an empty job is harmless.
        unsafe { TerminateJobObject(self.job, 1) };
    }

    /// Waits for the child and returns its exit code.
    pub fn wait(&mut self) -> Option<i32> {
        self.child.wait().ok().map(|s| s.exit_code() as i32)
    }

    /// `None` while the child runs; otherwise its exit code.
    pub fn try_wait(&mut self) -> Option<Option<i32>> {
        match self.child.try_wait() {
            Ok(Some(status)) => Some(Some(status.exit_code() as i32)),
            Ok(None) => None,
            Err(_) => Some(None),
        }
    }
}

impl Drop for ProcessTree {
    fn drop(&mut self) {
        // SAFETY: closing the last handle kills survivors (KILL_ON_JOB_CLOSE), as intended.
        unsafe { CloseHandle(self.job) };
    }
}
