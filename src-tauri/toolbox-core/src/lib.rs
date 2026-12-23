//! Manual Windows executable enrollment and launch authorization for AIT Toolbox.

mod image;
mod platform;
mod storage;

pub use platform::ObservedChild;

use image::Fingerprint;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    ffi::OsStr,
    fmt,
    fs::File,
    path::{Path, PathBuf},
    sync::Arc,
    time::Instant,
};

const SCHEMA: u32 = 1;

struct Application {
    id: &'static str,
    name: &'static str,
    category: &'static str,
}

const APPLICATIONS: [Application; 3] = [
    Application {
        id: "ait-pulse-control",
        name: "AIT Pulse",
        category: "control",
    },
    Application {
        id: "ait-pulse-server",
        name: "AIT Pulse Server",
        category: "server",
    },
    Application {
        id: "ait-pulse-board",
        name: "AIT Pulse Board",
        category: "board",
    },
];

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum AppStatus {
    Planned,
    Registered,
    Missing,
    Changed,
    Unavailable,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppRow {
    pub id: &'static str,
    pub name: &'static str,
    pub category: &'static str,
    pub favorite: bool,
    pub executable: Option<String>,
    pub version: Option<String>,
    pub status: AppStatus,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LaunchConfirmation {
    pub id: &'static str,
    pub name: &'static str,
    pub executable: String,
    pub version: Option<String>,
}

/// A consumed, instance-bound native authorization. Keep it in the host while the dialog is open.
pub struct PreparedLaunch {
    catalog_identity: Arc<()>,
    request_identity: Arc<()>,
    registration: Registration,
    confirmation: LaunchConfirmation,
}

impl PreparedLaunch {
    /// Reports whether the exact prepared build implements the scoped launch ABI.
    pub fn require_workspace_consumer(&self) -> Result<(), Error> {
        if supports_workspace(
            self.confirmation.id,
            self.registration.fingerprint.sha256(),
            REVIEWED_WORKSPACE_CONSUMERS,
        ) {
            Ok(())
        } else {
            Err(Error::WorkspaceUnsupported)
        }
    }

    pub fn confirmation(&self) -> &LaunchConfirmation {
        &self.confirmation
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ExplorerStatus {
    Opened,
    ComUnavailable,
    ItemUnavailable,
    ShellRejected,
}

#[derive(Debug, Serialize)]
pub struct ExplorerHandoff {
    pub executable: String,
    pub folder: String,
    pub status: ExplorerStatus,
    pub hresult: Option<u32>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    UnknownApplication,
    InvalidLocalPath,
    InvalidExecutable,
    MissingExecutable,
    UnavailableExecutable,
    ChangedExecutable,
    StaleLaunch,
    InvalidVersion,
    VersionRequired,
    CatalogBusy,
    CatalogUnavailable,
    InvalidCatalog,
    UnsupportedCatalogVersion,
    UnsupportedPlatform,
    LaunchUnavailable,
    WorkspaceUnsupported,
    WorkspaceChanged,
    WorkspaceExpired,
    ExplorerUnavailable,
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::UnknownApplication => "Unknown application.",
            Self::InvalidLocalPath => "Choose a regular executable on a local drive.",
            Self::InvalidExecutable => "The selected file is not an eligible Windows application.",
            Self::MissingExecutable => "The registered executable is missing.",
            Self::UnavailableExecutable => "The registered executable is unavailable.",
            Self::ChangedExecutable => {
                "The registered executable changed. Select it again to enroll it."
            }
            Self::StaleLaunch => "Registration changed while confirmation was open. Start again.",
            Self::InvalidVersion => "Enter a version of up to 80 printable characters.",
            Self::VersionRequired => {
                "Record the installed version before starting this application."
            }
            Self::CatalogBusy => "The local catalog is open in another Toolbox instance.",
            Self::CatalogUnavailable => "The local catalog could not be accessed.",
            Self::InvalidCatalog => "The local catalog and its recovery copy could not be read.",
            Self::UnsupportedCatalogVersion => "This Toolbox does not support the catalog version.",
            Self::UnsupportedPlatform => "Executable enrollment and launch require Windows.",
            Self::LaunchUnavailable => "Windows could not start the registered application.",
            Self::WorkspaceUnsupported => {
                "This registered build does not support secure workspace launch."
            }
            Self::WorkspaceChanged => "The approved workspace directory changed.",
            Self::WorkspaceExpired => "The approved workspace selection expired.",
            Self::ExplorerUnavailable => "Windows Explorer handoff is unavailable.",
        })
    }
}

impl std::error::Error for Error {}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct Registration {
    executable: String,
    version: Option<String>,
    fingerprint: Fingerprint,
    generation: u64,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    favorite: bool,
    registration: Option<Registration>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct Document {
    schema: u32,
    generation: u64,
    entries: BTreeMap<String, Settings>,
}

impl Default for Document {
    fn default() -> Self {
        Self {
            schema: SCHEMA,
            generation: 0,
            entries: BTreeMap::new(),
        }
    }
}

pub struct LaunchWorkspace {
    request_identity: Arc<()>,
    display: PathBuf,
    deadline: Instant,
    directory: platform::LocalDirectory,
    identity: platform::FileIdentity,
}

struct WorkspaceConsumerPin {
    product: &'static str,
    executable_sha256: [u8; 32],
    protocol: u8,
}

const WORKSPACE_PROTOCOL_V1: u8 = 1;

// A build may be added only after review of its exact executable digest and
// its end-to-end handle-bound workspace I/O. A manual path flag is insufficient.
const REVIEWED_WORKSPACE_CONSUMERS: &[WorkspaceConsumerPin] = &[];

fn supports_workspace(product: &str, digest: &[u8; 32], reviewed: &[WorkspaceConsumerPin]) -> bool {
    matches!(
        product,
        "ait-pulse-control" | "ait-pulse-server" | "ait-pulse-board"
    ) && reviewed.iter().any(|pin| {
        pin.product == product
            && &pin.executable_sha256 == digest
            && pin.protocol == WORKSPACE_PROTOCOL_V1
    })
}

/// A pinned, read-only Windows directory for probes of explicitly named local files.
pub struct VerifiedDirectory {
    directory: platform::LocalDirectory,
}

impl VerifiedDirectory {
    /// An absolute Volume GUID path for Windows APIs that require a path string.
    /// Hold the matching file from open_readonly while using a derived leaf path.
    pub fn stable_path(&self) -> &Path {
        self.directory.stable_path()
    }

    /// Opens a single regular file under the pinned directory without following redirections.
    /// The open Windows file denies write and delete sharing.
    pub fn open_readonly(&self, name: &OsStr) -> Result<File, Error> {
        self.directory.open_readonly(name)
    }
}

/// An exclusive handle to the user's local catalog, plus the last validated in-memory document.
pub struct Catalog {
    storage: storage::Storage,
    document: Document,
    identity: Arc<()>,
    recovered: bool,
}

impl Catalog {
    /// Validates the directory on a fixed local Windows volume before opening a catalog.
    /// Creation is permitted only for the final directory, while its parents are pinned.
    pub fn ensure_directory(path: &Path, allow_create: bool) -> Result<(), Error> {
        platform::ensure_directory(path, allow_create)
    }

    /// Invokes a read-only probe while the existing local Windows directory chain is pinned.
    pub fn with_local_directory<T>(
        path: &Path,
        inspect: impl FnOnce(&VerifiedDirectory) -> T,
    ) -> Result<T, Error> {
        let directory = VerifiedDirectory {
            directory: platform::local_directory(path)?,
        };
        Ok(inspect(&directory))
    }

    pub fn open(path: impl Into<PathBuf>) -> Result<Self, Error> {
        let (storage, document, recovered) = storage::Storage::open(path.into())?;
        Ok(Self {
            storage,
            document,
            identity: Arc::new(()),
            recovered,
        })
    }

    pub fn was_recovered(&self) -> bool {
        self.recovered
    }

    /// Refreshes each manually registered path and its content identity.
    pub fn list(&self) -> Vec<AppRow> {
        APPLICATIONS.iter().map(|app| self.row(app)).collect()
    }

    /// Returns display identities for manually registered products without reopening executables.
    pub fn registered_product_labels(&self) -> Vec<(&'static str, &'static str)> {
        APPLICATIONS
            .iter()
            .filter(|app| self.registration(app.id).is_some())
            .map(|app| (app.id, app.name))
            .collect()
    }

    pub fn enroll(
        &mut self,
        id: &str,
        executable: &Path,
        version: Option<&str>,
    ) -> Result<AppRow, Error> {
        let app = application(id)?;
        let version = package_version(version)?;
        let image = image::LockedImage::open(executable)?;
        let mut next = self.next_document()?;
        next.entries.entry(id.into()).or_default().registration = Some(Registration {
            executable: image.local_name().to_owned(),
            version,
            fingerprint: image.fingerprint().clone(),
            generation: next.generation,
        });
        self.write(next)?;
        Ok(row(
            app,
            self.document.entries.get(id),
            AppStatus::Registered,
        ))
    }

    pub fn set_favorite(&mut self, id: &str, favorite: bool) -> Result<AppRow, Error> {
        let app = application(id)?;
        let existing = self.document.entries.get(id);
        if existing.is_some_and(|current| current.favorite == favorite)
            || (existing.is_none() && !favorite)
        {
            return Ok(self.row(app));
        }
        let mut next = self.next_document()?;
        next.entries.entry(id.into()).or_default().favorite = favorite;
        self.write(next)?;
        Ok(self.row(app))
    }

    pub fn forget(&mut self, id: &str) -> Result<AppRow, Error> {
        let app = application(id)?;
        if self.registration(id).is_some() {
            let mut next = self.next_document()?;
            next.entries.entry(id.into()).or_default().registration = None;
            self.write(next)?;
        }
        Ok(self.row(app))
    }

    /// The host must present confirmation to the user before consuming a prepared launch.
    pub fn prepare_launch(&self, id: &str) -> Result<PreparedLaunch, Error> {
        let app = application(id)?;
        let registration = self.registration(id).ok_or(Error::MissingExecutable)?;
        verify(registration)?;
        Ok(PreparedLaunch {
            catalog_identity: Arc::clone(&self.identity),
            request_identity: Arc::new(()),
            registration: registration.clone(),
            confirmation: LaunchConfirmation {
                id: app.id,
                name: app.name,
                executable: registration.executable.clone(),
                version: registration.version.clone(),
            },
        })
    }

    /// Prepares an explicitly versioned registration for the normal launcher.
    pub fn prepare_standard_launch(&self, id: &str) -> Result<PreparedLaunch, Error> {
        let prepared = self.prepare_launch(id)?;
        if prepared.confirmation.version.is_none() {
            return Err(Error::VersionRequired);
        }
        Ok(prepared)
    }

    /// Revalidates the native picker directory and pins its actual identity.
    pub fn prepare_workspace(
        prepared: &PreparedLaunch,
        selected: &Path,
        granted_volume_path: &Path,
        deadline: Instant,
    ) -> Result<LaunchWorkspace, Error> {
        prepared.require_workspace_consumer()?;
        if Instant::now() >= deadline {
            return Err(Error::WorkspaceExpired);
        }
        let directory = platform::local_directory(selected)?;
        if directory.stable_path() != granted_volume_path {
            return Err(Error::WorkspaceChanged);
        }
        let display = directory.verified_dos_path()?;
        let identity = directory.identity()?;
        Ok(LaunchWorkspace {
            request_identity: Arc::clone(&prepared.request_identity),
            display,
            deadline,
            directory,
            identity,
        })
    }

    /// Revalidates the registration and keeps the verified file locked through process creation.
    pub fn spawn(&self, prepared: PreparedLaunch) -> Result<u32, Error> {
        self.spawn_observed(prepared).map(|child| child.id())
    }

    /// Gives the host the exact process handle for an application it started.
    pub fn spawn_observed(&self, prepared: PreparedLaunch) -> Result<ObservedChild, Error> {
        let image = self.verify_prepared(&prepared)?;
        if prepared.confirmation.version.is_none() {
            return Err(Error::VersionRequired);
        }
        image.spawn()
    }

    /// Consumes one workspace approval for its exact prepared launch.
    pub fn spawn_with_workspace(
        &self,
        prepared: PreparedLaunch,
        workspace: LaunchWorkspace,
    ) -> Result<u32, Error> {
        let image = self.verify_prepared(&prepared)?;
        prepared.require_workspace_consumer()?;
        if !Arc::ptr_eq(&prepared.request_identity, &workspace.request_identity)
            || workspace.directory.verified_dos_path()? != workspace.display
        {
            return Err(Error::WorkspaceChanged);
        }
        image.spawn_with_workspace(
            &workspace.directory,
            &workspace.identity,
            workspace.deadline,
        )
    }

    fn verify_prepared(&self, prepared: &PreparedLaunch) -> Result<image::LockedImage, Error> {
        if !Arc::ptr_eq(&self.identity, &prepared.catalog_identity)
            || self.registration(prepared.confirmation.id) != Some(&prepared.registration)
        {
            return Err(Error::StaleLaunch);
        }
        verify(&prepared.registration)
    }

    /// Invokes the host's explicit folder action while the verified image and its
    /// directory chain are locked. The callback receives the stable folder and display executable.
    pub fn with_verified_location<T>(
        &self,
        id: &str,
        reveal: impl FnOnce(&Path, &str) -> T,
    ) -> Result<T, Error> {
        application(id)?;
        let registration = self.registration(id).ok_or(Error::MissingExecutable)?;
        let image = verify(registration)?;
        let folder = image
            .stable_path()
            .parent()
            .ok_or(Error::InvalidLocalPath)?;
        Ok(reveal(folder, image.local_name()))
    }

    /// Hand off the verified file to Windows Explorer while its known identity is held.
    pub fn reveal_in_explorer(&self, id: &str) -> Result<ExplorerHandoff, Error> {
        application(id)?;
        let registration = self.registration(id).ok_or(Error::MissingExecutable)?;
        verify(registration)?.reveal()
    }

    fn registration(&self, id: &str) -> Option<&Registration> {
        self.document.entries.get(id)?.registration.as_ref()
    }

    fn row(&self, app: &Application) -> AppRow {
        let settings = self.document.entries.get(app.id);
        let status = match self.registration(app.id).map(verify) {
            None => AppStatus::Planned,
            Some(Ok(_)) => AppStatus::Registered,
            Some(Err(Error::MissingExecutable)) => AppStatus::Missing,
            Some(Err(
                Error::ChangedExecutable | Error::InvalidExecutable | Error::InvalidLocalPath,
            )) => AppStatus::Changed,
            Some(Err(_)) => AppStatus::Unavailable,
        };
        row(app, settings, status)
    }

    fn next_document(&self) -> Result<Document, Error> {
        let mut next = self.document.clone();
        next.generation = next
            .generation
            .checked_add(1)
            .ok_or(Error::CatalogUnavailable)?;
        Ok(next)
    }

    fn write(&mut self, next: Document) -> Result<(), Error> {
        self.storage.save(&self.document, &next)?;
        self.document = next;
        Ok(())
    }
}

fn application(id: &str) -> Result<&'static Application, Error> {
    APPLICATIONS
        .iter()
        .find(|app| app.id == id)
        .ok_or(Error::UnknownApplication)
}

fn row(app: &Application, settings: Option<&Settings>, status: AppStatus) -> AppRow {
    let registration = settings.and_then(|entry| entry.registration.as_ref());
    AppRow {
        id: app.id,
        name: app.name,
        category: app.category,
        favorite: settings.is_some_and(|entry| entry.favorite),
        executable: registration.map(|entry| entry.executable.clone()),
        version: registration.and_then(|entry| entry.version.clone()),
        status,
    }
}

fn verify(registration: &Registration) -> Result<image::LockedImage, Error> {
    let image = image::LockedImage::open(Path::new(&registration.executable))?;
    if registration.fingerprint != *image.fingerprint()
        || registration.executable != image.local_name()
    {
        return Err(Error::ChangedExecutable);
    }
    Ok(image)
}

fn package_version(value: Option<&str>) -> Result<Option<String>, Error> {
    let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    if value.chars().count() > 80 || value.chars().any(char::is_control) {
        return Err(Error::InvalidVersion);
    }
    Ok(Some(value.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    fn scratch() -> (TempDir, PathBuf) {
        let directory = tempfile::tempdir().unwrap();
        let data = directory.path().join("data");
        Catalog::ensure_directory(&data, true).unwrap();
        let catalog = data.join("openastronautics-toolbox-catalog.json");
        (directory, catalog)
    }

    #[cfg(windows)]
    pub(crate) fn read_owned_a05_launch_fixture() -> Vec<u8> {
        use sha2::{Digest, Sha256};

        const FIXTURE_SHA256: [u8; 32] = [
            0x96, 0x16, 0xee, 0xfc, 0xfe, 0x47, 0xe3, 0x60, 0x39, 0xbe, 0x89, 0xfb, 0xba, 0x97,
            0x9a, 0xb9, 0x4f, 0x10, 0x39, 0xef, 0x8c, 0x99, 0x99, 0x6d, 0x1f, 0xf7, 0x6b, 0x76,
            0xb4, 0xed, 0xec, 0xd8,
        ];
        let source = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target/a05-synthetic-fixture/A05LaunchProbe.exe");
        let bytes = fs::read(source).expect("read the path-pinned synthetic fixture");
        let digest: [u8; 32] = Sha256::digest(&bytes).into();
        assert_eq!(digest, FIXTURE_SHA256);
        bytes
    }

    fn status(catalog: &Catalog, id: &str) -> AppStatus {
        catalog
            .list()
            .into_iter()
            .find(|app| app.id == id)
            .unwrap()
            .status
    }

    #[test]
    fn rust_applications_match_shared_catalog_definition() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap();
        let raw = fs::read_to_string(root.join("catalog-apps.json")).unwrap();
        let json: serde_json::Value = serde_json::from_str(&raw).unwrap();
        let items = json["applications"].as_array().unwrap();
        assert_eq!(items.len(), APPLICATIONS.len());
        for (item, app) in items.iter().zip(APPLICATIONS.iter()) {
            assert_eq!(item["id"].as_str(), Some(app.id));
            assert_eq!(item["name"].as_str(), Some(app.name));
            assert_eq!(item["category"].as_str(), Some(app.category));
        }
    }

    #[test]
    fn scoped_launch_requires_a_reviewed_product_digest_and_protocol() {
        let pinned = [0x42; 32];
        let reviewed = [WorkspaceConsumerPin {
            product: "ait-pulse-control",
            executable_sha256: pinned,
            protocol: WORKSPACE_PROTOCOL_V1,
        }];
        assert!(supports_workspace("ait-pulse-control", &pinned, &reviewed));
        assert!(!supports_workspace("ait-pulse-control", &[0x43; 32], &reviewed));
        assert!(!supports_workspace("ait-pulse-board", &pinned, &reviewed));
        assert!(!supports_workspace(
            "ait-pulse-control",
            &pinned,
            REVIEWED_WORKSPACE_CONSUMERS
        ));
        assert!(!supports_workspace(
            "ait-pulse-control",
            &pinned,
            &[WorkspaceConsumerPin {
                product: "ait-pulse-control",
                executable_sha256: pinned,
                protocol: WORKSPACE_PROTOCOL_V1 + 1,
            }]
        ));
    }

    #[cfg(windows)]
    #[test]
    fn unknown_registered_build_cannot_prepare_a_scoped_launch() {
        let (owned, catalog_file) = scratch();
        let executable = owned.path().join("AIT-Pulse.exe");
        fs::write(&executable, image::synthetic_image()).unwrap();
        let mut catalog = Catalog::open(catalog_file).unwrap();
        catalog.enroll("ait-pulse-control", &executable, None).unwrap();
        let prepared = catalog.prepare_launch("ait-pulse-control").unwrap();
        assert_eq!(
            prepared.require_workspace_consumer(),
            Err(Error::WorkspaceUnsupported)
        );
        let scope = platform::local_directory(owned.path()).unwrap();
        assert!(matches!(
            Catalog::prepare_workspace(
                &prepared,
                owned.path(),
                scope.stable_path(),
                Instant::now() + std::time::Duration::from_secs(10),
            ),
            Err(Error::WorkspaceUnsupported)
        ));
    }

    #[test]
    fn favorites_are_persistent_and_planned_rows_are_not_executed() {
        let (_scratch, path) = scratch();
        let mut catalog = Catalog::open(&path).unwrap();
        assert_eq!(
            catalog
                .list()
                .into_iter()
                .map(|row| (row.id, row.status))
                .collect::<Vec<_>>(),
            vec![
                ("ait-pulse-control", AppStatus::Planned),
                ("ait-pulse-server", AppStatus::Planned),
                ("ait-pulse-board", AppStatus::Planned),
            ]
        );
        assert!(matches!(
            catalog.prepare_launch("ait-pulse-control"),
            Err(Error::MissingExecutable)
        ));
        assert!(matches!(
            catalog.prepare_launch("arbitrary-program"),
            Err(Error::UnknownApplication)
        ));
        catalog.set_favorite("ait-pulse-control", true).unwrap();
        assert!(matches!(Catalog::open(&path), Err(Error::CatalogBusy)));
        drop(catalog);
        let catalog = Catalog::open(&path).unwrap();
        let row = catalog
            .list()
            .into_iter()
            .find(|app| app.id == "ait-pulse-control")
            .unwrap();
        assert!(row.favorite);
        assert_eq!(row.status, AppStatus::Planned);
        assert!(row.executable.is_none());
        assert!(row.version.is_none());
    }

    #[test]
    fn new_catalog_coexists_with_legacy_catalog_without_corruption_or_overwrite() {
        let (dir, new_path) = scratch();
        let legacy_path = dir.path().join("data").join("ait-toolbox-catalog.json");
        let legacy_bak = dir.path().join("data").join("ait-toolbox-catalog.json.bak");
        let legacy_bytes = br#"{"schema":1,"generation":4,"entries":{"legacy-app":{"favorite":true,"registration":null}}}"#;
        fs::write(&legacy_path, legacy_bytes).unwrap();
        fs::write(&legacy_bak, legacy_bytes).unwrap();

        let mut catalog = Catalog::open(&new_path).unwrap();
        assert!(!catalog.was_recovered());
        assert_eq!(catalog.list().len(), 3);
        catalog.set_favorite("ait-pulse-board", true).unwrap();
        drop(catalog);

        // Legacy files must remain completely untouched byte-for-byte.
        assert_eq!(fs::read(&legacy_path).unwrap(), legacy_bytes);
        assert_eq!(fs::read(&legacy_bak).unwrap(), legacy_bytes);
    }

    #[test]
    fn recovers_last_known_good_configuration_without_overwriting_on_open() {
        let (_scratch, path) = scratch();
        let mut catalog = Catalog::open(&path).unwrap();
        catalog.set_favorite("ait-pulse-control", true).unwrap();
        catalog.set_favorite("ait-pulse-server", true).unwrap();
        drop(catalog);
        fs::write(&path, "not valid json").unwrap();
        let mut catalog = Catalog::open(&path).unwrap();
        assert!(catalog.was_recovered());
        assert_eq!(fs::read_to_string(&path).unwrap(), "not valid json");
        let catalog_rows = catalog.list();
        assert!(
            catalog_rows
                .iter()
                .find(|row| row.id == "ait-pulse-control")
                .unwrap()
                .favorite
        );
        assert!(
            !catalog_rows
                .iter()
                .find(|row| row.id == "ait-pulse-server")
                .unwrap()
                .favorite
        );
        catalog.set_favorite("ait-pulse-board", true).unwrap();
        drop(catalog);
        let catalog = Catalog::open(&path).unwrap();
        assert!(!catalog.was_recovered());
        assert!(
            catalog
                .list()
                .into_iter()
                .find(|row| row.id == "ait-pulse-board")
                .unwrap()
                .favorite
        );
    }

    #[test]
    fn catalog_open_never_creates_ancestors_and_preparation_creates_only_the_leaf() {
        let isolated = tempfile::tempdir().unwrap();
        let ancestor = isolated.path().join("missing-ancestor");
        let leaf = ancestor.join("catalog");
        assert!(matches!(
            Catalog::open(leaf.join("state.json")),
            Err(Error::CatalogUnavailable)
        ));
        assert!(Catalog::ensure_directory(&leaf, true).is_err());
        assert!(!ancestor.exists());

        fs::create_dir(&ancestor).unwrap();
        assert!(Catalog::ensure_directory(&leaf, false).is_err());
        assert!(!leaf.exists());
        Catalog::ensure_directory(&leaf, true).unwrap();
        Catalog::ensure_directory(&leaf, false).unwrap();
        assert!(Catalog::open(leaf.join("state.json")).is_ok());
    }

    #[cfg(windows)]
    #[test]
    fn guarded_directory_probes_one_pinned_regular_leaf() {
        use std::io::Read;

        let isolated = tempfile::tempdir().unwrap();
        let leaf = isolated.path().join("owned-probe.dll");
        fs::write(&leaf, b"isolated synthetic resource").unwrap();
        Catalog::with_local_directory(isolated.path(), |directory| {
            let mut handle = directory
                .open_readonly(OsStr::new("owned-probe.dll"))
                .unwrap();
            let stable_leaf = directory.stable_path().join("owned-probe.dll");
            assert_eq!(
                fs::canonicalize(&stable_leaf).unwrap(),
                fs::canonicalize(&leaf).unwrap()
            );
            assert!(fs::write(&leaf, b"replacement").is_err());
            assert!(fs::remove_file(&leaf).is_err());
            let mut bytes = Vec::new();
            handle.read_to_end(&mut bytes).unwrap();
            assert_eq!(bytes, b"isolated synthetic resource");
            for invalid in [OsStr::new(r"..\outside.dll"), OsStr::new("C:outside.dll")] {
                assert_eq!(
                    directory.open_readonly(invalid).unwrap_err(),
                    Error::InvalidLocalPath
                );
            }
        })
        .unwrap();
        fs::remove_file(&leaf).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn guarded_directory_probe_pins_existing_ancestors() {
        let isolated = tempfile::tempdir().unwrap();
        let prepared = isolated.path().join("owned-catalog");
        let nested = prepared.join("owned-probe");
        Catalog::ensure_directory(&prepared, true).unwrap();
        Catalog::ensure_directory(&nested, true).unwrap();
        let moved = isolated.path().join("owned-catalog-moved");
        let normal = Catalog::with_local_directory(&nested, |directory| {
            assert!(
                directory
                    .stable_path()
                    .to_string_lossy()
                    .starts_with(r"\\?\Volume{")
            );
            assert_eq!(
                fs::canonicalize(directory.stable_path()).unwrap(),
                fs::canonicalize(&nested).unwrap()
            );
            assert!(fs::rename(&prepared, &moved).is_err());
            assert!(fs::rename(&nested, prepared.join("different-leaf")).is_err());
            7
        })
        .unwrap();
        assert_eq!(normal, 7);
        assert!(fs::rename(&prepared, &moved).is_ok());
    }

    #[cfg(windows)]
    #[test]
    fn verified_location_holds_image_and_ancestors_through_the_host_action() {
        let (scratch, path) = scratch();
        let selected = scratch.path().join("owned-application");
        Catalog::ensure_directory(&selected, true).unwrap();
        let app = selected.join("AIT-Pulse.exe");
        let baseline = image::synthetic_image();
        fs::write(&app, &baseline).unwrap();
        let mut catalog = Catalog::open(&path).unwrap();
        catalog.enroll("ait-pulse-control", &app, None).unwrap();

        let result = catalog
            .with_verified_location("ait-pulse-control", |directory, display| {
                assert_eq!(Path::new(display), app);
                assert!(directory.to_string_lossy().starts_with(r"\\?\Volume{"));
                assert_eq!(
                    fs::canonicalize(directory).unwrap(),
                    fs::canonicalize(&selected).unwrap()
                );
                assert!(fs::write(&app, b"changed").is_err());
                assert!(fs::remove_file(&app).is_err());
                assert!(fs::rename(&selected, scratch.path().join("owned-moved")).is_err());
                "host result"
            })
            .unwrap();
        assert_eq!(result, "host result");

        let mut changed = baseline;
        changed[511] = 1;
        fs::write(&app, changed).unwrap();
        assert_eq!(
            catalog.with_verified_location("ait-pulse-control", |_, _| panic!(
                "must never open changed location"
            )),
            Err::<(), _>(Error::ChangedExecutable)
        );
        fs::remove_file(&app).unwrap();
        assert_eq!(
            catalog.with_verified_location("ait-pulse-control", |_, _| panic!(
                "must never open missing location"
            )),
            Err::<(), _>(Error::MissingExecutable)
        );
    }

    #[test]
    fn unsupported_schema_does_not_recover_an_older_backup_over_it() {
        let (_scratch, path) = scratch();
        let mut catalog = Catalog::open(&path).unwrap();
        catalog.set_favorite("ait-pulse-control", true).unwrap();
        drop(catalog);
        let future = br#"{"schema":2,"generation":1,"entries":{}}"#;
        fs::write(&path, future).unwrap();
        assert!(matches!(
            Catalog::open(&path),
            Err(Error::UnsupportedCatalogVersion)
        ));
        assert_eq!(fs::read(&path).unwrap(), future);
    }

    #[cfg(windows)]
    #[test]
    fn enrollment_distinguishes_unknown_version_replacement_corruption_and_absence() {
        let (scratch, path) = scratch();
        let mut catalog = Catalog::open(&path).unwrap();
        catalog.set_favorite("ait-pulse-server", true).unwrap();
        assert!(catalog.registered_product_labels().is_empty());
        let app = scratch.path().join("AIT-Pulse-测试.exe");
        let original = image::synthetic_image();
        fs::write(&app, &original).unwrap();
        let selected = catalog.enroll("ait-pulse-control", &app, Some("   ")).unwrap();
        assert_eq!(selected.status, AppStatus::Registered);
        assert_eq!(selected.version, None);
        let prepared = catalog.prepare_launch("ait-pulse-control").unwrap();
        assert_eq!(prepared.confirmation().id, "ait-pulse-control");
        assert!(
            prepared
                .confirmation()
                .executable
                .ends_with("AIT-Pulse-测试.exe")
        );

        let mut modified = original.clone();
        modified[511] = 1;
        fs::write(&app, modified).unwrap();
        assert_eq!(status(&catalog, "ait-pulse-control"), AppStatus::Changed);
        assert_eq!(catalog.spawn(prepared), Err(Error::ChangedExecutable));

        let replacement = scratch.path().join("replacement.exe");
        fs::write(&app, &original).unwrap();
        fs::write(&replacement, &original).unwrap();
        fs::rename(&replacement, &app).unwrap();
        assert_eq!(status(&catalog, "ait-pulse-control"), AppStatus::Changed);
        let selected = catalog.enroll("ait-pulse-control", &app, Some("0.4.2")).unwrap();
        assert_eq!(selected.version.as_deref(), Some("0.4.2"));
        assert_eq!(selected.status, AppStatus::Registered);
        fs::remove_file(&app).unwrap();
        assert_eq!(status(&catalog, "ait-pulse-control"), AppStatus::Missing);
        assert_eq!(
            catalog.registered_product_labels(),
            vec![("ait-pulse-control", "AIT Pulse")]
        );
        let removed = catalog.forget("ait-pulse-control").unwrap();
        assert_eq!(removed.status, AppStatus::Planned);
        assert!(removed.executable.is_none());
        assert!(catalog.registered_product_labels().is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn confirmation_is_invalid_after_reenrollment_or_catalog_reopen() {
        let (scratch, path) = scratch();
        let mut catalog = Catalog::open(&path).unwrap();
        let app = scratch.path().join("AIT-Pulse.exe");
        fs::write(&app, image::synthetic_image()).unwrap();
        catalog.enroll("ait-pulse-control", &app, None).unwrap();

        let prepared = catalog.prepare_launch("ait-pulse-control").unwrap();
        catalog.enroll("ait-pulse-control", &app, None).unwrap();
        assert_eq!(catalog.spawn(prepared), Err(Error::StaleLaunch));

        let prepared = catalog.prepare_launch("ait-pulse-control").unwrap();
        drop(catalog);
        let reopened = Catalog::open(&path).unwrap();
        assert_eq!(reopened.spawn(prepared), Err(Error::StaleLaunch));
    }

    #[cfg(windows)]
    #[test]
    fn rejects_shell_names_service_worker_ineligible_files_and_exotic_paths() {
        let (scratch, path) = scratch();
        let mut catalog = Catalog::open(&path).unwrap();
        for forbidden in ["cmd.exe", "AIT-Pulse-Worker.exe"] {
            let file = scratch.path().join(forbidden);
            fs::write(&file, image::synthetic_image()).unwrap();
            assert_eq!(
                catalog.enroll("ait-pulse-server", &file, None),
                Err(Error::InvalidExecutable),
                "Expected rejection for {forbidden}"
            );
        }
        let malformed = scratch.path().join("AIT-Pulse.exe");
        fs::write(&malformed, b"local text, no code").unwrap();
        assert_eq!(
            catalog.enroll("ait-pulse-control", &malformed, None),
            Err(Error::InvalidExecutable)
        );
        for path in [
            r"\\example.invalid\share\AIT-Pulse.exe",
            r"C:\base\..\AIT-Pulse.exe",
            "AIT-Pulse.exe",
        ] {
            assert_eq!(
                catalog.enroll("ait-pulse-control", Path::new(path), None),
                Err(Error::InvalidLocalPath)
            );
        }
        assert_eq!(
            catalog.enroll("ait-pulse-control", &malformed, Some("line\nbreak")),
            Err(Error::InvalidVersion)
        );
    }

    #[cfg(windows)]
    #[test]
    fn verified_handles_block_leaf_write_and_delete_until_released() {
        let (scratch, _path) = scratch();
        let app = scratch.path().join("AIT-Pulse-Board.exe");
        fs::write(&app, image::synthetic_image()).unwrap();
        let locked = image::LockedImage::open(&app).unwrap();
        assert!(fs::write(&app, b"replacement").is_err());
        assert!(fs::remove_file(&app).is_err());
        drop(locked);
        fs::write(&app, b"replacement").unwrap();
        fs::remove_file(&app).unwrap();
    }
}
