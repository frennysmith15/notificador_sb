#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod analisis;
mod db;
mod outlook;
mod sanitizer;
mod watcher;

use std::path::Path;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    dotenvy::dotenv().ok();
    let base_datos = db::BaseDatos::inicializar("sb_monitor.db")?;
    let carpeta_pdfs = Path::new("pdfs_sb");

    if let Err(e) = watcher::ejecutar_watcher(&base_datos, carpeta_pdfs) {
        base_datos.registrar_bitacora(
            "ERROR",
            "SISTEMA",
            None,
            &format!("Fallo crítico durante la ejecución del watcher: {e}"),
        );
        return Err(e);
    }

    Ok(())
}
