//! Installed applications (for the "open app" action and per-app profiles) and their icons.

use base64::Engine;
use serde::Serialize;
use std::{
    collections::hash_map::DefaultHasher,
    fs,
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    pub name: String,
    pub path: String,
    pub bundle_id: Option<String>,
    /// Path of the .icns file, if the bundle has one (newer apps may only ship Assets.car).
    pub icon: Option<String>,
}

#[cfg(not(windows))]
fn read_app(path: &Path) -> Option<AppInfo> {
    let name = path.file_stem()?.to_string_lossy().to_string();
    let plist = plist::Value::from_file(path.join("Contents/Info.plist")).ok();
    let dict = plist.as_ref().and_then(|v| v.as_dictionary());
    let get = |k: &str| dict.and_then(|d| d.get(k)).and_then(|v| v.as_string()).map(str::to_string);
    let icon = get("CFBundleIconFile").and_then(|f| {
        let f = if f.ends_with(".icns") { f } else { format!("{f}.icns") };
        let p = path.join("Contents/Resources").join(f);
        p.exists().then(|| p.to_string_lossy().to_string())
    });
    Some(AppInfo { name, path: path.to_string_lossy().to_string(), bundle_id: get("CFBundleIdentifier"), icon })
}

#[cfg(not(windows))]
fn scan(dir: &Path, depth: u8, out: &mut Vec<AppInfo>) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let p = e.path();
        if p.extension().is_some_and(|x| x == "app") {
            if let Some(a) = read_app(&p) {
                out.push(a);
            }
        } else if depth > 0 && p.is_dir() {
            scan(&p, depth - 1, out); // e.g. /Applications/Utilities, vendor folders
        }
    }
}

#[cfg(not(windows))]
pub fn list() -> Vec<AppInfo> {
    let mut roots: Vec<PathBuf> = vec!["/Applications".into(), "/System/Applications".into()];
    if let Some(home) = std::env::var_os("HOME") {
        roots.push(PathBuf::from(home).join("Applications"));
    }
    let mut out = vec![];
    for r in &roots {
        scan(r, 1, &mut out);
    }
    if let Some(f) = read_app(Path::new("/System/Library/CoreServices/Finder.app")) {
        out.push(f);
    }
    out.sort_by_key(|a| a.name.to_lowercase());
    out.dedup_by(|a, b| a.path == b.path);
    out
}

/// Windows: Start-menu shortcuts. `bundle_id` holds the target exe name (e.g. "Code"),
/// which is what the frontmost-app watcher reports, so profiles can link to it.
#[cfg(windows)]
pub fn list() -> Vec<AppInfo> {
    fn scan_lnk(dir: &Path, depth: u8, out: &mut Vec<AppInfo>) {
        let Ok(entries) = fs::read_dir(dir) else { return };
        for e in entries.flatten() {
            let p = e.path();
            if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")) {
                let name = p.file_stem().unwrap_or_default().to_string_lossy().to_string();
                let lower = name.to_lowercase();
                if lower.contains("uninstall") || lower.contains("desinstal") {
                    continue;
                }
                let target = lnk::ShellLink::open(&p, lnk::encoding::WINDOWS_1252)
                    .ok()
                    .and_then(|l| l.link_target());
                let exe = target
                    .as_deref()
                    .map(Path::new)
                    .filter(|t| t.extension().is_some_and(|x| x.eq_ignore_ascii_case("exe")))
                    .and_then(|t| t.file_stem())
                    .map(|s| s.to_string_lossy().to_string());
                // icon: from the program the shortcut opens (else the shortcut itself), see icon_data_url
                let icon = target.filter(|t| Path::new(t).exists()).unwrap_or_else(|| p.to_string_lossy().to_string());
                out.push(AppInfo { name, path: p.to_string_lossy().to_string(), bundle_id: exe, icon: Some(icon) });
            } else if depth > 0 && p.is_dir() {
                scan_lnk(&p, depth - 1, out);
            }
        }
    }
    // scanning + PowerShell takes a second or two: keep the list for a minute
    static CACHE: std::sync::Mutex<Option<(std::time::Instant, Vec<AppInfo>)>> = std::sync::Mutex::new(None);
    if let Some((at, v)) = CACHE.lock().unwrap().as_ref() {
        if at.elapsed() < std::time::Duration::from_secs(60) {
            return v.clone();
        }
    }
    let mut out = vec![];
    for var in ["ProgramData", "APPDATA"] {
        if let Some(base) = std::env::var_os(var) {
            scan_lnk(&PathBuf::from(base).join("Microsoft/Windows/Start Menu/Programs"), 2, &mut out);
        }
    }
    out.extend(store_apps());
    out.sort_by_key(|a| a.name.to_lowercase());
    out.dedup_by(|a, b| a.name.eq_ignore_ascii_case(&b.name));
    *CACHE.lock().unwrap() = Some((std::time::Instant::now(), out.clone()));
    out
}

/// Windows: Microsoft Store / built-in apps (Calculator, Photos, Settings, WhatsApp…) have no
/// .lnk in the Start menu. Get-StartApps lists them with their AppID; they open through
/// "shell:AppsFolder\<AppID>". `bundle_id` is the exe from the package manifest
/// (e.g. "CalculatorApp"), which is what the frontmost-app watcher reports.
#[cfg(windows)]
fn store_apps() -> Vec<AppInfo> {
    use std::os::windows::process::CommandExt;
    const PS: &str = r#"$ErrorActionPreference='SilentlyContinue'
[Console]::OutputEncoding=[Text.Encoding]::UTF8
$pk=@{}; Get-AppxPackage | ForEach-Object { $pk[$_.PackageFamilyName]=$_.InstallLocation }
$list=@(Get-StartApps | Where-Object { $_.AppID -like '*!*' } | ForEach-Object {
  $fam,$aid = $_.AppID -split '!',2; $exe=$null; $loc=$pk[$fam]
  if ($loc) {
    [xml]$m = Get-Content -LiteralPath (Join-Path $loc 'AppxManifest.xml')
    $a = @($m.Package.Applications.Application) | Where-Object { $_.Id -eq $aid } | Select-Object -First 1
    if ($a.Executable) { $exe=[IO.Path]::GetFileNameWithoutExtension($a.Executable) }
    # the app-list logo: Assets\X.png exists as X.targetsize-48.png, X.scale-200.png...
    $lg = $a.VisualElements.Square44x44Logo
    if ($lg) {
      $f = Join-Path $loc $lg; $d = Split-Path $f; $st = [IO.Path]::GetFileNameWithoutExtension($f)
      $c = @(Get-ChildItem -LiteralPath $d -Filter "$st*.png" -ErrorAction SilentlyContinue)
      $pick = ($c | Where-Object { $_.Name -like '*targetsize-48_altform-unplated*' } | Select-Object -First 1)
      if (-not $pick) { $pick = ($c | Where-Object { $_.Name -like '*targetsize-48*' } | Select-Object -First 1) }
      if (-not $pick) { $pick = ($c | Where-Object { $_.Name -like '*scale-200*' } | Select-Object -First 1) }
      if (-not $pick) { $pick = ($c | Select-Object -First 1) }
      if ($pick) { $logo = $pick.FullName }
    }
  }
  [pscustomobject]@{n=$_.Name; id=$_.AppID; exe=$exe; logo=$logo}
})
ConvertTo-Json -InputObject $list -Compress"#;
    #[derive(serde::Deserialize)]
    struct Row {
        n: String,
        id: String,
        exe: Option<String>,
        logo: Option<String>,
    }
    let out = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", PS])
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .output();
    let Ok(out) = out else { return vec![] };
    let rows: Vec<Row> = serde_json::from_slice(&out.stdout).unwrap_or_default();
    rows.into_iter()
        .filter(|r| !r.n.is_empty())
        .map(|r| AppInfo {
            name: r.n,
            path: format!("shell:AppsFolder\\{}", r.id),
            // "ApplicationFrameHost"-style hosts are not useful ids
            bundle_id: r.exe.filter(|e| !e.is_empty()),
            icon: r.logo.filter(|l| !l.is_empty()),
        })
        .collect()
}

/// Windows: an app's icon as a PNG data URL. `src` is a Store app's logo (a PNG, used as is) or a
/// program / shortcut, whose icon PowerShell extracts once into the cache (64 px).
#[cfg(windows)]
pub fn icon_data_url(src: &str, cache_dir: &Path) -> Option<String> {
    use std::os::windows::process::CommandExt;
    let bytes = if src.to_lowercase().ends_with(".png") {
        fs::read(src).ok()?
    } else {
        let mut h = DefaultHasher::new();
        src.hash(&mut h);
        let png = cache_dir.join(format!("{:016x}.png", h.finish()));
        if !png.exists() {
            fs::create_dir_all(cache_dir).ok()?;
            let ps = r#"param($src, $out)
Add-Type -AssemblyName System.Drawing
$i = [System.Drawing.Icon]::ExtractAssociatedIcon($src)
if (-not $i) { exit 1 }
$b = $i.ToBitmap(); $o = New-Object System.Drawing.Bitmap 64, 64
$g = [System.Drawing.Graphics]::FromImage($o)
$g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
$g.DrawImage($b, 0, 0, 64, 64); $o.Save($out, [System.Drawing.Imaging.ImageFormat]::Png)"#;
            let script = format!("& {{ {ps} }} '{}' '{}'", src.replace('\'', "''"), png.to_string_lossy().replace('\'', "''"));
            let ok = Command::new("powershell.exe")
                .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", &script])
                .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false);
            if !ok || !png.exists() {
                return None;
            }
        }
        fs::read(png).ok()?
    };
    Some(format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes)))
}

/// Convert an .icns to a 64 px PNG (cached) and return it as a data URL.
#[cfg(not(windows))]
pub fn icon_data_url(icns: &str, cache_dir: &Path) -> Option<String> {
    let mut h = DefaultHasher::new();
    icns.hash(&mut h);
    let png = cache_dir.join(format!("{:016x}.png", h.finish()));
    if !png.exists() {
        fs::create_dir_all(cache_dir).ok()?;
        let ok = Command::new("/usr/bin/sips")
            .args(["-s", "format", "png", "-Z", "64", icns, "--out"])
            .arg(&png)
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        if !ok {
            return None;
        }
    }
    let bytes = fs::read(png).ok()?;
    Some(format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes)))
}

/// (bundle id, name) of the frontmost application. Must run on the main thread.
#[cfg(target_os = "macos")]
pub fn frontmost_app() -> Option<(String, String)> {
    use objc2_app_kit::NSWorkspace;
    let ws = NSWorkspace::sharedWorkspace();
    let app = ws.frontmostApplication()?;
    let bid = app.bundleIdentifier().map(|s| s.to_string()).unwrap_or_default();
    let name = app.localizedName().map(|s| s.to_string()).unwrap_or_default();
    Some((bid, name))
}

/// Windows: exe name (without .exe) of the foreground window's process, used as both id and name.
#[cfg(windows)]
pub fn frontmost_app() -> Option<(String, String)> {
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION},
        UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId},
    };
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len);
        CloseHandle(h);
        if ok == 0 {
            return None;
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        let mut stem = Path::new(&path).file_stem()?.to_string_lossy().to_string();
        // Store apps (Calculator…) live inside an ApplicationFrameHost window: report the app
        // whose window is inside it instead
        if stem.eq_ignore_ascii_case("ApplicationFrameHost") {
            if let Some(inner) = hosted_app(hwnd, pid) {
                stem = inner;
            }
        }
        Some((stem.clone(), stem))
    }
}

#[cfg(windows)]
unsafe fn exe_stem(pid: u32) -> Option<String> {
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION},
    };
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len);
        CloseHandle(h);
        if ok == 0 {
            return None;
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        Some(Path::new(&path).file_stem()?.to_string_lossy().to_string())
    }
}

/// The process of the first child window of `frame` that belongs to another process.
#[cfg(windows)]
unsafe fn hosted_app(frame: windows_sys::Win32::Foundation::HWND, frame_pid: u32) -> Option<String> {
    use windows_sys::Win32::{
        Foundation::{HWND, LPARAM},
        UI::WindowsAndMessaging::{EnumChildWindows, GetWindowThreadProcessId},
    };
    struct Find {
        frame_pid: u32,
        found: u32,
    }
    unsafe extern "system" fn each(child: HWND, lp: LPARAM) -> windows_sys::core::BOOL {
        let f = unsafe { &mut *(lp as *mut Find) };
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(child, &mut pid) };
        if pid != 0 && pid != f.frame_pid {
            f.found = pid;
            return 0; // stop
        }
        1
    }
    let mut f = Find { frame_pid, found: 0 };
    unsafe { EnumChildWindows(frame, Some(each), &mut f as *mut Find as LPARAM) };
    if f.found == 0 {
        return None;
    }
    unsafe { exe_stem(f.found) }
}

#[cfg(not(any(target_os = "macos", windows)))]
pub fn frontmost_app() -> Option<(String, String)> {
    None
}
