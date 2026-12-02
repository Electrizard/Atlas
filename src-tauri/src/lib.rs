use std::{fs, path::PathBuf, sync::Mutex};

use rusqlite::Connection;
use serde::Serialize;
use tauri::{Manager, State};

struct AppDatabase(Result<Mutex<Connection>, String>);

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AppStatus {
    app_name: &'static str,
    database: &'static str,
    schema_version: u32,
}

fn initialize_database(app_data_dir: PathBuf) -> Result<Connection, String> {
    fs::create_dir_all(&app_data_dir)
        .map_err(|_| "Atlas could not prepare its local application data directory.".to_string())?;

    let database_path = app_data_dir.join("atlas.sqlite3");
    let mut connection = Connection::open(database_path)
        .map_err(|_| "Atlas could not open its local database.".to_string())?;
    connection
        .pragma_update(None, "journal_mode", "WAL")
        .map_err(|_| "Atlas could not configure its local database.".to_string())?;
    connection
        .pragma_update(None, "foreign_keys", "ON")
        .map_err(|_| "Atlas could not configure its local database.".to_string())?;

    connection
        .execute_batch(
            "CREATE TABLE IF NOT EXISTS schema_migrations (
                version INTEGER PRIMARY KEY,
                applied_at_unix INTEGER NOT NULL
            );",
        )
        .map_err(|_| "Atlas could not prepare its local database.".to_string())?;

    let current_version: u32 = connection
        .query_row(
            "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
            [],
            |row| row.get(0),
        )
        .map_err(|_| "Atlas could not read its local database version.".to_string())?;

    if current_version < 1 {
        let transaction = connection
            .transaction()
            .map_err(|_| "Atlas could not update its local database.".to_string())?;
        transaction
            .execute_batch(
                "CREATE TABLE app_settings (
                    key TEXT PRIMARY KEY NOT NULL,
                    value TEXT NOT NULL,
                    updated_at_unix INTEGER NOT NULL DEFAULT (unixepoch())
                );
                INSERT INTO schema_migrations (version, applied_at_unix)
                VALUES (1, unixepoch());",
            )
            .map_err(|_| "Atlas could not create its initial database schema.".to_string())?;
        transaction
            .commit()
            .map_err(|_| "Atlas could not save its initial database schema.".to_string())?;
    }

    Ok(connection)
}

#[tauri::command]
fn get_app_status(database: State<'_, AppDatabase>) -> Result<AppStatus, String> {
    let connection = database
        .0
        .as_ref()
        .map_err(Clone::clone)?
        .lock()
        .map_err(|_| "Atlas's local database is temporarily unavailable.".to_string())?;
    let schema_version = connection
        .query_row(
            "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
            [],
            |row| row.get::<_, u32>(0),
        )
        .map_err(|_| "Atlas could not read its local database status.".to_string())?;

    Ok(AppStatus {
        app_name: "Atlas",
        database: "ready",
        schema_version,
    })
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            let app_data_dir = app.path().app_data_dir()?;
            let database = initialize_database(app_data_dir).map_err(|error| {
                eprintln!("Atlas database initialization failed: {error}");
                error
            });
            app.manage(AppDatabase(database.map(Mutex::new)));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![get_app_status])
        .run(tauri::generate_context!())
        .expect("Atlas failed to start");
}
