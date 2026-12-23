#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod confirmation_text;

#[cfg(windows)]
mod tray;
#[cfg(windows)]
mod tray_selection;

use confirmation_text::confirmation_field;
use rfd::{FileDialog, MessageButtons, MessageDialog, MessageDialogResult, MessageLevel};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf, sync::Mutex};
use tauri::{AppHandle, Manager, WebviewWindow};
use toolbox_core::{AppRow, Catalog, ExplorerHandoff, ObservedChild};

struct LocalCatalog(Mutex<Catalog>);
type UiResult<T> = Result<T, &'static str>;

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum LaunchStatus {
    Running,
    Exited,
    ObservationUnavailable,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct LaunchObservation {
    id: String,
    observation_id: u32,
    pid: u32,
    status: LaunchStatus,
    exit_code: Option<i32>,
}

struct ObservedLaunch {
    child: Option<ObservedChild>,
    observation: LaunchObservation,
}

impl ObservedLaunch {
    fn observe(&mut self) -> LaunchObservation {
        if let Some(child) = self.child.as_mut() {
            match child.try_wait() {
                Ok(Some(status)) => {
                    self.observation.status = LaunchStatus::Exited;
                    self.observation.exit_code = status.code();
                    self.child = None;
                }
                Err(_) => {
                    self.observation.status = LaunchStatus::ObservationUnavailable;
                    self.child = None;
                }
                Ok(None) => {}
            }
        }
        self.observation.clone()
    }
}

#[derive(Default)]
struct LaunchRegistry {
    last_id: u32,
    by_product: BTreeMap<String, ObservedLaunch>,
}

#[derive(Default)]
struct LocalLaunches(Mutex<LaunchRegistry>);

fn catalog_call<T>(
    app: &AppHandle,
    operation: impl FnOnce(&mut Catalog) -> UiResult<T>,
) -> UiResult<T> {
    let store = app.state::<LocalCatalog>();
    let mut guard = store.0.lock().map_err(|_| "unavailable")?;
    operation(&mut guard)
}

async fn run_local<T: Send + 'static>(
    operation: impl FnOnce() -> UiResult<T> + Send + 'static,
) -> UiResult<T> {
    tauri::async_runtime::spawn_blocking(operation)
        .await
        .map_err(|_| "unavailable")?
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum WindowAction {
    State,
    Drag,
    Minimize,
    ToggleMaximize,
    Close,
}

#[tauri::command]
fn control_window(window: WebviewWindow, action: WindowAction) -> UiResult<bool> {
    if window.label() != "main" {
        return Err("forbidden");
    }
    let result = match action {
        WindowAction::State => return window.is_maximized().map_err(|_| "unavailable"),
        WindowAction::Drag => window.start_dragging(),
        WindowAction::Minimize => window.minimize(),
        WindowAction::ToggleMaximize => {
            if window.is_maximized().map_err(|_| "unavailable")? {
                window.unmaximize()
            } else {
                window.maximize()
            }
        }
        WindowAction::Close => return window.close().map(|()| false).map_err(|_| "unavailable"),
    };
    result.map_err(|_| "unavailable")?;
    window.is_maximized().map_err(|_| "unavailable")
}

#[derive(Serialize)]
struct CatalogSnapshot {
    rows: Vec<AppRow>,
    recovered: bool,
}

#[tauri::command]
async fn runtime_diagnostics() -> UiResult<serde_json::Value> {
    run_local(|| Ok(ait_toolbox_preflight::diagnose(None).1)).await
}

#[tauri::command]
async fn catalog_snapshot(app: AppHandle) -> UiResult<CatalogSnapshot> {
    run_local(move || {
        catalog_call(&app, |catalog| {
            Ok(CatalogSnapshot {
                rows: catalog.list(),
                recovered: catalog.was_recovered(),
            })
        })
    })
    .await
}

#[tauri::command]
fn take_tray_selection(window: WebviewWindow) -> UiResult<Option<&'static str>> {
    if window.label() != "main" {
        return Err("forbidden");
    }
    #[cfg(windows)]
    let selection = tray::take_selection(window.app_handle());
    #[cfg(not(windows))]
    let selection = None;
    Ok(selection)
}

#[tauri::command]
async fn select_application(
    app: AppHandle,
    window: WebviewWindow,
    id: String,
    version: Option<String>,
) -> UiResult<Option<AppRow>> {
    run_local(move || {
        let Some(file) = FileDialog::new()
            .set_parent(&window)
            .set_title("选择已安装的程序")
            .add_filter("Windows 程序", &["exe"])
            .pick_file()
        else {
            return Ok(None);
        };
        let row = catalog_call(&app, |catalog| {
            let row = catalog
                .enroll(&id, &file, version.as_deref())
                .map_err(|_| "invalid")?;
            #[cfg(windows)]
            tray::update_registry(&app, catalog);
            Ok(row)
        })?;
        #[cfg(windows)]
        tray::refresh_menu(&app);
        Ok(Some(row))
    })
    .await
}

#[tauri::command]
async fn favorite_application(app: AppHandle, id: String, favorite: bool) -> UiResult<AppRow> {
    run_local(move || {
        catalog_call(&app, |catalog| {
            catalog
                .set_favorite(&id, favorite)
                .map_err(|_| "unavailable")
        })
    })
    .await
}

#[tauri::command]
async fn forget_application(
    app: AppHandle,
    window: WebviewWindow,
    id: String,
) -> UiResult<Option<AppRow>> {
    run_local(move || {
        let answer = MessageDialog::new()
            .set_parent(&window)
            .set_title("移除本机登记")
            .set_description("将从 Toolbox 移除此项登记。程序文件不会被删除。")
            .set_buttons(MessageButtons::YesNo)
            .show();
        if answer != MessageDialogResult::Yes {
            return Ok(None);
        }
        let row = catalog_call(&app, |catalog| {
            let row = catalog.forget(&id).map_err(|_| "unavailable")?;
            #[cfg(windows)]
            tray::update_registry(&app, catalog);
            Ok(row)
        })?;
        #[cfg(windows)]
        tray::refresh_menu(&app);
        Ok(Some(row))
    })
    .await
}

#[tauri::command]
async fn launch_application(
    app: AppHandle,
    window: WebviewWindow,
    id: String,
) -> UiResult<Option<LaunchObservation>> {
    run_local(move || {
        let prepared = catalog_call(&app, |catalog| {
            catalog.prepare_standard_launch(&id).map_err(|error| {
                if error == toolbox_core::Error::VersionRequired {
                    "invalid"
                } else {
                    "forbidden"
                }
            })
        })?;
        let confirmation = prepared.confirmation();
        let version = confirmation_field(confirmation.version.as_deref().ok_or("invalid")?);
        let description = format!(
            "{}
{}
登记版本 {version}

确认启动此程序？",
            confirmation.name,
            confirmation_field(&confirmation.executable)
        );
        let accepted = MessageDialog::new()
            .set_parent(&window)
            .set_title("确认启动已登记程序")
            .set_level(MessageLevel::Info)
            .set_description(description)
            .set_buttons(MessageButtons::YesNo)
            .show()
            == MessageDialogResult::Yes;
        if !accepted {
            return Ok(None);
        }

        let launches = app.state::<LocalLaunches>();
        let mut launches = launches.0.lock().map_err(|_| "unavailable")?;
        let observation_id = launches.last_id.checked_add(1).ok_or("unavailable")?;
        let child = catalog_call(&app, |catalog| {
            catalog
                .spawn_observed(prepared)
                .map_err(|error| match error {
                    toolbox_core::Error::LaunchUnavailable => "unavailable",
                    toolbox_core::Error::VersionRequired => "invalid",
                    _ => "forbidden",
                })
        })?;
        launches.last_id = observation_id;
        let observation = LaunchObservation {
            id: id.clone(),
            observation_id,
            pid: child.id(),
            status: LaunchStatus::Running,
            exit_code: None,
        };
        // The workbench shows the latest launch for each product. Replacing or
        // dropping its owned process handle never stops a product process.
        launches.by_product.insert(
            id,
            ObservedLaunch {
                child: Some(child),
                observation: observation.clone(),
            },
        );
        Ok(Some(observation))
    })
    .await
}

#[tauri::command]
async fn launch_observations(app: AppHandle) -> UiResult<Vec<LaunchObservation>> {
    run_local(move || {
        let launches = app.state::<LocalLaunches>();
        let mut launches = launches.0.lock().map_err(|_| "unavailable")?;
        Ok(launches
            .by_product
            .values_mut()
            .map(ObservedLaunch::observe)
            .collect())
    })
    .await
}

#[tauri::command]
async fn reveal_location(app: AppHandle, id: String) -> UiResult<ExplorerHandoff> {
    run_local(move || {
        catalog_call(&app, |catalog| {
            catalog.reveal_in_explorer(&id).map_err(|error| {
                if matches!(error, toolbox_core::Error::ExplorerUnavailable) {
                    "unavailable"
                } else {
                    "forbidden"
                }
            })
        })
    })
    .await
}

fn custom_directory() -> Result<Option<PathBuf>, std::io::Error> {
    let mut args = std::env::args_os().skip(1);
    let Some(flag) = args.next() else {
        return Ok(None);
    };
    let selected = args.next().map(PathBuf::from);
    let invalid = || {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "expected --catalog-dir <existing local folder>",
        )
    };
    if flag != "--catalog-dir" || args.next().is_some() {
        return Err(invalid());
    }
    let directory = selected
        .filter(|value| value.is_absolute())
        .ok_or_else(invalid)?;
    if directory.to_string_lossy().starts_with(r"\\") {
        return Err(invalid());
    }
    Ok(Some(directory))
}

fn main() {
    let directory = match custom_directory() {
        Ok(directory) => directory,
        Err(error) => {
            eprintln!("{error}");
            return;
        }
    };
    let result = tauri::Builder::default()
        .setup(move |app| {
            let root = match &directory {
                Some(selected) => selected.clone(),
                None => app.path().app_local_data_dir()?,
            };
            Catalog::ensure_directory(&root, directory.is_none())?;
            let catalog = Catalog::open(root.join("openastronautics-toolbox-catalog.json"))?;
            #[cfg(windows)]
            let products = catalog.registered_product_labels();
            app.manage(LocalCatalog(Mutex::new(catalog)));
            app.manage(LocalLaunches::default());
            #[cfg(windows)]
            tray::install(app.handle(), products);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            control_window,
            catalog_snapshot,
            take_tray_selection,
            runtime_diagnostics,
            select_application,
            favorite_application,
            forget_application,
            launch_application,
            launch_observations,
            reveal_location
        ])
        .run(tauri::generate_context!());
    if result.is_err() {
        eprintln!(
            "AIT Toolbox failed to start. Run ait-toolbox-preflight.exe for local diagnostics."
        );
    }
}
