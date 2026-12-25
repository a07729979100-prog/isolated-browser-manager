#[cfg(windows)]
mod imp {
    use std::mem::size_of;
    use std::ptr::null;

    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectBasicAccountingInformation,
        JobObjectExtendedLimitInformation, QueryInformationJobObject, SetInformationJobObject,
        TerminateJobObject, JOBOBJECT_BASIC_ACCOUNTING_INFORMATION,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SET_QUOTA, PROCESS_TERMINATE};

    use crate::error::{CoreError, CoreResult};

    /// RAII wrapper around a Windows Job Object configured with `KILL_ON_JOB_CLOSE`.
    /// Assigning the spawned browser root process ensures all child processes
    /// (content, GPU, socket) are terminated cleanly on `terminate()` or drop.
    pub struct JobObject {
        handle: HANDLE,
    }

    unsafe impl Send for JobObject {}
    unsafe impl Sync for JobObject {}

    impl JobObject {
        pub fn new() -> CoreResult<Self> {
            unsafe {
                let handle = CreateJobObjectW(null(), null());
                if handle.is_null() {
                    return Err(CoreError::JobObject("CreateJobObjectW returned null".into()));
                }

                let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;

                let ok = SetInformationJobObject(
                    handle,
                    JobObjectExtendedLimitInformation,
                    (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                    size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                );
                if ok == 0 {
                    CloseHandle(handle);
                    return Err(CoreError::JobObject("SetInformationJobObject failed".into()));
                }

                Ok(Self { handle })
            }
        }

        pub fn assign_pid(&self, pid: u32) -> CoreResult<()> {
            unsafe {
                let proc_handle = OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, 0, pid);
                if proc_handle.is_null() {
                    return Err(CoreError::JobObject(format!("OpenProcess({pid}) failed")));
                }
                let ok = AssignProcessToJobObject(self.handle, proc_handle);
                CloseHandle(proc_handle);
                if ok == 0 {
                    return Err(CoreError::JobObject(format!(
                        "AssignProcessToJobObject({pid}) failed"
                    )));
                }
                Ok(())
            }
        }

        pub fn terminate(&self, exit_code: u32) -> CoreResult<()> {
            unsafe {
                let ok = TerminateJobObject(self.handle, exit_code);
                if ok == 0 {
                    return Err(CoreError::JobObject("TerminateJobObject failed".into()));
                }
                Ok(())
            }
        }

        /// Returns the number of live processes currently assigned to this Job Object.
        /// Crucial on Windows because Firefox/Camoufox's launcher stub may exit with code 0
        /// immediately after spawning the real browser child process inside the same Job.
        pub fn active_processes(&self) -> CoreResult<u32> {
            unsafe {
                let mut info: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = std::mem::zeroed();
                let mut ret_len: u32 = 0;
                let ok = QueryInformationJobObject(
                    self.handle,
                    JobObjectBasicAccountingInformation,
                    (&mut info as *mut JOBOBJECT_BASIC_ACCOUNTING_INFORMATION).cast(),
                    size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32,
                    &mut ret_len,
                );
                if ok == 0 {
                    return Err(CoreError::JobObject("QueryInformationJobObject failed".into()));
                }
                Ok(info.ActiveProcesses)
            }
        }
    }

    impl Drop for JobObject {
        fn drop(&mut self) {
            unsafe {
                if !self.handle.is_null() {
                    CloseHandle(self.handle);
                }
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use crate::error::CoreResult;

    pub struct JobObject;

    impl JobObject {
        pub fn new() -> CoreResult<Self> {
            Ok(Self)
        }
        pub fn assign_pid(&self, _pid: u32) -> CoreResult<()> {
            Ok(())
        }
        pub fn terminate(&self, _exit_code: u32) -> CoreResult<()> {
            Ok(())
        }
        pub fn active_processes(&self) -> CoreResult<u32> {
            Ok(0)
        }
    }
}

pub use imp::JobObject;
