/// Windows Job Object wrapper ensuring child processes (`ffmpeg`, `yt-dlp`) terminate on drop/close.
#[cfg(windows)]
pub struct ChildJob {
    handle: windows_sys::Win32::Foundation::HANDLE,
}

#[cfg(windows)]
// SAFETY: Windows Job Object handles are kernel handles safe to send/share across threads and close from any thread.
unsafe impl Send for ChildJob {}
#[cfg(windows)]
// SAFETY: Kernel HANDLE synchronization is managed by the OS.
unsafe impl Sync for ChildJob {}

#[cfg(windows)]
impl ChildJob {
    pub fn new() -> Option<Self> {
        use std::mem::{size_of, zeroed};
        use std::ptr::null;
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::JobObjects::{
            CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        };

        // SAFETY: Passing null security attributes and unnamed job object is valid Win32 usage.
        let handle = unsafe { CreateJobObjectW(null(), null()) };
        if handle.is_null() {
            return None;
        }
        // SAFETY: Zero-initializing POD struct before populating BasicLimitInformation.LimitFlags.
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { zeroed() };
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: `handle` is a valid job object and `info` has exact size `size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>()`.
        let ok = unsafe {
            SetInformationJobObject(
                handle,
                JobObjectExtendedLimitInformation,
                (&raw const info).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        };
        if ok == 0 {
            // SAFETY: Close valid handle on failure.
            unsafe { CloseHandle(handle) };
            return None;
        }
        Some(Self { handle })
    }

    /// Assign a spawned child PID to this job object so closing/dropping the job kills the entire tree.
    pub fn assign_pid(&self, pid: u32) -> bool {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::JobObjects::AssignProcessToJobObject;
        use windows_sys::Win32::System::Threading::{
            OpenProcess, PROCESS_SET_QUOTA, PROCESS_TERMINATE,
        };

        // SAFETY: Standard Win32 OpenProcess with minimal required rights for AssignProcessToJobObject.
        let proc = unsafe { OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, 0, pid) };
        if proc.is_null() {
            return false;
        }
        // SAFETY: Both `self.handle` and `proc` are valid handles.
        let ok = unsafe { AssignProcessToJobObject(self.handle, proc) };
        // SAFETY: Close temporary process handle.
        unsafe { CloseHandle(proc) };
        ok != 0
    }

    /// Explicitly terminate all processes in this job object.
    pub fn terminate(&self) {
        use windows_sys::Win32::System::JobObjects::TerminateJobObject;
        // SAFETY: `self.handle` is a valid job object owned by self.
        unsafe { TerminateJobObject(self.handle, 1) };
    }
}

#[cfg(windows)]
impl Drop for ChildJob {
    fn drop(&mut self) {
        use windows_sys::Win32::Foundation::CloseHandle;
        // SAFETY: `self.handle` is owned by `self` and closed once on drop (triggering KILL_ON_JOB_CLOSE).
        unsafe { CloseHandle(self.handle) };
    }
}

#[cfg(not(windows))]
pub struct ChildJob;

#[cfg(not(windows))]
impl ChildJob {
    pub fn new() -> Option<Self> {
        Some(Self)
    }

    pub fn assign_pid(&self, _pid: u32) -> bool {
        true
    }

    pub fn terminate(&self) {}
}
