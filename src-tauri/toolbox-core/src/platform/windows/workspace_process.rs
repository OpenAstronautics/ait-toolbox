use super::{FileIdentity, directory_identity};
use crate::Error;
use std::{
    ffi::OsString,
    fs::File,
    mem::{size_of, size_of_val},
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::Path,
    ptr::{null, null_mut},
    sync::Mutex,
    time::Instant,
};
use windows_sys::Win32::{
    Foundation::{DUPLICATE_SAME_ACCESS, DuplicateHandle, HANDLE},
    System::Threading::{
        CREATE_NO_WINDOW, CREATE_UNICODE_ENVIRONMENT, CreateProcessW,
        DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT, GetCurrentProcess,
        InitializeProcThreadAttributeList, LPPROC_THREAD_ATTRIBUTE_LIST,
        PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROCESS_INFORMATION, STARTUPINFOEXW,
        UpdateProcThreadAttribute,
    },
};

#[path = "scoped_environment.rs"]
mod scoped_environment;
use scoped_environment::ScopedEnvironment;

// Serialize both Toolbox process-creation routes across the lifetime of the
// short-lived inheritable duplicate. Review other same-process spawn sites
// before admitting a real consumer.
pub(super) static TOOLBOX_PROCESS_CREATION: Mutex<()> = Mutex::new(());

pub(super) struct ScopedChild {
    pub(super) pid: u32,
    pub(super) _process: OwnedHandle,
}

/// The selected object and identity come from the same approved directory
/// lease. No public path or caller-supplied handle reaches this function.
pub(super) fn spawn(
    image: &Path,
    cwd: &Path,
    directory: &File,
    expected: &FileIdentity,
    deadline: Instant,
) -> Result<ScopedChild, Error> {
    if Instant::now() >= deadline {
        return Err(Error::WorkspaceExpired);
    }
    if directory_identity(directory)? != *expected {
        return Err(Error::WorkspaceChanged);
    }

    let _creation = TOOLBOX_PROCESS_CREATION
        .lock()
        .map_err(|_| Error::LaunchUnavailable)?;
    // The same private snapshot is checked and handed to the child. Parent
    // environment changes after this point cannot change the child block.
    let environment = ScopedEnvironment::capture()?;
    let shared = duplicate_directory(directory)?;
    if directory_identity(&shared)? != *expected {
        return Err(Error::WorkspaceChanged);
    }
    let allowed = [shared.as_raw_handle()];
    let mut attributes = AttributeList::for_handle(&allowed)?;
    let mut startup = STARTUPINFOEXW::default();
    startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    startup.lpAttributeList = attributes.pointer();

    let executable = terminated_path(image)?;
    let current_directory = terminated_path(cwd)?;
    let mut command = workspace_command(image, &shared, expected)?;
    let mut process = PROCESS_INFORMATION::default();
    if Instant::now() >= deadline {
        return Err(Error::WorkspaceExpired);
    }
    // The absolute application, mutable argv and cwd have terminating NULs.
    // The list contains precisely the held inheritable directory duplicate.
    let created = unsafe {
        CreateProcessW(
            executable.as_ptr(),
            command.as_mut_ptr(),
            null(),
            null(),
            1,
            EXTENDED_STARTUPINFO_PRESENT | CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT,
            environment.as_ptr(),
            current_directory.as_ptr(),
            &startup.StartupInfo,
            &mut process,
        )
    };
    if created == 0 {
        return Err(Error::LaunchUnavailable);
    }
    // Success transfers one process and one thread handle to this caller.
    let process_handle = unsafe { OwnedHandle::from_raw_handle(process.hProcess) };
    let _main_thread = unsafe { OwnedHandle::from_raw_handle(process.hThread) };
    Ok(ScopedChild {
        pid: process.dwProcessId,
        _process: process_handle,
    })
}

fn duplicate_directory(directory: &File) -> Result<File, Error> {
    let mut shared: HANDLE = null_mut();
    // Both process handles refer to this process. No access rights are added.
    let success = unsafe {
        let current = GetCurrentProcess();
        DuplicateHandle(
            current,
            directory.as_raw_handle(),
            current,
            &mut shared,
            0,
            1,
            DUPLICATE_SAME_ACCESS,
        )
    };
    if success == 0 {
        return Err(Error::LaunchUnavailable);
    }
    // A successful duplicate returns one owned handle.
    Ok(unsafe { File::from_raw_handle(shared) })
}

pub(super) fn terminated_path(path: &Path) -> Result<Vec<u16>, Error> {
    let mut encoded: Vec<_> = path.as_os_str().encode_wide().collect();
    if encoded.contains(&0) {
        return Err(Error::InvalidLocalPath);
    }
    encoded.push(0);
    Ok(encoded)
}

fn workspace_command(
    image: &Path,
    directory: &File,
    identity: &FileIdentity,
) -> Result<Vec<u16>, Error> {
    use std::fmt::Write;

    if image
        .as_os_str()
        .encode_wide()
        .any(|unit| unit == u16::from(b'"'))
    {
        return Err(Error::InvalidLocalPath);
    }
    let mut suffix = format!(
        "\" --toolbox-workspace-v1 {:x} {:016x}",
        directory.as_raw_handle() as usize,
        identity.volume
    );
    for byte in identity.file_id {
        write!(suffix, "{byte:02x}").expect("writing to a String cannot fail");
    }
    let mut command = OsString::from("\"");
    command.push(image.as_os_str());
    command.push(suffix);
    let command = terminated_path(Path::new(&command))?;
    if command.len() > 32_767 {
        return Err(Error::LaunchUnavailable);
    }
    Ok(command)
}

struct AttributeList<'a> {
    storage: Vec<usize>,
    _allowed: &'a [HANDLE; 1],
}

impl<'a> AttributeList<'a> {
    fn for_handle(allowed: &'a [HANDLE; 1]) -> Result<Self, Error> {
        let mut bytes = 0;
        // The documented sizing call passes a null list and reports its size.
        unsafe { InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut bytes) };
        if bytes == 0 {
            return Err(Error::LaunchUnavailable);
        }
        let mut storage = vec![0usize; bytes.div_ceil(size_of::<usize>())];
        // The backing allocation has pointer alignment and the required size.
        if unsafe {
            InitializeProcThreadAttributeList(storage.as_mut_ptr().cast(), 1, 0, &mut bytes)
        } == 0
        {
            return Err(Error::LaunchUnavailable);
        }
        let mut list = Self {
            storage,
            _allowed: allowed,
        };
        // Win32 may retain the array pointer until deletion. The borrow keeps
        // the array live and its slot stable for that lifetime.
        if unsafe {
            UpdateProcThreadAttribute(
                list.pointer(),
                0,
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                allowed.as_ptr().cast(),
                size_of_val(allowed),
                null_mut(),
                null_mut(),
            )
        } == 0
        {
            return Err(Error::LaunchUnavailable);
        }
        Ok(list)
    }

    fn pointer(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        self.storage.as_mut_ptr().cast()
    }
}

impl Drop for AttributeList<'_> {
    fn drop(&mut self) {
        // This type is constructed only after successful initialization.
        unsafe { DeleteProcThreadAttributeList(self.pointer()) };
    }
}
