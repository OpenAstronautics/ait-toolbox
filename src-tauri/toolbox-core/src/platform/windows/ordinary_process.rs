use super::workspace_process::terminated_path;
use crate::Error;
use std::{
    io,
    mem::size_of,
    os::windows::{
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::ExitStatusExt,
    },
    path::Path,
    process::ExitStatus,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{ERROR_INSUFFICIENT_BUFFER, WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::Threading::{
        CREATE_SUSPENDED, CreateProcessW, GetExitCodeProcess, PROCESS_INFORMATION,
        PROCESS_NAME_NATIVE, QueryFullProcessImageNameW, ResumeThread, STARTUPINFOW,
        TerminateProcess, WaitForSingleObject,
    },
};

/// The exact Windows child that Toolbox started. Dropping it releases observation.
pub struct ObservedChild {
    process: OwnedHandle,
    id: u32,
}

impl ObservedChild {
    pub fn id(&self) -> u32 {
        self.id
    }

    pub fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        // The handle stays owned and this wait does not block the workbench.
        match unsafe { WaitForSingleObject(self.process.as_raw_handle(), 0) } {
            WAIT_OBJECT_0 => {
                let mut status = 0;
                if unsafe { GetExitCodeProcess(self.process.as_raw_handle(), &mut status) } == 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(Some(ExitStatus::from_raw(status)))
            }
            WAIT_TIMEOUT => Ok(None),
            _ => Err(io::Error::last_os_error()),
        }
    }
}

pub(super) struct PendingChild {
    child: Option<ObservedChild>,
    thread: OwnedHandle,
}

impl PendingChild {
    pub(super) fn create(image: &Path, directory: &Path) -> io::Result<Self> {
        let invalid_path = |_| io::Error::new(io::ErrorKind::InvalidInput, "invalid launch path");
        let image = terminated_path(image).map_err(invalid_path)?;
        let directory = terminated_path(directory).map_err(invalid_path)?;
        let startup = STARTUPINFOW {
            cb: size_of::<STARTUPINFOW>() as u32,
            ..Default::default()
        };
        let mut process = PROCESS_INFORMATION::default();
        // The approved absolute application is passed explicitly. A null command
        // line supplies its name as argv[0], with no Toolbox-supplied arguments.
        let created = unsafe {
            CreateProcessW(
                image.as_ptr(),
                null_mut(),
                null(),
                null(),
                0,
                CREATE_SUSPENDED,
                null(),
                directory.as_ptr(),
                &startup,
                &mut process,
            )
        };
        if created == 0 {
            return Err(io::Error::last_os_error());
        }
        // CreateProcessW initializes one owned process and one owned thread on success.
        Ok(Self {
            child: Some(ObservedChild {
                process: unsafe { OwnedHandle::from_raw_handle(process.hProcess) },
                id: process.dwProcessId,
            }),
            thread: unsafe { OwnedHandle::from_raw_handle(process.hThread) },
        })
    }

    pub(super) fn start(mut self, expected_native_image: &str) -> Result<ObservedChild, Error> {
        let child = self.child.as_ref().expect("suspended child");
        let mut image = vec![0u16; 512];
        loop {
            let mut length = image.len() as u32;
            // This asks the process object for its image, independent of the
            // Win32 path that CreateProcessW used to find it.
            let found = unsafe {
                QueryFullProcessImageNameW(
                    child.process.as_raw_handle(),
                    PROCESS_NAME_NATIVE,
                    image.as_mut_ptr(),
                    &mut length,
                )
            };
            if found != 0 {
                let actual = image
                    .get(..length as usize)
                    .ok_or(Error::LaunchUnavailable)?;
                if !expected_native_image
                    .encode_utf16()
                    .eq(actual.iter().copied())
                {
                    return Err(Error::ChangedExecutable);
                }
                break;
            }
            if io::Error::last_os_error().raw_os_error() != Some(ERROR_INSUFFICIENT_BUFFER as i32)
                || image.len() >= 32_768
            {
                return Err(Error::LaunchUnavailable);
            }
            image.resize(image.len() * 2, 0);
        }
        // A newly created suspended thread has a suspend count of one.
        if unsafe { ResumeThread(self.thread.as_raw_handle()) } != 1 {
            return Err(Error::LaunchUnavailable);
        }
        Ok(self.child.take().expect("resumed child"))
    }
}

impl Drop for PendingChild {
    fn drop(&mut self) {
        if let Some(child) = &self.child {
            // Only the process just created here can be reclaimed on failure.
            // An ObservedChild returned to the host is never terminated here.
            unsafe {
                TerminateProcess(child.process.as_raw_handle(), 1);
                WaitForSingleObject(child.process.as_raw_handle(), 2_000);
            }
        }
    }
}
