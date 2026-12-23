mod explorer;
mod ordinary_process;
mod workspace_process;

pub use ordinary_process::ObservedChild;

use super::super::Error;
use super::FileIdentity;
use crate::ExplorerHandoff;
use ordinary_process::PendingChild;
use std::{
    ffi::{OsStr, OsString},
    fs::File,
    io,
    mem::{size_of, size_of_val},
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::{AsRawHandle, FromRawHandle},
    },
    path::{Path, PathBuf},
    process::Command,
    ptr::{self, null, null_mut},
};
use windows_sys::{
    Wdk::{
        Foundation::OBJECT_ATTRIBUTES,
        Storage::FileSystem::{
            FILE_CREATE, FILE_DIRECTORY_FILE, FILE_OPEN, FILE_OPEN_IF, FILE_OPEN_REPARSE_POINT,
            FILE_SYNCHRONOUS_IO_NONALERT, FileFsDeviceInformation, FileRenameInformation,
            NtCreateFile, NtQueryVolumeInformationFile, NtSetInformationFile,
        },
        System::SystemServices::{
            FILE_FS_DEVICE_INFORMATION, FILE_REMOTE_DEVICE, FILE_REMOVABLE_MEDIA,
        },
    },
    Win32::{
        Foundation::{
            ERROR_INVALID_PARAMETER, HANDLE, OBJ_CASE_INSENSITIVE, OBJ_DONT_REPARSE,
            RtlNtStatusToDosError, UNICODE_STRING,
        },
        Storage::FileSystem::{
            DELETE, FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_REPARSE_POINT, FILE_DISPOSITION_INFO,
            FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_WRITE,
            FILE_ID_INFO, FILE_LIST_DIRECTORY, FILE_NAME_NORMALIZED, FILE_READ_ATTRIBUTES,
            FILE_READ_DATA, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_TRAVERSE, FILE_WRITE_DATA,
            FileDispositionInfo, FileIdInfo, GetFileInformationByHandleEx,
            GetFinalPathNameByHandleW, QueryDosDeviceW, SYNCHRONIZE, SetFileInformationByHandle,
            VOLUME_NAME_DOS, VOLUME_NAME_GUID, VOLUME_NAME_NONE, VOLUME_NAME_NT,
        },
        System::IO::IO_STATUS_BLOCK,
    },
};

const MAX_NAME_UNITS: usize = 255;
const DIRECTORY_ACCESS: u32 = FILE_READ_ATTRIBUTES | FILE_LIST_DIRECTORY | FILE_TRAVERSE;
const DIRECTORY_SHARE: u32 = FILE_SHARE_READ | FILE_SHARE_WRITE;

pub(crate) struct StoragePath {
    directory: PinnedDirectory,
    name: OsString,
}

impl StoragePath {
    pub(crate) fn name(&self) -> &OsStr {
        &self.name
    }

    pub(crate) fn verify_existing(&self, name: &OsStr) -> io::Result<()> {
        match self
            .directory
            .regular(name, FILE_READ_ATTRIBUTES, DIRECTORY_SHARE, FILE_OPEN)
        {
            Ok(_) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }

    pub(crate) fn lock_file(&self, name: &OsStr) -> io::Result<File> {
        self.directory.regular(
            name,
            FILE_READ_DATA | FILE_READ_ATTRIBUTES | FILE_WRITE_DATA,
            DIRECTORY_SHARE,
            FILE_OPEN_IF,
        )
    }

    pub(crate) fn read_file(&self, name: &OsStr) -> io::Result<File> {
        self.directory.read_file(name)
    }

    pub(crate) fn create_scratch(&self, name: &OsStr) -> io::Result<File> {
        self.directory.regular(
            name,
            FILE_GENERIC_WRITE | FILE_READ_ATTRIBUTES | DELETE,
            0,
            FILE_CREATE,
        )
    }

    pub(crate) fn commit_scratch(
        &self,
        file: &File,
        _source: &OsStr,
        destination: &OsStr,
    ) -> io::Result<()> {
        rename_relative(file, self.directory.leaf(), &checked_units(destination)?)
    }

    pub(crate) fn discard_scratch(&self, file: &File, _source: &OsStr) {
        let information = FILE_DISPOSITION_INFO { DeleteFile: true };
        // Discard the still-owned scratch object by handle.
        unsafe {
            SetFileInformationByHandle(
                file.as_raw_handle(),
                FileDispositionInfo,
                ptr::from_ref(&information).cast(),
                size_of::<FILE_DISPOSITION_INFO>() as u32,
            );
        }
    }
}

pub(crate) struct LocalDirectory {
    directory: PinnedDirectory,
    stable_path: PathBuf,
}

impl LocalDirectory {
    pub(crate) fn stable_path(&self) -> &Path {
        &self.stable_path
    }

    pub(crate) fn verified_dos_path(&self) -> Result<PathBuf, Error> {
        let path = PathBuf::from(dos_name(self.directory.leaf(), true)?.normalized);
        if local_directory(&path)?.stable_path() != self.stable_path() {
            return Err(Error::WorkspaceChanged);
        }
        Ok(path)
    }

    pub(crate) fn identity(&self) -> Result<FileIdentity, Error> {
        directory_identity(self.directory.leaf())
    }

    pub(crate) fn open_readonly(&self, name: &OsStr) -> Result<File, Error> {
        self.directory.read_file(name).map_err(executable_io)
    }
}

pub(crate) struct GuardedFile {
    pub(crate) file: File,
    pub(crate) local_name: String,
    pub(crate) identity: FileIdentity,
    pub(crate) stable_path: PathBuf,
    _directory: PinnedDirectory,
}

impl GuardedFile {
    pub(crate) fn reveal(&self) -> Result<ExplorerHandoff, Error> {
        std::thread::scope(|scope| {
            std::thread::Builder::new()
                .name("ait-toolbox-explorer".into())
                .spawn_scoped(scope, || {
                    let _creation = workspace_process::TOOLBOX_PROCESS_CREATION
                        .lock()
                        .map_err(|_| Error::ExplorerUnavailable)?;
                    explorer::run(self)
                })
                .map_err(|_| Error::ExplorerUnavailable)?
                .join()
                .map_err(|_| Error::ExplorerUnavailable)?
        })
    }

    fn reopen_same_image(&self, path: &Path) -> Result<Self, Error> {
        let reopened = open_image(path)?;
        if reopened.identity != self.identity || reopened.stable_path != self.stable_path {
            return Err(Error::ChangedExecutable);
        }
        Ok(reopened)
    }

    fn verified_launch_command(&self) -> Result<Command, Error> {
        // Use the true object-manager root so CreateProcess does not resolve a
        // per-session drive letter after the file and directory checks.
        let image = verified_globalroot_path(self._directory.root(), &self.file, false)?;
        let cwd = self._directory.verified_globalroot_path()?;
        if image.parent() != Some(cwd.as_path()) {
            return Err(Error::ChangedExecutable);
        }

        let mut command = Command::new(image);
        command.current_dir(cwd);
        Ok(command)
    }

    pub(crate) fn start(&self) -> Result<ObservedChild, Error> {
        let command = self.verified_launch_command()?;
        let image = Path::new(command.get_program());
        let directory = command.get_current_dir().ok_or(Error::LaunchUnavailable)?;
        let expected = file_name(&self.file, VOLUME_NAME_NT)?;
        let _creation = workspace_process::TOOLBOX_PROCESS_CREATION
            .lock()
            .map_err(|_| Error::LaunchUnavailable)?;
        let child = match PendingChild::create(image, directory) {
            Ok(child) => child,
            Err(error) if error.raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32) => {
                // Some applications require a drive-qualified executable name.
                // Keep the pinned cwd and check the mapped image before it runs.
                let visible_path = Path::new(&self.local_name);
                let _same_image = self.reopen_same_image(visible_path)?;
                PendingChild::create(visible_path, directory)
                    .map_err(|_| Error::LaunchUnavailable)?
            }
            Err(_) => return Err(Error::LaunchUnavailable),
        };
        child.start(&expected)
    }

    pub(crate) fn start_scoped(
        &self,
        directory: &LocalDirectory,
        identity: &FileIdentity,
        deadline: std::time::Instant,
    ) -> Result<u32, Error> {
        self.start_workspace_process(directory, identity, deadline)
            .map(|child| child.pid)
    }

    fn start_workspace_process(
        &self,
        directory: &LocalDirectory,
        identity: &FileIdentity,
        deadline: std::time::Instant,
    ) -> Result<workspace_process::ScopedChild, Error> {
        let command = self.verified_launch_command()?;
        workspace_process::spawn(
            Path::new(command.get_program()),
            command.get_current_dir().ok_or(Error::LaunchUnavailable)?,
            directory.directory.leaf(),
            identity,
            deadline,
        )
    }
}

struct LocalPath {
    normalized: String,
    drive: u8,
    parts: Vec<String>,
}

fn parse_local(path: &Path, directory: bool) -> Result<LocalPath, Error> {
    let source = path.to_str().ok_or(Error::InvalidLocalPath)?;
    let mut normalized = source
        .strip_prefix(r"\\?\")
        .unwrap_or(source)
        .replace('/', r"\");
    if directory && normalized.len() > 3 && normalized.ends_with('\\') {
        normalized.pop();
    }
    let bytes = normalized.as_bytes();
    if bytes.len() < 3
        || !bytes[0].is_ascii_alphabetic()
        || bytes[1..3] != *br":\"
        || normalized.encode_utf16().count() > 32_760
    {
        return Err(Error::InvalidLocalPath);
    }
    let drive = bytes[0].to_ascii_uppercase();
    let remainder = &normalized[3..];
    let parts = if directory && remainder.is_empty() {
        Vec::new()
    } else {
        remainder.split('\\').map(str::to_owned).collect::<Vec<_>>()
    };
    if parts.iter().any(|part| invalid_name(part)) {
        return Err(Error::InvalidLocalPath);
    }
    Ok(LocalPath {
        normalized,
        drive,
        parts,
    })
}

fn invalid_name(part: &str) -> bool {
    if part.is_empty()
        || part.encode_utf16().count() > MAX_NAME_UNITS
        || part.ends_with(['.', ' '])
        || part.chars().any(|character| {
            character.is_control()
                || matches!(
                    character,
                    '\\' | '/' | '<' | '>' | ':' | '"' | '|' | '?' | '*'
                )
        })
    {
        return true;
    }
    let stem = part
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || ["COM", "LPT"].iter().any(|prefix| {
        stem.strip_prefix(prefix).is_some_and(|suffix| {
            matches!(
                suffix,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    })
}

fn checked_units(name: &OsStr) -> io::Result<Vec<u16>> {
    let name = name.to_str().ok_or(io::ErrorKind::InvalidInput)?;
    if invalid_name(name) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(name.encode_utf16().collect())
}

enum DirectoryScope {
    Existing,
    CreateLeaf,
    CatalogAncestors,
    ExecutableAncestors,
}

struct PinnedDirectory {
    chain: Vec<File>,
}

impl PinnedDirectory {
    fn root(&self) -> &File {
        self.chain.first().expect("pinned volume root")
    }

    fn verified_globalroot_path(&self) -> Result<PathBuf, Error> {
        verified_globalroot_path(self.root(), self.leaf(), true)
    }

    fn leaf(&self) -> &File {
        self.chain.last().expect("pinned volume root")
    }

    fn regular(&self, name: &OsStr, access: u32, share: u32, disposition: u32) -> io::Result<File> {
        let handle = open_native(
            Some(self.leaf()),
            &checked_units(name)?,
            access,
            share,
            disposition,
            0,
        )?;
        let metadata = handle.metadata()?;
        if !metadata.is_file() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        Ok(handle)
    }

    fn read_file(&self, name: &OsStr) -> io::Result<File> {
        self.regular(
            name,
            FILE_READ_DATA | FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ,
            FILE_OPEN,
        )
    }
}

impl LocalPath {
    fn pin_directories(&self, scope: DirectoryScope) -> Result<PinnedDirectory, Error> {
        let parts = match scope {
            DirectoryScope::CatalogAncestors | DirectoryScope::ExecutableAncestors => {
                self.parts.split_last().ok_or(Error::InvalidLocalPath)?.1
            }
            DirectoryScope::Existing | DirectoryScope::CreateLeaf => &self.parts,
        };
        let root_name = approved_root(self.drive)?;
        let root = directory(None, &root_name, false)?;
        validate_volume(&root, matches!(scope, DirectoryScope::ExecutableAncestors))?;

        let mut chain = Vec::with_capacity(parts.len() + 1);
        chain.push(root);
        for (index, part) in parts.iter().enumerate() {
            let parent = chain.last().ok_or(Error::InvalidLocalPath)?;
            let create_leaf =
                matches!(scope, DirectoryScope::CreateLeaf) && index + 1 == parts.len();
            let units = checked_units(OsStr::new(part)).map_err(executable_io)?;
            let child = directory(Some(parent), &units, create_leaf)?;
            chain.push(child);
        }
        Ok(PinnedDirectory { chain })
    }
}

fn approved_root(drive: u8) -> Result<Vec<u16>, Error> {
    let device = [u16::from(drive), u16::from(b':'), 0];
    let mut targets = [0u16; 2048];
    // The DOS lookup returns a name. Subsequent opens use the returned native
    // volume name or a verified parent handle, independent of the DOS letter.
    let result =
        unsafe { QueryDosDeviceW(device.as_ptr(), targets.as_mut_ptr(), targets.len() as u32) };
    if result == 0 {
        return Err(executable_io(io::Error::last_os_error()));
    }
    let mapped = targets
        .get(..result as usize)
        .ok_or(Error::InvalidLocalPath)?;
    let first = mapped
        .split(|unit| *unit == 0)
        .next()
        .ok_or(Error::InvalidLocalPath)?;
    let target = String::from_utf16(first).map_err(|_| Error::InvalidLocalPath)?;
    if !is_direct_volume(&target) {
        return Err(Error::InvalidLocalPath);
    }
    Ok(target.encode_utf16().chain([u16::from(b'\\')]).collect())
}

fn is_direct_volume(target: &str) -> bool {
    target
        .to_ascii_lowercase()
        .strip_prefix(r"\device\harddiskvolume")
        .is_some_and(|suffix| {
            !suffix.is_empty() && suffix.bytes().all(|byte| byte.is_ascii_digit())
        })
}

fn validate_volume(root: &File, removable: bool) -> Result<(), Error> {
    let mut information = FILE_FS_DEVICE_INFORMATION::default();
    let mut status = IO_STATUS_BLOCK::default();
    // The device classification is obtained from the already-opened physical root.
    let result = unsafe {
        NtQueryVolumeInformationFile(
            root.as_raw_handle(),
            &mut status,
            ptr::from_mut(&mut information).cast(),
            size_of::<FILE_FS_DEVICE_INFORMATION>() as u32,
            FileFsDeviceInformation,
        )
    };
    if result < 0 {
        return Err(executable_io(nt_error(result)));
    }
    if information.Characteristics & FILE_REMOTE_DEVICE != 0
        || (!removable && information.Characteristics & FILE_REMOVABLE_MEDIA != 0)
    {
        return Err(Error::InvalidLocalPath);
    }
    Ok(())
}

fn directory(parent: Option<&File>, name: &[u16], create: bool) -> Result<File, Error> {
    let existing = || {
        open_native(
            parent,
            name,
            DIRECTORY_ACCESS,
            DIRECTORY_SHARE,
            FILE_OPEN,
            0,
        )
    };
    let file = match existing() {
        Err(error) if create && error.kind() == io::ErrorKind::NotFound => {
            match open_native(
                parent,
                name,
                DIRECTORY_ACCESS,
                DIRECTORY_SHARE,
                FILE_CREATE,
                FILE_DIRECTORY_FILE,
            ) {
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => existing(),
                result => result,
            }
        }
        result => result,
    }
    .map_err(executable_io)?;
    let status = file.metadata().map_err(executable_io)?;
    if !status.is_dir() || status.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(Error::InvalidLocalPath);
    }
    Ok(file)
}

fn open_native(
    parent: Option<&File>,
    name: &[u16],
    access: u32,
    share: u32,
    disposition: u32,
    options: u32,
) -> io::Result<File> {
    let byte_count = u16::try_from(size_of_val(name)).map_err(|_| io::ErrorKind::InvalidInput)?;
    let name = UNICODE_STRING {
        Length: byte_count,
        MaximumLength: byte_count,
        Buffer: name.as_ptr().cast_mut(),
    };
    let attributes = OBJECT_ATTRIBUTES {
        Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: parent.map_or(null_mut(), AsRawHandle::as_raw_handle),
        ObjectName: &name,
        Attributes: OBJ_CASE_INSENSITIVE
            | if parent.is_some() {
                OBJ_DONT_REPARSE
            } else {
                0
            },
        SecurityDescriptor: null(),
        SecurityQualityOfService: null(),
    };
    let mut io_status = IO_STATUS_BLOCK::default();
    let mut opened: HANDLE = null_mut();
    // The native root comes from a direct approved volume. Relative names are
    // single checked components, with no reparsing under the live parent.
    let status = unsafe {
        NtCreateFile(
            &mut opened,
            access | SYNCHRONIZE,
            &attributes,
            &mut io_status,
            null(),
            FILE_ATTRIBUTE_NORMAL,
            share,
            disposition,
            options | FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
            null(),
            0,
        )
    };
    if status < 0 {
        return Err(nt_error(status));
    }
    if opened.is_null() {
        return Err(io::Error::other("local open returned no file handle"));
    }
    // A successful NtCreateFile transfers exactly one owned Windows handle.
    Ok(unsafe { File::from_raw_handle(opened) })
}

fn nt_error(status: i32) -> io::Error {
    io::Error::from_raw_os_error(unsafe { RtlNtStatusToDosError(status) } as i32)
}

#[repr(C)]
struct RenameInfo {
    replace: u32,
    directory: HANDLE,
    name_length: u32,
    name: [u16; MAX_NAME_UNITS],
}

fn rename_relative(file: &File, parent: &File, name: &[u16]) -> io::Result<()> {
    let name_length = size_of_val(name) as u32;
    let mut info = RenameInfo {
        replace: 1,
        directory: parent.as_raw_handle(),
        name_length,
        name: [0; MAX_NAME_UNITS],
    };
    info.name[..name.len()].copy_from_slice(name);
    let mut io_status = IO_STATUS_BLOCK::default();
    // Commit the exclusive scratch handle to a checked name under the same
    // pinned parent, without reopening either path through a drive alias.
    let status = unsafe {
        NtSetInformationFile(
            file.as_raw_handle(),
            &mut io_status,
            ptr::from_ref(&info).cast(),
            size_of::<RenameInfo>() as u32,
            FileRenameInformation,
        )
    };
    if status < 0 {
        Err(nt_error(status))
    } else {
        Ok(())
    }
}

fn executable_io(error: io::Error) -> Error {
    match error.kind() {
        io::ErrorKind::NotFound => Error::MissingExecutable,
        io::ErrorKind::InvalidInput => Error::InvalidLocalPath,
        _ => Error::UnavailableExecutable,
    }
}

pub(crate) fn ensure_directory(path: &Path, allow_create: bool) -> Result<(), Error> {
    let local = parse_local(path, true)?;
    let scope = if allow_create {
        DirectoryScope::CreateLeaf
    } else {
        DirectoryScope::Existing
    };
    local.pin_directories(scope).map(drop)
}

pub(crate) fn local_directory(path: &Path) -> Result<LocalDirectory, Error> {
    let local = parse_local(path, true)?;
    let directory = local.pin_directories(DirectoryScope::Existing)?;
    let stable_path = stable_path(directory.leaf())?;
    Ok(LocalDirectory {
        directory,
        stable_path,
    })
}

pub(crate) fn pin_storage(path: PathBuf) -> Result<StoragePath, Error> {
    let local = parse_local(&path, false).map_err(|_| Error::CatalogUnavailable)?;
    let directory = local
        .pin_directories(DirectoryScope::CatalogAncestors)
        .map_err(|_| Error::CatalogUnavailable)?;
    let name = local.parts.last().ok_or(Error::CatalogUnavailable)?.into();
    Ok(StoragePath { directory, name })
}

pub(crate) fn open_image(path: &Path) -> Result<GuardedFile, Error> {
    let local = parse_local(path, false)?;
    let leaf = local.parts.last().ok_or(Error::InvalidLocalPath)?;
    if !Path::new(leaf)
        .extension()
        .and_then(OsStr::to_str)
        .is_some_and(|extension| extension.eq_ignore_ascii_case("exe"))
    {
        return Err(Error::InvalidExecutable);
    }
    let directory = local.pin_directories(DirectoryScope::ExecutableAncestors)?;
    let file = directory
        .read_file(OsStr::new(leaf))
        .map_err(executable_io)?;
    let relative = file_name(&file, VOLUME_NAME_NONE)?;
    let local_name = format!("{}:{relative}", char::from(local.drive));
    if !local_name.eq_ignore_ascii_case(&local.normalized) {
        return Err(Error::InvalidLocalPath);
    }
    let stable_path = stable_path(&file)?;

    let identity = file_identity(&file)?;
    Ok(GuardedFile {
        file,
        local_name,
        stable_path,
        identity,
        _directory: directory,
    })
}

fn directory_identity(directory: &File) -> Result<FileIdentity, Error> {
    let metadata = directory.metadata().map_err(|_| Error::WorkspaceChanged)?;
    if !metadata.is_dir() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(Error::WorkspaceChanged);
    }
    file_identity(directory).map_err(|_| Error::WorkspaceChanged)
}

fn file_identity(file: &File) -> Result<FileIdentity, Error> {
    let mut info = FILE_ID_INFO::default();
    // The checked file and correctly sized writable buffer remain owned.
    let success = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileIdInfo,
            ptr::from_mut(&mut info).cast(),
            size_of::<FILE_ID_INFO>() as u32,
        )
    };
    if success == 0 {
        return Err(Error::UnavailableExecutable);
    }
    Ok(FileIdentity {
        volume: info.VolumeSerialNumber,
        file_id: info.FileId.Identifier,
    })
}

fn globalroot_path(root: &str, name: &str, is_directory: bool) -> Result<PathBuf, Error> {
    let volume = root.strip_suffix('\\').unwrap_or(root);
    if !is_direct_volume(volume) {
        return Err(Error::InvalidLocalPath);
    }
    let relative = if is_directory && name == volume {
        ""
    } else {
        name.strip_prefix(volume)
            .and_then(|suffix| suffix.strip_prefix('\\'))
            .ok_or(Error::InvalidLocalPath)?
    };
    let valid_relative = if relative.is_empty() {
        is_directory
    } else {
        relative.split('\\').all(|part| !invalid_name(part))
    };
    if !valid_relative {
        return Err(Error::InvalidLocalPath);
    }
    let path = format!(r"\\?\GLOBALROOT{volume}\{relative}");
    if path.encode_utf16().count() > 32_760 {
        return Err(Error::InvalidLocalPath);
    }
    Ok(PathBuf::from(path))
}

fn verified_globalroot_path(
    volume_root: &File,
    pinned: &File,
    is_directory: bool,
) -> Result<PathBuf, Error> {
    let root = file_name(volume_root, VOLUME_NAME_NT)?;
    let name = file_name(pinned, VOLUME_NAME_NT)?;
    let path = globalroot_path(&root, &name, is_directory)?;
    let (access, share) = if is_directory {
        (DIRECTORY_ACCESS, DIRECTORY_SHARE)
    } else {
        (FILE_READ_DATA | FILE_READ_ATTRIBUTES, FILE_SHARE_READ)
    };
    let reopened = File::options()
        .access_mode(access)
        .share_mode(share)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(&path)
        .map_err(executable_io)?;
    let metadata = reopened.metadata().map_err(executable_io)?;
    let expected_type = if is_directory {
        metadata.is_dir()
    } else {
        metadata.is_file()
    };
    if !expected_type
        || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || file_identity(&reopened)? != file_identity(pinned)?
        || file_name(&reopened, VOLUME_NAME_NT)? != name
        || stable_path(&reopened)? != stable_path(pinned)?
    {
        return Err(Error::ChangedExecutable);
    }
    Ok(path)
}

fn dos_name(file: &File, directory: bool) -> Result<LocalPath, Error> {
    parse_local(Path::new(&file_name(file, VOLUME_NAME_DOS)?), directory)
}

fn file_name(file: &File, volume_format: u32) -> Result<String, Error> {
    let mut text = vec![0u16; 512];
    loop {
        // All names are queried from the existing file, never by DOS lookup.
        let length = unsafe {
            GetFinalPathNameByHandleW(
                file.as_raw_handle(),
                text.as_mut_ptr(),
                text.len() as u32,
                FILE_NAME_NORMALIZED | volume_format,
            )
        } as usize;
        if length == 0 {
            return Err(Error::UnavailableExecutable);
        }
        if length < text.len() {
            return String::from_utf16(&text[..length]).map_err(|_| Error::InvalidLocalPath);
        }
        if length > 32_767 {
            return Err(Error::InvalidLocalPath);
        }
        text.resize(length + 1, 0);
    }
}

fn stable_path(file: &File) -> Result<PathBuf, Error> {
    let value = file_name(file, VOLUME_NAME_GUID)?;
    let guid = value
        .strip_prefix(r"\\?\Volume{")
        .and_then(|rest| rest.split_once(r"}\"))
        .map(|(guid, _)| guid)
        .ok_or(Error::InvalidLocalPath)?;
    if guid.len() != 36
        || !guid.bytes().enumerate().all(|(index, byte)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        })
    {
        return Err(Error::InvalidLocalPath);
    }
    Ok(PathBuf::from(value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires the exact separately compiled owned A05 synthetic fixture"]
    fn drive_qualified_launch_checks_the_actual_image_before_the_thread_runs() {
        let bytes = crate::tests::read_owned_a05_launch_fixture();
        let root = tempfile::tempdir().unwrap();
        let approved = root.path().join("Approved fixture.exe");
        let other = root.path().join("Other fixture.exe");
        std::fs::write(&approved, &bytes).unwrap();
        std::fs::write(&other, bytes).unwrap();
        std::fs::write(
            root.path().join("a05-toolbox-fixture-scope.txt"),
            b"AIT-TOOLBOX-A05-OWNED",
        )
        .unwrap();

        let guarded = open_image(&approved).unwrap();
        let expected = file_name(&guarded.file, VOLUME_NAME_NT).unwrap();
        let command = guarded.verified_launch_command().unwrap();
        let cwd = command.get_current_dir().unwrap();
        let different = PendingChild::create(&other, cwd).unwrap();
        assert_eq!(
            different.start(&expected).err(),
            Some(Error::ChangedExecutable)
        );
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 3);

        let same = PendingChild::create(&approved, cwd).unwrap();
        let mut child = same.start(&expected).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
        let exit = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "owned fixture did not exit"
            );
            std::thread::sleep(std::time::Duration::from_millis(25));
        };
        assert_eq!(exit.code(), Some(0));
        let marker = root
            .path()
            .join(format!("a05-toolbox-launch-{}.txt", child.id()));
        assert!(marker.is_file());
    }

    #[test]
    fn launch_command_uses_true_root_names_for_the_pinned_image_and_parent() {
        let owned = tempfile::tempdir().unwrap();
        let picked = owned.path().join("工具 candidate.exe");
        std::fs::write(&picked, b"owned synthetic image").unwrap();
        let guarded = open_image(&picked).unwrap();

        let command = guarded.verified_launch_command().unwrap();
        let program = Path::new(command.get_program());
        let cwd = command.get_current_dir().unwrap();
        assert_eq!(program.extension(), Some(OsStr::new("exe")));
        assert_eq!(program.parent(), Some(cwd));
        assert!(program.is_absolute() && cwd.is_absolute());
        assert!(
            program
                .to_str()
                .unwrap()
                .starts_with(r"\\?\GLOBALROOT\Device\HarddiskVolume")
        );
        assert!(
            cwd.to_str()
                .unwrap()
                .starts_with(r"\\?\GLOBALROOT\Device\HarddiskVolume")
        );
        assert_eq!(command.get_args().count(), 0);
        assert_eq!(
            file_identity(&File::open(program).unwrap()).unwrap(),
            guarded.identity
        );

        let workspace = owned.path().join("确认 workspace");
        std::fs::create_dir(&workspace).unwrap();
        let scope = local_directory(&workspace).unwrap();
        assert_eq!(
            scope.identity().unwrap(),
            file_identity(scope.directory.leaf()).unwrap()
        );
    }

    #[test]
    fn globalroot_construction_rejects_another_volume_and_noncanonical_names() {
        const ROOT: &str = r"\Device\HarddiskVolume3\";
        assert_eq!(
            globalroot_path(ROOT, ROOT, true).unwrap(),
            Path::new(r"\\?\GLOBALROOT\Device\HarddiskVolume3\")
        );
        assert_eq!(
            globalroot_path(ROOT, r"\Device\HarddiskVolume3\Work\Tool.exe", false).unwrap(),
            Path::new(r"\\?\GLOBALROOT\Device\HarddiskVolume3\Work\Tool.exe")
        );
        for bad in [
            r"\Device\HarddiskVolume33\Tool.exe",
            r"\Device\HarddiskVolume4\Tool.exe",
            r"\Device\HarddiskVolume3\..\Tool.exe",
            r"\Device\HarddiskVolume3\\Tool.exe",
            r"\Device\HarddiskVolume3\Folder/Tool.exe",
            r"\Device\HarddiskVolume3\Tool.exe:Stream",
            r"\Device\HarddiskVolume3\Work\NUL.exe",
            r"\Device\HarddiskVolume3\Work\Tool.exe.",
            r"\\?\C:\Tool.exe",
            r"\Device\HarddiskVolume3\",
        ] {
            assert!(matches!(
                globalroot_path(ROOT, bad, false),
                Err(Error::InvalidLocalPath)
            ));
        }
        assert!(matches!(
            globalroot_path(
                r"\Device\OtherVolume3\",
                r"\Device\OtherVolume3\Tool.exe",
                false
            ),
            Err(Error::InvalidLocalPath)
        ));
    }

    #[test]
    #[ignore = "requires the exact separately compiled owned B04 marker fixture"]
    fn true_root_command_runs_the_pinned_marker() {
        use sha2::{Digest, Sha256};
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::{
            Foundation::WAIT_OBJECT_0,
            System::Threading::{
                CREATE_NO_WINDOW, PROCESS_NAME_NATIVE, QueryFullProcessImageNameW,
                WaitForSingleObject,
            },
        };

        const MARKER_SHA256: [u8; 32] = [
            0x8c, 0x0b, 0x52, 0x29, 0x90, 0x25, 0x51, 0x52, 0x79, 0xdb, 0xa9, 0x81, 0x39, 0x54,
            0x82, 0xc2, 0x13, 0xca, 0x8d, 0xa1, 0x50, 0x34, 0x40, 0x5c, 0x24, 0x28, 0x4a, 0x6a,
            0x2b, 0x4d, 0xd0, 0x41,
        ];
        let source = std::env::var_os("AIT_TOOLBOX_TEST_B04_MARKER")
            .expect("set the verified owned B04 marker fixture path");
        let bytes = std::fs::read(source).unwrap();
        let digest: [u8; 32] = Sha256::digest(&bytes).into();
        assert_eq!(digest, MARKER_SHA256);

        let owned = tempfile::tempdir().unwrap();
        let image = owned.path().join("marker only.exe");
        std::fs::write(&image, bytes).unwrap();
        std::fs::write(
            owned.path().join("cwd-nt-only-71d6.txt"),
            b"AIT-NT-CWD-71D6",
        )
        .unwrap();
        let pinned = open_image(&image).unwrap();
        let expected_image = file_name(&pinned.file, VOLUME_NAME_NT).unwrap();
        let mut command = pinned.verified_launch_command().unwrap();
        let mut child = command.creation_flags(CREATE_NO_WINDOW).spawn().unwrap();

        let mut observed_image = [0u16; 32_768];
        let mut length = observed_image.len() as u32;
        // The application handle belongs to the just-spawned pinned marker.
        let query = unsafe {
            QueryFullProcessImageNameW(
                child.as_raw_handle(),
                PROCESS_NAME_NATIVE,
                observed_image.as_mut_ptr(),
                &mut length,
            )
        };
        // The owned marker closes by itself. Terminate through the same handle on timeout.
        let wait = unsafe { WaitForSingleObject(child.as_raw_handle(), 5_000) };
        if wait != WAIT_OBJECT_0 {
            let _ = child.kill();
            let _ = child.wait();
            panic!("owned B04 marker failed to exit");
        }

        let exit = child.wait().unwrap();
        assert_ne!(query, 0);
        assert_eq!(
            String::from_utf16(&observed_image[..length as usize]).unwrap(),
            expected_image
        );
        assert_eq!(exit.code(), Some(79));
        println!(
            "owned marker pid={} native_image_match=true cwd_marker_match=true exit=79",
            child.id()
        );
    }

    #[test]
    fn launch_command_rejects_a_parent_handle_from_another_directory() {
        let owned = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let picked = owned.path().join("owned.exe");
        std::fs::write(&picked, b"owned synthetic image").unwrap();
        let mut guarded = open_image(&picked).unwrap();
        guarded._directory = local_directory(other.path()).unwrap().directory;

        assert!(matches!(
            guarded.verified_launch_command(),
            Err(Error::ChangedExecutable)
        ));
    }

    #[test]
    fn mismatched_workspace_identity_stops_before_process_creation() {
        let owned = tempfile::tempdir().unwrap();
        let selected = owned.path().join("selected");
        let other = owned.path().join("other");
        std::fs::create_dir(&selected).unwrap();
        std::fs::create_dir(&other).unwrap();
        let selected = local_directory(&selected).unwrap();
        let other_identity = local_directory(&other).unwrap().identity().unwrap();
        assert_ne!(selected.identity().unwrap(), other_identity);
        let image_path = owned.path().join("mismatch fixture.exe");
        std::fs::write(&image_path, b"owned non-runnable fixture").unwrap();
        let image = open_image(&image_path).unwrap();
        assert_eq!(
            image.start_scoped(
                &selected,
                &other_identity,
                std::time::Instant::now() + std::time::Duration::from_secs(10)
            ),
            Err(Error::WorkspaceChanged)
        );
        assert!(!other.join("accepted-proof.txt").exists());
        assert!(
            !owned
                .path()
                .join("selected")
                .join("accepted-proof.txt")
                .exists()
        );
    }

    #[test]
    #[ignore = "requires the exact separately compiled owned Toolbox V1 marker fixture"]
    fn scoped_producer_starts_typed_marker_using_only_approved_directory() {
        use sha2::{Digest, Sha256};
        use windows_sys::Win32::{
            Foundation::WAIT_OBJECT_0,
            System::Threading::{
                GetExitCodeProcess, PROCESS_NAME_NATIVE, QueryFullProcessImageNameW,
                TerminateProcess, WaitForSingleObject,
            },
        };
        const MARKER_SHA256: [u8; 32] = [
            0xf4, 0x30, 0x71, 0x15, 0xd8, 0xb7, 0x9f, 0xda, 0x01, 0x2a, 0x7a, 0xe0, 0x08, 0x21,
            0x5b, 0xf7, 0xeb, 0x2e, 0x00, 0x01, 0xe7, 0x56, 0x26, 0xb1, 0xed, 0xb6, 0x8b, 0x02,
            0x69, 0x18, 0x05, 0xa3,
        ];
        let source = std::env::var_os("AIT_TOOLBOX_TEST_WORKSPACE_HANDLE_MARKER")
            .expect("set the verified workspace-handle marker fixture path");
        let bytes = std::fs::read(source).unwrap();
        let digest: [u8; 32] = Sha256::digest(&bytes).into();
        assert_eq!(digest, MARKER_SHA256);

        let owned = tempfile::tempdir().unwrap();
        let approved = owned.path().join("approved workspace");
        let alternate = owned.path().join("alternate workspace");
        for folder in [&approved, &alternate] {
            std::fs::create_dir(folder).unwrap();
            std::fs::write(
                folder.join("owned-input.txt"),
                b"AIT-B04-SYNTHETIC-DIRECTORY-CAPABILITY",
            )
            .unwrap();
        }
        let image_path = owned.path().join("typed fixture.exe");
        std::fs::write(&image_path, bytes).unwrap();
        let image = open_image(&image_path).unwrap();
        let expected_image = file_name(&image.file, VOLUME_NAME_NT).unwrap();
        let directory = local_directory(&approved).unwrap();
        let child = image
            .start_workspace_process(
                &directory,
                &directory.identity().unwrap(),
                std::time::Instant::now() + std::time::Duration::from_secs(15),
            )
            .unwrap();
        let handle = child._process.as_raw_handle();
        let mut observed = [0u16; 32_768];
        let mut length = observed.len() as u32;
        // These queries and bounded cleanup apply only to the owned marker.
        let queried = unsafe {
            QueryFullProcessImageNameW(
                handle,
                PROCESS_NAME_NATIVE,
                observed.as_mut_ptr(),
                &mut length,
            )
        };
        if unsafe { WaitForSingleObject(handle, 8_000) } != WAIT_OBJECT_0 {
            unsafe {
                TerminateProcess(handle, 99);
                WaitForSingleObject(handle, 5_000);
            }
            panic!("owned scoped marker failed to exit");
        }
        let mut exit = 0;
        assert_ne!(unsafe { GetExitCodeProcess(handle, &mut exit) }, 0);
        assert_eq!(exit, 79);
        assert_ne!(queried, 0);
        assert_eq!(
            String::from_utf16(&observed[..length as usize]).unwrap(),
            expected_image
        );
        assert_eq!(
            std::fs::read(approved.join("accepted-proof.txt")).unwrap(),
            b"AIT-B04-APPROVED-HANDLE-PASS"
        );
        assert!(!alternate.join("accepted-proof.txt").exists());
        assert!(!owned.path().join("accepted-proof.txt").exists());
        println!(
            "owned scoped marker pid={} image_exact=true approved_relative_write_only=true exit=79",
            child.pid
        );
    }

    #[test]
    fn expired_workspace_cannot_reach_the_native_spawn() {
        let owned = tempfile::tempdir().unwrap();
        let scope = local_directory(owned.path()).unwrap();
        let picked = owned.path().join("expired-fixture.exe");
        std::fs::write(&picked, b"owned synthetic image").unwrap();
        let guarded = open_image(&picked).unwrap();
        assert!(matches!(
            guarded.start_scoped(
                &scope,
                &scope.identity().unwrap(),
                std::time::Instant::now()
            ),
            Err(Error::WorkspaceExpired)
        ));
    }

    #[test]
    fn accepts_root_and_normal_directories_but_rejects_unbound_aliases() {
        assert!(
            parse_local(Path::new(r"C:\"), true)
                .unwrap()
                .parts
                .is_empty()
        );
        assert_eq!(
            parse_local(Path::new(r"C:\AIT Toolbox\"), true)
                .unwrap()
                .normalized,
            r"C:\AIT Toolbox"
        );
        assert_eq!(
            parse_local(Path::new(r"\\?\C:\Apps\工具.exe"), false)
                .unwrap()
                .normalized,
            r"C:\Apps\工具.exe"
        );
        for invalid in [
            r"C:relative.exe",
            r"\Apps\program.exe",
            r"\\server\share\program.exe",
            r"\\?\UNC\server\share\program.exe",
            r"\\.\C:\Apps\program.exe",
            r"C:\Apps\..\program.exe",
            r"C:\Apps\.\program.exe",
            r"C:\Apps\program.exe:stream",
            r"C:\Apps\program.exe ",
            r"C:\Apps\NUL.exe",
            r"C:\Apps\COM¹.exe",
            r"C:\Apps\\program.exe",
        ] {
            assert!(parse_local(Path::new(invalid), false).is_err(), "{invalid}");
        }
        for invalid in [r"C:\", r"C:\AIT Toolbox\"] {
            assert!(parse_local(Path::new(invalid), false).is_err());
        }
    }

    #[test]
    fn only_direct_windows_volume_targets_are_accepted() {
        assert!(is_direct_volume(r"\Device\HarddiskVolume12"));
        for invalid in [
            r"\??\C:\local\alias",
            r"\Device\LanmanRedirector\;X:\server\share",
            r"\Device\Mup",
            r"\Device\HarddiskVolume5\folder",
            r"\Device\HarddiskVolume",
        ] {
            assert!(!is_direct_volume(invalid), "{invalid}");
        }
    }

    #[test]
    fn directory_leaf_names_are_single_components() {
        assert!(checked_units(OsStr::new("webview.dll")).is_ok());
        for invalid in [
            "",
            "..",
            ".\\file",
            "inner/file",
            "C:outside",
            "file:stream",
            "NUL.txt",
        ] {
            assert!(checked_units(OsStr::new(invalid)).is_err(), "{invalid}");
        }
    }
}
