use ait_sdk_host::webview2::{Scope, Status, Version, preflight};
use serde_json::{Value, json};
use std::{
    env,
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};
use toolbox_core::Catalog;

const X64: u16 = 0x8664;
const ARM64: u16 = 0xaa64;
const X86: u16 = 0x014c;

fn architecture(machine: u16) -> &'static str {
    match machine {
        X64 => "x64",
        ARM64 => "arm64",
        X86 => "x86",
        _ => "unknown",
    }
}

fn pe_machine(file: &mut File) -> std::io::Result<u16> {
    let invalid = || std::io::Error::new(std::io::ErrorKind::InvalidData, "invalid PE header");

    let mut dos = [0u8; 64];
    file.read_exact(&mut dos)?;
    if &dos[..2] != b"MZ" {
        return Err(invalid());
    }
    let at = u32::from_le_bytes(dos[60..64].try_into().unwrap()) as u64;
    if !(64..=1_048_576).contains(&at) {
        return Err(invalid());
    }
    file.seek(SeekFrom::Start(at))?;
    let mut head = [0u8; 6];
    file.read_exact(&mut head)?;
    if &head[..4] != b"PE\0\0" {
        return Err(invalid());
    }
    Ok(u16::from_le_bytes([head[4], head[5]]))
}

#[cfg(windows)]
fn windows_environment() -> (u16, Option<PathBuf>) {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut core::ffi::c_void;
        fn IsWow64Process2(
            process: *mut core::ffi::c_void,
            process_machine: *mut u16,
            native_machine: *mut u16,
        ) -> i32;
        fn GetSystemDirectoryW(buffer: *mut u16, size: u32) -> u32;
    }
    use std::os::windows::ffi::OsStringExt;
    let (mut process, mut native) = (0u16, 0u16);
    let mut directory = [0u16; 1024];
    unsafe {
        if IsWow64Process2(GetCurrentProcess(), &mut process, &mut native) == 0 {
            native = 0;
        }
        let length = GetSystemDirectoryW(directory.as_mut_ptr(), directory.len() as u32) as usize;
        let folder = (length > 0 && length < directory.len())
            .then(|| PathBuf::from(std::ffi::OsString::from_wide(&directory[..length])));
        (native, folder)
    }
}

#[cfg(not(windows))]
fn windows_environment() -> (u16, Option<PathBuf>) {
    (0, None)
}

#[cfg(windows)]
fn file_version(path: &Path) -> Option<String> {
    use std::{os::windows::ffi::OsStrExt, ptr::null_mut};
    #[link(name = "version")]
    unsafe extern "system" {
        fn GetFileVersionInfoSizeW(file: *const u16, handle: *mut u32) -> u32;
        fn GetFileVersionInfoW(
            file: *const u16,
            handle: u32,
            length: u32,
            data: *mut core::ffi::c_void,
        ) -> i32;
        fn VerQueryValueW(
            data: *const core::ffi::c_void,
            sub: *const u16,
            value: *mut *mut core::ffi::c_void,
            length: *mut u32,
        ) -> i32;
    }
    let file: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut handle = 0;
    unsafe {
        let bytes = GetFileVersionInfoSizeW(file.as_ptr(), &mut handle);
        if !(52..=1_048_576).contains(&bytes) {
            return None;
        }
        let mut buffer = vec![0u8; bytes as usize];
        if GetFileVersionInfoW(file.as_ptr(), 0, bytes, buffer.as_mut_ptr().cast()) == 0 {
            return None;
        }
        let mut info = null_mut();
        let mut length = 0;
        let root = [u16::from(b'\\'), 0];
        if VerQueryValueW(
            buffer.as_ptr().cast(),
            root.as_ptr(),
            &mut info,
            &mut length,
        ) == 0
            || info.is_null()
            || length < 52
        {
            return None;
        }
        let offset = (info as usize).checked_sub(buffer.as_ptr() as usize)?;
        let fixed = buffer.get(offset..offset.checked_add(16)?)?;
        let word = |index| {
            u32::from_le_bytes(
                fixed[index..index + 4]
                    .try_into()
                    .expect("fixed version offset"),
            )
        };
        if word(0) != 0xfeef04bd {
            return None;
        }
        let (hi, lo) = (word(8), word(12));
        Some(format!(
            "{}.{}.{}.{}",
            hi >> 16,
            hi & 0xffff,
            lo >> 16,
            lo & 0xffff
        ))
    }
}

#[cfg(not(windows))]
fn file_version(_: &Path) -> Option<String> {
    None
}

#[cfg(windows)]
fn inspect_local_pe(path: &Path) -> Option<(u16, Option<String>)> {
    let parent = path.parent()?;
    let leaf = path.file_name()?;
    Catalog::with_local_directory(parent, |fixed| {
        let mut file = fixed.open_readonly(leaf).ok()?;
        let exact = fixed.stable_path().join(leaf);
        Some((pe_machine(&mut file).ok()?, file_version(&exact)))
    })
    .ok()
    .flatten()
}

#[cfg(not(windows))]
fn inspect_local_pe(_: &Path) -> Option<(u16, Option<String>)> {
    None
}

fn inspect_runtime(minimum: Option<Version>, native: u16) -> (u8, Value) {
    match preflight(minimum) {
        Status::Registered { version, scope } => {
            let names: &[&str] = match scope {
                Scope::Machine => &["ProgramFiles(x86)", "ProgramW6432", "ProgramFiles"],
                Scope::CurrentUser => &["LOCALAPPDATA"],
            };
            let candidates: Vec<_> = names
                .iter()
                .filter_map(env::var_os)
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
                .map(|path| {
                    path.join("Microsoft")
                        .join("EdgeWebView")
                        .join("Application")
                        .join(version.to_string())
                        .join("msedgewebview2.exe")
                })
                .collect();
            let expected = version.to_string();
            let mut found = None;
            let mut compatible = false;
            for path in candidates {
                let Some(binary) = inspect_local_pe(&path) else {
                    continue;
                };
                if native != 0
                    && binary.0 == native
                    && binary.1.as_deref() == Some(expected.as_str())
                {
                    found = Some(binary);
                    compatible = true;
                    break;
                }
                if found.is_none() {
                    found = Some(binary);
                }
            }
            let status = if compatible {
                "registered_binary_matches_host"
            } else {
                "registration_valid_binary_unverified"
            };
            (
                if compatible { 0 } else { 4 },
                json!({"status":status, "version":version.to_string(),
                "scope":format!("{scope:?}"), "binaryArchitecture":found.as_ref().map(|(machine,_)| architecture(*machine)), "binaryVersion":found.and_then(|(_, version)| version)}),
            )
        }
        Status::NotRegistered => (2, json!({"status":"not_registered"})),
        Status::BelowMinimum { version, scope } => (
            3,
            json!({"status":"below_minimum", "version":version.to_string(), "scope":format!("{scope:?}")}),
        ),
        Status::Indeterminate => (4, json!({"status":"registration_indeterminate"})),
        Status::UnsupportedPlatform => (5, json!({"status":"unsupported_platform"})),
    }
}

/// Probe local runtime versions and architecture without starting a WebView or installer.
pub fn diagnose(minimum: Option<Version>) -> (u8, Value) {
    let (native, system) = windows_environment();
    let (runtime_code, webview) = inspect_runtime(minimum, native);
    let vc_files: Vec<_> = ["vcruntime140.dll", "vcruntime140_1.dll", "msvcp140.dll"]
        .into_iter()
        .map(|name| {
            let path = system.as_ref().map(|directory| directory.join(name));
            let inspected = path.as_deref().and_then(inspect_local_pe);
            let machine = inspected.as_ref().map(|(machine, _)| *machine);
            let version = inspected.and_then(|(_, version)| version);
            let status = match (machine, version.as_deref()) {
                (Some(value), _) if native != 0 && value != native => "incompatible_architecture",
                (Some(value), Some(_)) if native != 0 && value == native => "available",
                (None, _)
                    if path
                        .as_deref()
                        .is_some_and(|path| path.try_exists().is_ok_and(|present| !present)) =>
                {
                    "missing"
                }
                _ => "indeterminate",
            };
            json!({
                "name":name, "status":status, "systemFile":machine.is_some(),
                "architecture":machine.map(architecture), "version":version
            })
        })
        .collect();
    let report = json!({
        "webview2":webview, "processArchitecture":env::consts::ARCH, "nativeWindowsArchitecture":architecture(native),
        "vcSystemFiles":vc_files, "qualification":"diagnostic_only",
        "manualAction":"If an input is missing or incompatible, ask your administrator for approved offline prerequisites."
    });
    let exit = if runtime_code == 0 && native != X64 {
        6
    } else {
        runtime_code
    };
    (exit, report)
}
