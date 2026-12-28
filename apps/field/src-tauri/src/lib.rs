#![forbid(unsafe_code)]

mod commands;
pub mod error;
pub mod sale;
pub mod secrets;
pub mod session;

use std::sync::Arc;

use tauri::{Emitter, Manager};

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            let handle = app.handle().clone();
            let status = Arc::new(move |s| {
                // Fails only while the window closes.
                let _ = handle.emit("sync-status", s);
            });
            let dir = app.path().app_local_data_dir()?;
            let keystore = Arc::new(secrets::OsKeystore::default());
            app.manage(Arc::new(session::App::new(&dir, keystore, status)));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::start,
            commands::sign_in,
            commands::sign_out,
            commands::sync_status,
            commands::waiting_days,
            commands::sync_now,
            commands::scan,
            commands::search_catalog,
            commands::search_customers,
            commands::customer,
            commands::warehouses,
            commands::quote_order,
            commands::quote_sale,
            commands::complete_sale,
            commands::settle_record,
            commands::receipt,
            commands::save_record,
            commands::retry_record,
            commands::discard_record,
            commands::record,
            commands::records,
            commands::refused_records,
            commands::list_tills,
            commands::register_till,
            commands::use_till,
            commands::release_till,
        ])
        .run(tauri::generate_context!())
        .expect("the window could not be opened");
}
