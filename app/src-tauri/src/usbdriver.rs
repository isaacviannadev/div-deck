//! Windows: the DIV Deck MX's ESP32 DevKit talks through a CP2102 USB-serial chip, and Windows 10
//! often has no driver for it (the deck never shows up). The app ships the Silicon Labs driver
//! (resources/drivers/cp210x) and installs it with one admin prompt. The installer tries too; this
//! is the check that always runs: a CP210x plugged in without a working driver -> the window offers
//! "Instalar driver".
//! Other systems: nothing to do (macOS and Linux have the driver built in).

use serde::Serialize;
use tauri::AppHandle;

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DriverState {
    /// a CP210x is plugged in and has no working driver
    pub missing: bool,
}

#[cfg(windows)]
fn powershell(script: &str) -> Option<String> {
    use std::os::windows::process::CommandExt;
    let out = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", script])
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .output()
        .ok()?;
    Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// A CP210x (VID 10C4) is present with an error status (= no driver).
#[cfg(windows)]
fn missing_now() -> bool {
    let s = "Get-PnpDevice -PresentOnly -ErrorAction SilentlyContinue | Where-Object { $_.InstanceId -like 'USB\\VID_10C4&PID_EA6*' -and $_.Status -ne 'OK' } | Measure-Object | ForEach-Object { $_.Count }";
    powershell(s).and_then(|c| c.parse::<u32>().ok()).is_some_and(|n| n > 0)
}
#[cfg(not(windows))]
fn missing_now() -> bool {
    false
}

#[tauri::command]
pub async fn usb_driver_state() -> DriverState {
    let missing = tauri::async_runtime::spawn_blocking(missing_now).await.unwrap_or(false);
    DriverState { missing }
}

/// Installs the bundled driver (Windows asks for admin once) and reports whether the deck's chip has a
/// working driver afterwards.
#[tauri::command]
pub async fn usb_driver_install(app: AppHandle) -> Result<DriverState, String> {
    #[cfg(windows)]
    {
        use tauri::{path::BaseDirectory, Manager};
        let inf = app
            .path()
            .resolve("drivers/cp210x/silabser.inf", BaseDirectory::Resource)
            .map_err(|e| e.to_string())?;
        if !inf.exists() {
            return Err(format!("driver não encontrado em {}", inf.display()));
        }
        let inf = inf.to_string_lossy().replace('\'', "''");
        crate::log(format!("usb driver: installing {inf}"));
        let script = format!(
            "$p = Start-Process -FilePath \"$env:WINDIR\\System32\\pnputil.exe\" -ArgumentList '/add-driver','\"{inf}\"','/install' -Verb RunAs -WindowStyle Hidden -Wait -PassThru; $p.ExitCode"
        );
        let code = tauri::async_runtime::spawn_blocking(move || powershell(&script)).await.map_err(|e| e.to_string())?;
        crate::log(format!("usb driver: pnputil exit {code:?}"));
        std::thread::sleep(std::time::Duration::from_secs(2));
        let missing = tauri::async_runtime::spawn_blocking(missing_now).await.unwrap_or(false);
        if code.as_deref().unwrap_or("").is_empty() {
            return Err("A instalação foi cancelada.".into());
        }
        Ok(DriverState { missing })
    }
    #[cfg(not(windows))]
    {
        let _ = app;
        Ok(DriverState { missing: false })
    }
}
