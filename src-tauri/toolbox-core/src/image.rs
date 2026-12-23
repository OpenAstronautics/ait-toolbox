use crate::{
    Error,
    platform::{self, FileIdentity, GuardedFile},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    io::{self, Read, Seek, SeekFrom},
    path::Path,
    time::Instant,
};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Fingerprint {
    file: FileIdentity,
    length: u64,
    sha256: [u8; 32],
}

impl Fingerprint {
    pub(super) fn sha256(&self) -> &[u8; 32] {
        &self.sha256
    }
}

pub(super) struct LockedImage {
    handle: GuardedFile,
    fingerprint: Fingerprint,
}

impl LockedImage {
    pub(super) fn open(path: &Path) -> Result<Self, Error> {
        let mut handle = platform::open_image(path)?;
        let name = Path::new(&handle.local_name)
            .file_name()
            .and_then(|value| value.to_str())
            .ok_or(Error::InvalidLocalPath)?;
        if matches!(
            name.to_ascii_lowercase().as_str(),
            "cmd.exe"
                | "powershell.exe"
                | "powershell_ise.exe"
                | "pwsh.exe"
                | "wscript.exe"
                | "cscript.exe"
                | "mshta.exe"
                | "bash.exe"
                | "wsl.exe"
                | "ait-pulse-worker.exe"
        ) {
            return Err(Error::InvalidExecutable);
        }
        let (length, sha256) = fingerprint(&mut handle.file)?;
        let fingerprint = Fingerprint {
            file: handle.identity.clone(),
            length,
            sha256,
        };
        Ok(Self {
            handle,
            fingerprint,
        })
    }

    pub(super) fn local_name(&self) -> &str {
        &self.handle.local_name
    }

    pub(super) fn stable_path(&self) -> &Path {
        &self.handle.stable_path
    }

    pub(super) fn fingerprint(&self) -> &Fingerprint {
        &self.fingerprint
    }

    pub(super) fn reveal(&self) -> Result<crate::ExplorerHandoff, Error> {
        self.handle.reveal()
    }

    pub(super) fn spawn(self) -> Result<crate::ObservedChild, Error> {
        self.handle.start()
    }

    pub(super) fn spawn_with_workspace(
        self,
        directory: &platform::LocalDirectory,
        identity: &FileIdentity,
        deadline: Instant,
    ) -> Result<u32, Error> {
        self.handle.start_scoped(directory, identity, deadline)
    }
}

fn fingerprint(reader: &mut (impl Read + Seek)) -> Result<(u64, [u8; 32]), Error> {
    let length = reader
        .seek(SeekFrom::End(0))
        .map_err(|_| Error::UnavailableExecutable)?;
    check_pe(reader, length)?;
    reader
        .seek(SeekFrom::Start(0))
        .map_err(|_| Error::UnavailableExecutable)?;
    let mut hash = Sha256::new();
    let mut block = [0u8; 64 * 1024];
    let mut bytes = 0u64;
    loop {
        let count = reader
            .read(&mut block)
            .map_err(|_| Error::UnavailableExecutable)?;
        if count == 0 {
            break;
        }
        hash.update(&block[..count]);
        bytes += count as u64;
    }
    if bytes != length {
        return Err(Error::ChangedExecutable);
    }
    Ok((length, hash.finalize().into()))
}

fn check_pe(reader: &mut (impl Read + Seek), length: u64) -> Result<(), Error> {
    let mut dos = [0; 64];
    read_at(reader, 0, &mut dos)?;
    if &dos[..2] != b"MZ" {
        return Err(Error::InvalidExecutable);
    }
    let offset = u32::from_le_bytes([dos[60], dos[61], dos[62], dos[63]]) as u64;
    if offset < dos.len() as u64 || offset + 24 > length {
        return Err(Error::InvalidExecutable);
    }
    let mut coff = [0; 24];
    read_at(reader, offset, &mut coff)?;
    if &coff[..4] != b"PE\0\0" {
        return Err(Error::InvalidExecutable);
    }
    let machine = u16::from_le_bytes([coff[4], coff[5]]);
    let section_count = u16::from_le_bytes([coff[6], coff[7]]) as u64;
    let optional_size = u16::from_le_bytes([coff[20], coff[21]]) as u64;
    let flags = u16::from_le_bytes([coff[22], coff[23]]);
    if section_count == 0
        || section_count > 96
        || optional_size < 70
        || offset + 24 + optional_size + section_count * 40 > length
        || flags & 0x0002 == 0
        || flags & 0x2000 != 0
    {
        return Err(Error::InvalidExecutable);
    }
    let mut optional = [0; 70];
    read_at(reader, offset + 24, &mut optional)?;
    let kind = u16::from_le_bytes([optional[0], optional[1]]);
    let subsystem = u16::from_le_bytes([optional[68], optional[69]]);
    let executable_format = match machine {
        // x86 and ARM32 use PE32. AMD64, IA64 and ARM64 variants use PE32+.
        0x014c | 0x01c4 => kind == 0x010b && optional_size >= 96,
        0x8664 | 0x0200 | 0xaa64 | 0xa641 | 0xa64e => kind == 0x020b && optional_size >= 112,
        _ => false,
    };
    if !executable_format || !matches!(subsystem, 2 | 3) {
        return Err(Error::InvalidExecutable);
    }
    Ok(())
}

fn read_at(reader: &mut (impl Read + Seek), offset: u64, buffer: &mut [u8]) -> Result<(), Error> {
    reader
        .seek(SeekFrom::Start(offset))
        .and_then(|_| reader.read_exact(buffer))
        .map_err(|error| match error.kind() {
            io::ErrorKind::UnexpectedEof => Error::InvalidExecutable,
            _ => Error::UnavailableExecutable,
        })
}

#[cfg(test)]
pub(super) fn synthetic_image() -> Vec<u8> {
    // Structural fixture for the header reader. It contains no executable code.
    let mut bytes = vec![0; 512];
    bytes[..2].copy_from_slice(b"MZ");
    bytes[60..64].copy_from_slice(&64u32.to_le_bytes());
    bytes[64..68].copy_from_slice(b"PE\0\0");
    bytes[68..70].copy_from_slice(&0x8664u16.to_le_bytes());
    bytes[70..72].copy_from_slice(&1u16.to_le_bytes());
    bytes[84..86].copy_from_slice(&112u16.to_le_bytes());
    bytes[86..88].copy_from_slice(&2u16.to_le_bytes());
    bytes[88..90].copy_from_slice(&0x020bu16.to_le_bytes());
    bytes[156..158].copy_from_slice(&3u16.to_le_bytes());
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn fingerprints_structure_and_all_bytes() {
        let baseline = synthetic_image();
        let mut changed = baseline.clone();
        changed[511] = 1;
        let first = fingerprint(&mut Cursor::new(baseline)).unwrap();
        let second = fingerprint(&mut Cursor::new(changed)).unwrap();
        assert_eq!(first.0, second.0);
        assert_ne!(first.1, second.1);
    }

    #[test]
    fn rejects_dll_native_subsystem_missing_signature_and_truncated_header() {
        for (offset, value) in [(87, 0x20), (156, 0x01), (64, 0)] {
            let mut invalid = synthetic_image();
            invalid[offset] = value;
            assert_eq!(
                fingerprint(&mut Cursor::new(invalid)),
                Err(Error::InvalidExecutable)
            );
        }
        assert_eq!(
            fingerprint(&mut Cursor::new(&b"MZ"[..])),
            Err(Error::InvalidExecutable)
        );
    }
}
