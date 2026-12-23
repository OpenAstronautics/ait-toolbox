use super::super::Error;
use super::FileIdentity;
use std::{
    ffi::{OsStr, OsString},
    fs::{self, File, OpenOptions},
    io,
    path::{Component, Path, PathBuf},
};

pub(crate) struct StoragePath {
    parent: PathBuf,
    name: OsString,
}

impl StoragePath {
    pub(crate) fn name(&self) -> &OsStr {
        &self.name
    }

    fn child(&self, name: &OsStr) -> io::Result<PathBuf> {
        if Path::new(name).file_name() != Some(name) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        Ok(self.parent.join(name))
    }

    pub(crate) fn verify_existing(&self, name: &OsStr) -> io::Result<()> {
        match fs::symlink_metadata(self.child(name)?) {
            Ok(metadata) if metadata.is_file() => Ok(()),
            Ok(_) => Err(io::ErrorKind::InvalidInput.into()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }

    pub(crate) fn read_file(&self, name: &OsStr) -> io::Result<File> {
        self.verify_existing(name)?;
        File::open(self.child(name)?)
    }

    pub(crate) fn lock_file(&self, name: &OsStr) -> io::Result<File> {
        self.verify_existing(name)?;
        OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.child(name)?)
    }

    pub(crate) fn create_scratch(&self, name: &OsStr) -> io::Result<File> {
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(self.child(name)?)
    }

    pub(crate) fn commit_scratch(
        &self,
        _file: &File,
        source: &OsStr,
        destination: &OsStr,
    ) -> io::Result<()> {
        fs::rename(self.child(source)?, self.child(destination)?)
    }

    pub(crate) fn discard_scratch(&self, _file: &File, source: &OsStr) {
        if let Ok(path) = self.child(source) {
            let _ = fs::remove_file(path);
        }
    }
}

pub(crate) struct LocalDirectory {
    stable_path: PathBuf,
}

impl LocalDirectory {
    pub(crate) fn stable_path(&self) -> &Path {
        &self.stable_path
    }

    pub(crate) fn identity(&self) -> Result<FileIdentity, Error> {
        Err(Error::UnsupportedPlatform)
    }

    pub(crate) fn verified_dos_path(&self) -> Result<PathBuf, Error> {
        Err(Error::UnsupportedPlatform)
    }

    pub(crate) fn open_readonly(&self, _name: &OsStr) -> Result<File, Error> {
        Err(Error::UnsupportedPlatform)
    }
}

pub(crate) struct GuardedFile {
    pub(crate) file: File,
    pub(crate) local_name: String,
    pub(crate) identity: FileIdentity,
    pub(crate) stable_path: PathBuf,
}

impl GuardedFile {
    pub(crate) fn reveal(&self) -> Result<crate::ExplorerHandoff, Error> {
        Err(Error::UnsupportedPlatform)
    }

    pub(crate) fn start(&self) -> Result<std::process::Child, Error> {
        Err(Error::UnsupportedPlatform)
    }

    pub(crate) fn start_scoped(
        &self,
        _directory: &LocalDirectory,
        _identity: &FileIdentity,
        _deadline: std::time::Instant,
    ) -> Result<u32, Error> {
        Err(Error::UnsupportedPlatform)
    }
}

pub(crate) fn open_image(_path: &Path) -> Result<GuardedFile, Error> {
    Err(Error::UnsupportedPlatform)
}

fn checked_directory(path: &Path, allow_create: bool) -> Result<(), Error> {
    if !path.is_absolute() {
        return Err(Error::InvalidLocalPath);
    }
    let mut walked = PathBuf::new();
    let mut parts = path.components().peekable();
    while let Some(part) = parts.next() {
        if !matches!(part, Component::RootDir | Component::Normal(_)) {
            return Err(Error::InvalidLocalPath);
        }
        walked.push(part.as_os_str());
        let metadata = match fs::symlink_metadata(&walked) {
            Err(error)
                if allow_create
                    && parts.peek().is_none()
                    && error.kind() == io::ErrorKind::NotFound =>
            {
                match fs::create_dir(&walked) {
                    Ok(()) => (),
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => (),
                    Err(_) => return Err(Error::CatalogUnavailable),
                }
                fs::symlink_metadata(&walked)
            }
            result => result,
        };
        if !metadata.map_err(|_| Error::CatalogUnavailable)?.is_dir() {
            return Err(Error::InvalidLocalPath);
        }
    }
    Ok(())
}

pub(crate) fn ensure_directory(path: &Path, allow_create: bool) -> Result<(), Error> {
    checked_directory(path, allow_create)
}

pub(crate) fn local_directory(_path: &Path) -> Result<LocalDirectory, Error> {
    Err(Error::UnsupportedPlatform)
}

pub(crate) fn pin_storage(path: PathBuf) -> Result<StoragePath, Error> {
    let parent = path
        .parent()
        .filter(|parent| path.is_absolute() && !parent.as_os_str().is_empty())
        .ok_or(Error::CatalogUnavailable)?;
    checked_directory(parent, false).map_err(|_| Error::CatalogUnavailable)?;
    let name = path
        .file_name()
        .ok_or(Error::CatalogUnavailable)?
        .to_owned();
    Ok(StoragePath {
        parent: parent.to_path_buf(),
        name,
    })
}
