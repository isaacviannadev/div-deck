//! Deck firmware updates over USB. The app ships the full firmware images (bootloader + partitions
//! + app, flashed at 0x0) that live in docs/firmware, named `DIVDeck<Model>_firmware_<version>_completo.bin`.
//! A deck whose HELLO reports an older version gets "update available"; the update closes the
//! deck's session, flashes the image with espflash and lets the scanner pick the deck up again.

use espflash::{
    connection::{Connection, ResetAfterOperation, ResetBeforeOperation},
    flasher::Flasher,
    target::ProgressCallbacks,
};
use serde::Serialize;
use serialport::{FlowControl, SerialPortType, UsbPortInfo};
use std::{
    path::PathBuf,
    sync::{atomic::{AtomicBool, Ordering}, OnceLock},
    thread,
    time::Duration,
};
use tauri::{path::BaseDirectory, AppHandle, Emitter, Manager};

#[derive(Clone, Debug)]
struct Bundled {
    model: &'static str,
    version: String,
    path: PathBuf,
}

static BUNDLED: OnceLock<Vec<Bundled>> = OnceLock::new();
static FLASHING: AtomicBool = AtomicBool::new(false);

fn model_of(prefix: &str) -> Option<&'static str> {
    match prefix {
        "DIVDeckMX" => Some("mx"),
        "DIVDeckTouch" => Some("pro"),
        "DIVDeckPro43" | "DIVDeckPro" => Some("pro43"),
        _ => None,
    }
}

/// "DIVDeckMX_firmware_1.2.5_completo.bin" -> ("mx", "1.2.5")
fn parse_name(name: &str) -> Option<(&'static str, String)> {
    let stem = name.strip_suffix(".bin")?;
    let mut parts = stem.split('_');
    let model = model_of(parts.next()?)?;
    if parts.next()? != "firmware" {
        return None;
    }
    let version = parts.next()?.to_string();
    version.chars().next()?.is_ascii_digit().then_some((model, version))
}

fn bundled(app: &AppHandle) -> &'static [Bundled] {
    BUNDLED.get_or_init(|| {
        let mut v: Vec<Bundled> = vec![];
        let Ok(dir) = app.path().resolve("firmware", BaseDirectory::Resource) else { return v };
        let Ok(rd) = std::fs::read_dir(&dir) else { return v };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if let Some((model, version)) = parse_name(&name) {
                // keep the newest image per model
                if let Some(b) = v.iter_mut().find(|b| b.model == model) {
                    if newer(&version, &b.version) {
                        *b = Bundled { model, version, path: e.path() };
                    }
                } else {
                    v.push(Bundled { model, version, path: e.path() });
                }
            }
        }
        crate::log(format!("bundled firmware: {:?}", v.iter().map(|b| (b.model, b.version.as_str())).collect::<Vec<_>>()));
        v
    })
}

fn nums(v: &str) -> Vec<u32> {
    v.split('.').map(|p| p.chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse().unwrap_or(0)).collect()
}

/// a > b, comparing dotted numbers ("dev" counts as 0)
pub fn newer(a: &str, b: &str) -> bool {
    let (x, y) = (nums(a), nums(b));
    for i in 0..x.len().max(y.len()) {
        let (p, q) = (x.get(i).copied().unwrap_or(0), y.get(i).copied().unwrap_or(0));
        if p != q {
            return p > q;
        }
    }
    false
}

/// Firmware version the app can install on this model, if it ships one.
pub fn latest(app: &AppHandle, model: &str) -> Option<String> {
    bundled(app).iter().find(|b| b.model == model).map(|b| b.version.clone())
}

#[derive(Clone, Serialize)]
struct Progress {
    deck: String,
    /// "preparing" | "writing" | "verifying" | "restarting" | "done" | "error"
    stage: &'static str,
    pct: u8,
    message: Option<String>,
}

fn emit(app: &AppHandle, deck: &str, stage: &'static str, pct: u8, message: Option<String>) {
    let _ = app.emit("deck://firmware", Progress { deck: deck.to_string(), stage, pct, message });
}

struct Cb<'a> {
    app: &'a AppHandle,
    deck: &'a str,
    total: usize,
    last: u8,
}

impl ProgressCallbacks for Cb<'_> {
    fn init(&mut self, _addr: u32, total: usize) {
        self.total = total.max(1);
        emit(self.app, self.deck, "writing", 0, None);
    }
    fn update(&mut self, current: usize) {
        let pct = ((current * 100) / self.total).min(100) as u8;
        if pct != self.last {
            self.last = pct;
            emit(self.app, self.deck, "writing", pct, None);
        }
    }
    fn verifying(&mut self) {
        emit(self.app, self.deck, "verifying", 100, None);
    }
    fn finish(&mut self, _skipped: bool) {}
}

fn usb_info(port: &str) -> UsbPortInfo {
    serialport::available_ports()
        .ok()
        .and_then(|ps| ps.into_iter().find(|p| p.port_name == port))
        .and_then(|p| match p.port_type {
            SerialPortType::UsbPort(u) => Some(u),
            _ => None,
        })
        .unwrap_or(UsbPortInfo {
            vid: 0,
            pid: 0,
            serial_number: None,
            manufacturer: None,
            product: None,
        })
}

fn flash(app: &AppHandle, deck: &str, port: &str, image: &[u8]) -> Result<(), String> {
    let info = usb_info(port);
    let native = info.vid == 0x303A; // ESP32-S3 USB-Serial-JTAG: no DTR/RTS bridge
    let serial = serialport::new(port, 115_200)
        .flow_control(FlowControl::None)
        .open_native()
        .map_err(|e| format!("não abriu a porta {port}: {e}"))?;
    let before = if native { ResetBeforeOperation::UsbReset } else { ResetBeforeOperation::DefaultReset };
    let conn = Connection::new(serial, info, ResetAfterOperation::HardReset, before, 115_200);
    let mut flasher = Flasher::connect(conn, true, true, false, None, if native { None } else { Some(460_800) })
        .map_err(|e| format!("o deck não entrou no modo de gravação: {e}"))?;
    let chip = flasher.chip();
    crate::log(format!("firmware: {deck} is a {chip} on {port}, writing {} bytes", image.len()));
    let mut cb = Cb { app, deck, total: 1, last: 255 };
    flasher.write_bin_to_flash(0, image, &mut cb).map_err(|e| format!("falha ao gravar: {e}"))?;
    emit(app, deck, "restarting", 100, None);
    flasher.connection().reset_after(true, chip).map_err(|e| format!("falha ao reiniciar: {e}"))?;
    Ok(())
}

/// Flash the bundled firmware onto a connected deck. Progress comes as `deck://firmware` events.
#[tauri::command]
pub async fn firmware_update(app: AppHandle, deck: String) -> Result<String, String> {
    let st = app.state::<crate::AppState>();
    let decks = st.decks.clone();
    let Some(link) = decks.info(&deck) else { return Err("O deck não está conectado.".into()) };
    let Some(img) = bundled(&app).iter().find(|b| b.model == link.model).cloned() else {
        return Err("Esta versão do app não traz firmware para este deck.".into());
    };
    if newer(&link.firmware, &img.version) {
        return Err(format!("O deck já tem o firmware {}, mais novo que o {} deste app.", link.firmware, img.version));
    }
    if FLASHING.swap(true, Ordering::SeqCst) {
        return Err("Já tem uma atualização de firmware em andamento.".into());
    }
    let res = tauri::async_runtime::spawn_blocking(move || {
        emit(&app, &deck, "preparing", 0, None);
        let image = std::fs::read(&img.path).map_err(|e| format!("não leu {}: {e}", img.path.display()))?;
        crate::log(format!("firmware: updating {deck} {} -> {}", link.firmware, img.version));
        decks.take_port(&deck, &link.port);
        let r = flash(&app, &deck, &link.port, &image);
        // give the deck time to boot before the scanner probes its port again
        thread::sleep(Duration::from_millis(1500));
        decks.release_port(&link.port);
        match &r {
            Ok(()) => {
                crate::log(format!("firmware: {deck} now on {}", img.version));
                emit(&app, &deck, "done", 100, None);
            }
            Err(e) => {
                crate::log(format!("firmware: {deck} failed: {e}"));
                emit(&app, &deck, "error", 0, Some(e.clone()));
            }
        }
        r.map(|_| img.version.clone())
    })
    .await
    .map_err(|e| e.to_string())
    .and_then(|r| r);
    FLASHING.store(false, Ordering::SeqCst);
    res
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names_and_versions() {
        assert_eq!(parse_name("DIVDeckMX_firmware_1.2.5_completo.bin"), Some(("mx", "1.2.5".into())));
        assert_eq!(parse_name("DIVDeckTouch_firmware_0.7.6_completo.bin"), Some(("pro", "0.7.6".into())));
        assert_eq!(parse_name("DIVDeckPro43_firmware_0.1.0_completo.bin"), Some(("pro43", "0.1.0".into())));
        assert_eq!(parse_name("notes.txt"), None);
        assert!(newer("1.2.5", "1.0.0") && newer("1.10.0", "1.9.9") && newer("0.7.6", "dev"));
        assert!(!newer("1.2.5", "1.2.5") && !newer("0.7.5", "0.7.6"));
    }
}
