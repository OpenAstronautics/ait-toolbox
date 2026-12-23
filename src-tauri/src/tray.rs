use crate::tray_selection::{RegisteredProduct, TraySelection, product_menu_id};
use std::sync::Mutex;
use tauri::{
    AppHandle, Emitter, EventTarget, Manager,
    menu::{Menu, MenuItem, Submenu},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
};
use toolbox_core::Catalog;

const TRAY_ID: &str = "ait-toolbox.tray";
const OPEN: &str = "ait-toolbox.tray.open";
const PRODUCTS: &str = "ait-toolbox.tray.registered";
const EXIT: &str = "ait-toolbox.tray.exit";
const MAIN: &str = "main";
const SELECTION_EVENT: &str = "ait-toolbox-tray-selection";

struct State(Mutex<TraySelection>);

pub(crate) fn install(app: &AppHandle, products: Vec<RegisteredProduct>) {
    let mut selection = TraySelection::default();
    selection.replace_products(products);
    app.manage(State(Mutex::new(selection)));
    if build(app).is_err() {
        eprintln!("AIT Toolbox could not initialize the notification area.");
    }
}

fn build(app: &AppHandle) -> tauri::Result<()> {
    let products = registered_products(app);
    let menu = build_menu(app, &products)?;
    let icon = app
        .default_window_icon()
        .ok_or_else(|| tauri::Error::AssetNotFound("Toolbox window icon".into()))?;
    TrayIconBuilder::with_id(TRAY_ID)
        .icon(icon.clone())
        .tooltip("AIT Toolbox")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            OPEN => reveal_main(app),
            EXIT => app.exit(0),
            id => {
                if with_selection(app, |state| state.queue_menu_selection(id)) == Some(true) {
                    reveal_main(app);
                    let _ = app.emit_to(EventTarget::webview_window(MAIN), SELECTION_EVENT, ());
                }
            }
        })
        .on_tray_icon_event(|tray, event| {
            if matches!(
                event,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
            ) {
                reveal_main(tray.app_handle());
            }
        })
        .build(app)?;
    Ok(())
}

fn build_menu(app: &AppHandle, products: &[RegisteredProduct]) -> tauri::Result<Menu<tauri::Wry>> {
    let open = MenuItem::with_id(app, OPEN, "打开 Toolbox", true, None::<&str>)?;
    let registered = Submenu::with_id(app, PRODUCTS, "已登记产品", !products.is_empty())?;
    for &(id, name) in products {
        let item = MenuItem::with_id(app, product_menu_id(id), name, true, None::<&str>)?;
        registered.append(&item)?;
    }
    let exit = MenuItem::with_id(app, EXIT, "退出", true, None::<&str>)?;
    Menu::with_items(app, &[&open, &registered, &exit])
}

fn reveal_main(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(MAIN) {
        let _ = window.show();
        if window.is_minimized().unwrap_or(false) {
            let _ = window.unminimize();
        }
        let _ = window.set_focus();
    }
}

fn with_selection<T>(
    app: &AppHandle,
    operation: impl FnOnce(&mut TraySelection) -> T,
) -> Option<T> {
    let state = app.try_state::<State>()?;
    let mut guard = state.0.lock().ok()?;
    Some(operation(&mut guard))
}

fn registered_products(app: &AppHandle) -> Vec<RegisteredProduct> {
    with_selection(app, |state| state.products().to_vec()).unwrap_or_default()
}

/// Publish while the caller still holds the catalog lock to preserve durable mutation order.
pub(crate) fn update_registry(app: &AppHandle, catalog: &Catalog) {
    let _ = with_selection(app, |state| {
        state.replace_products(catalog.registered_product_labels());
    });
}

/// Read the latest projection when this callback reaches the native menu owner thread.
pub(crate) fn refresh_menu(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(tray) = handle.tray_by_id(TRAY_ID) {
            let products = registered_products(&handle);
            let result = build_menu(&handle, &products).and_then(|menu| tray.set_menu(Some(menu)));
            if result.is_err() {
                eprintln!("AIT Toolbox could not refresh the notification area menu.");
            }
        }
    });
}

pub(crate) fn take_selection(app: &AppHandle) -> Option<&'static str> {
    with_selection(app, TraySelection::take).flatten()
}
