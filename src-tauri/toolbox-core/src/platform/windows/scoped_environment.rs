use crate::Error;
use std::{ffi::c_void, ptr::NonNull, slice};
use windows_sys::Win32::{
    Globalization::{CSTR_EQUAL, CompareStringOrdinal},
    System::Environment::{FreeEnvironmentStringsW, GetEnvironmentStringsW},
};

const MAX_BLOCK_UNITS: usize = 1024 * 1024;
static EMPTY_BLOCK: [u16; 2] = [0, 0];
const EQUALS: u16 = b'=' as u16;

const fn ascii_wide<const N: usize>(input: &[u8; N]) -> [u16; N] {
    let mut result = [0; N];
    let mut index = 0;
    while index < N {
        result[index] = input[index] as u16;
        index += 1;
    }
    result
}

const OVERRIDE_PREFIXES: [&[u16]; 2] = [&ascii_wide(b"WEBVIEW2_"), &ascii_wide(b"COREWEBVIEW2_")];
const TAURI_AUTOMATION: &[u16] = &ascii_wide(b"TAURI_WEBVIEW_AUTOMATION");

/// Owns the Win32 snapshot that was checked and will be passed to CreateProcessW.
pub(super) struct ScopedEnvironment {
    block: NonNull<u16>,
    empty: bool,
}

impl ScopedEnvironment {
    pub(super) fn capture() -> Result<Self, Error> {
        // Win32 returns a private allocation or NULL. No environment value is
        // copied into a diagnostic or exposed through this type.
        let block =
            NonNull::new(unsafe { GetEnvironmentStringsW() }).ok_or(Error::LaunchUnavailable)?;
        let mut snapshot = Self {
            block,
            empty: false,
        };
        let units = snapshot.units()?;
        let empty = units == [0];
        if !empty {
            validate_block(units)?;
        }
        snapshot.empty = empty;
        Ok(snapshot)
    }

    fn units(&self) -> Result<&[u16], Error> {
        // The Win32-allocated block is live and NUL-terminated. Start at an
        // entry boundary so an empty block needs only its first readable NUL.
        let mut entry_boundary = true;
        for index in 0..MAX_BLOCK_UNITS {
            // The scan ends at the first final terminator or within the
            // bounded prefix of the still-live Windows environment allocation.
            let unit = unsafe { self.block.as_ptr().add(index).read() };
            if unit == 0 && entry_boundary {
                // This includes the final terminator and all preceding entries.
                return Ok(unsafe { slice::from_raw_parts(self.block.as_ptr(), index + 1) });
            }
            entry_boundary = unit == 0;
        }
        Err(Error::LaunchUnavailable)
    }

    pub(super) fn as_ptr(&self) -> *const c_void {
        if self.empty {
            return EMPTY_BLOCK.as_ptr().cast();
        }
        self.block.as_ptr().cast()
    }
}

impl Drop for ScopedEnvironment {
    fn drop(&mut self) {
        // The unmodified allocation is owned by this guard until after spawn.
        unsafe { FreeEnvironmentStringsW(self.block.as_ptr()) };
    }
}

fn validate_block(units: &[u16]) -> Result<(), Error> {
    let entries = units
        .strip_suffix(&[0, 0])
        .ok_or(Error::LaunchUnavailable)?;
    if entries.is_empty() {
        return Ok(());
    }
    for entry in entries.split(|unit| *unit == 0) {
        let hidden = if entry.first() == Some(&EQUALS) { 1 } else { 0 };
        let separator = entry[hidden..]
            .iter()
            .position(|unit| *unit == EQUALS)
            .filter(|index| *index > 0)
            .ok_or(Error::LaunchUnavailable)?;
        let name = &entry[..hidden + separator];
        // Preserve Windows' hidden per-drive state verbatim. Its names start
        // with '=' and cannot be ordinary WebView2 variable names.
        if hidden == 0 && is_override(name)? {
            return Err(Error::LaunchUnavailable);
        }
    }
    Ok(())
}

fn is_override(name: &[u16]) -> Result<bool, Error> {
    for prefix in OVERRIDE_PREFIXES {
        if let Some(candidate) = name.get(..prefix.len())
            && same_windows_name(candidate, prefix)?
        {
            return Ok(true);
        }
    }
    Ok(name.len() == TAURI_AUTOMATION.len() && same_windows_name(name, TAURI_AUTOMATION)?)
}

fn same_windows_name(left: &[u16], right: &[u16]) -> Result<bool, Error> {
    // Both slices are equal-length names or prefixes, bounded by the fixed
    // policy strings. Win32 ordinal folding avoids locale-sensitive lookup.
    let result = unsafe {
        CompareStringOrdinal(
            left.as_ptr(),
            left.len() as i32,
            right.as_ptr(),
            right.len() as i32,
            1,
        )
    };
    if result == 0 {
        return Err(Error::LaunchUnavailable);
    }
    Ok(result == CSTR_EQUAL)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(entries: &[&str]) -> Vec<u16> {
        if entries.is_empty() {
            return EMPTY_BLOCK.to_vec();
        }
        entries
            .iter()
            .flat_map(|entry| entry.encode_utf16().chain([0]))
            .chain([0])
            .collect()
    }

    #[test]
    fn admits_normal_environment_and_hidden_drive_entries() {
        let original = block(&[
            r"=C:=C:\owned\workspace",
            "SystemRoot=C:\\Windows",
            "TEMP=C:\\owned\\合成路径",
            "TAURI_WEBVIEW_AUTOMATION_HELPER=ordinary variable",
            "VALUE=prefix WEBVIEW2_USER_DATA_FOLDER=opaque",
        ]);
        let expected = original.clone();
        assert_eq!(validate_block(&original), Ok(()));
        assert_eq!(validate_block(&EMPTY_BLOCK), Ok(()));
        assert_eq!(original, expected);
    }

    #[test]
    fn rejects_even_empty_and_mixed_case_override_names() {
        for setting in [
            "WEBVIEW2_USER_DATA_FOLDER=",
            "webview2_browser_executable_folder=synthetic",
            "WebView2_Additional_Browser_Arguments=synthetic",
            "WEBVIEW2_RELEASE_CHANNELS=1",
            "WEBVIEW2_CHANNEL_SEARCH_KIND=1",
            "WEBVIEW2_RELEASE_CHANNEL_PREFERENCE=1",
            "WEBVIEW2_PIPE_FOR_SCRIPT_DEBUGGER=1",
            "wEbViEw2_WaIt_FoR_ScRiPt_DeBuGgEr=",
            "COREWEBVIEW2_MAX_INSTANCES=5",
            "webview2_future_setting=0",
            "tauri_webview_automation=false",
        ] {
            assert_eq!(
                validate_block(&block(&[setting])),
                Err(Error::LaunchUnavailable)
            );
        }
    }

    #[test]
    fn fails_closed_on_invalid_blocks_and_conflicting_duplicate_names() {
        for entries in [
            &["invalid"][..],
            &["=orphan"][..],
            &["VALUE=hello", ""][..],
            &["=C:"][..],
        ] {
            assert_eq!(
                validate_block(&block(entries)),
                Err(Error::LaunchUnavailable)
            );
        }
        let mut unterminated = block(&["ordinary=fixture"]);
        unterminated.pop();
        assert_eq!(validate_block(&unterminated), Err(Error::LaunchUnavailable));
        assert_eq!(
            validate_block(&block(&[
                "PATH=fixture",
                "WEBVIEW2_USER_DATA_FOLDER=one",
                "webview2_user_data_folder=two"
            ])),
            Err(Error::LaunchUnavailable),
        );
    }
}
