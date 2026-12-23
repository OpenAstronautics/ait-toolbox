use super::{GuardedFile, dos_name};
use crate::{Error, ExplorerHandoff, ExplorerStatus};
use std::{
    ffi::OsString,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::PathBuf,
    ptr::null,
};
use windows_sys::Win32::{
    System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize},
    UI::Shell::{
        Common::ITEMIDLIST, ILCreateFromPathW, ILFree, SHGetPathFromIDListEx,
        SHOpenFolderAndSelectItems,
    },
};

struct Apartment;

impl Drop for Apartment {
    fn drop(&mut self) {
        // The owning STA thread has one successful CoInitializeEx call.
        unsafe { CoUninitialize() };
    }
}

struct ItemId(*mut ITEMIDLIST);

impl Drop for ItemId {
    fn drop(&mut self) {
        // ILCreateFromPathW allocated this absolute item ID list.
        unsafe { ILFree(self.0) };
    }
}

pub(super) fn run(original: &GuardedFile) -> Result<ExplorerHandoff, Error> {
    // Derive the DOS name from the still-held file handle. Re-open the same
    // named local file to detect a changed drive route before entering the shell.
    let path = PathBuf::from(dos_name(&original.file, false)?.normalized);
    let _pinned_dos = original.reopen_same_image(&path)?;
    let folder = path.parent().ok_or(Error::InvalidLocalPath)?;
    let mut report = ExplorerHandoff {
        executable: original.local_name.clone(),
        folder: folder.to_string_lossy().into_owned(),
        status: ExplorerStatus::ComUnavailable,
        hresult: None,
    };

    let com = unsafe { CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) };
    if com < 0 {
        report.hresult = Some(com as u32);
        return Ok(report);
    }
    let _apartment = Apartment;

    let command_path: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let raw = unsafe { ILCreateFromPathW(command_path.as_ptr()) };
    if raw.is_null() {
        report.status = ExplorerStatus::ItemUnavailable;
        return Ok(report);
    }
    let id = ItemId(raw);

    // The Shell must resolve its PIDL back to the same ordinary filesystem
    // object. Verify that identity and keep both names pinned during handoff.
    let mut converted = vec![0u16; 32_768];
    let resolved =
        unsafe { SHGetPathFromIDListEx(id.0, converted.as_mut_ptr(), converted.len() as u32, 0) };
    if resolved == 0 {
        report.status = ExplorerStatus::ItemUnavailable;
        return Ok(report);
    }
    let end = converted
        .iter()
        .position(|unit| *unit == 0)
        .ok_or(Error::InvalidLocalPath)?;
    let shell_path = PathBuf::from(OsString::from_wide(&converted[..end]));
    let _pinned_shell = original.reopen_same_image(&shell_path)?;
    let _recheck = original.reopen_same_image(&path)?;

    // The zero-item form opens the parent and selects the fully-qualified
    // item identified by the PIDL. No command string or executable is invoked.
    let result = unsafe { SHOpenFolderAndSelectItems(id.0, 0, null(), 0) };
    report.status = if result == 0 {
        ExplorerStatus::Opened
    } else {
        ExplorerStatus::ShellRejected
    };
    report.hresult = Some(result as u32);
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::super::open_image;
    use super::*;
    use std::path::Path;

    #[test]
    fn verifies_reopened_native_path_and_refuses_a_different_file() {
        let temp = tempfile::tempdir().unwrap();
        let selected = temp.path().join("工具.exe");
        let competitor = temp.path().join("other.exe");
        std::fs::write(&selected, b"owned fixture").unwrap();
        std::fs::write(&competitor, b"owned fixture").unwrap();
        let original = open_image(&selected).unwrap();
        let dos = dos_name(&original.file, false).unwrap();
        let recalled = original
            .reopen_same_image(Path::new(&dos.normalized))
            .unwrap();
        assert_eq!(recalled.identity, original.identity);
        assert!(matches!(
            original.reopen_same_image(&competitor),
            Err(Error::ChangedExecutable)
        ));
    }
}
