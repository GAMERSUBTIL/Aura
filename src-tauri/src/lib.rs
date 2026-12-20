mod assistant;
mod desktop;
mod local_model;
mod schedules;
mod storage;
mod voice;

use serde::Serialize;
use std::collections::HashMap;
use std::ffi::CString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use tauri::{Manager, State};

#[derive(Default)]
struct MetricsSampler {
    previous_cpu: Mutex<Option<(u64, u64)>>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct SystemSnapshot {
    cpu_percent: Option<f64>,
    memory_percent: Option<f64>,
    memory_used_mb: Option<u64>,
    memory_total_mb: Option<u64>,
    storage_percent: Option<f64>,
    battery_percent: Option<u8>,
    wifi_enabled: Option<bool>,
    wifi_name: Option<String>,
    wifi_interface: Option<String>,
    audio_percent: Option<f64>,
    audio_muted: Option<bool>,
    brightness_percent: Option<u8>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AppEntry {
    id: String,
    name: String,
    icon: Option<String>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct WifiEntry {
    name: String,
    uuid: String,
}

fn read_cpu_counters() -> Option<(u64, u64)> {
    let content = fs::read_to_string("/proc/stat").ok()?;
    let line = content.lines().find(|line| line.starts_with("cpu "))?;
    let values: Vec<u64> = line
        .split_whitespace()
        .skip(1)
        .filter_map(|value| value.parse().ok())
        .collect();
    if values.len() < 4 {
        return None;
    }
    let total = values.iter().copied().sum();
    let idle = values[3] + values.get(4).copied().unwrap_or(0);
    Some((total, idle))
}

fn cpu_usage(sampler: &MetricsSampler) -> Option<f64> {
    let current = read_cpu_counters()?;
    let mut previous = sampler
        .previous_cpu
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let result = (*previous).and_then(|(old_total, old_idle)| {
        let total_delta = current.0.checked_sub(old_total)?;
        let idle_delta = current.1.checked_sub(old_idle)?;
        if total_delta == 0 {
            None
        } else {
            Some((1.0 - idle_delta as f64 / total_delta as f64).clamp(0.0, 1.0) * 100.0)
        }
    });
    *previous = Some(current);
    Some(result.unwrap_or(0.0))
}

fn memory_usage() -> Option<(f64, u64, u64)> {
    let content = fs::read_to_string("/proc/meminfo").ok()?;
    let mut values = HashMap::new();
    for line in content.lines() {
        let (key, raw) = line.split_once(':')?;
        if matches!(key, "MemTotal" | "MemAvailable") {
            let kb = raw.split_whitespace().next()?.parse::<u64>().ok()?;
            values.insert(key, kb);
        }
    }
    let total = *values.get("MemTotal")?;
    let available = *values.get("MemAvailable")?;
    if total == 0 {
        return None;
    }
    let used = total.saturating_sub(available);
    Some((
        used as f64 / total as f64 * 100.0,
        used / 1024,
        total / 1024,
    ))
}

fn storage_usage() -> Option<f64> {
    let path = CString::new("/").ok()?;
    let mut stats = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // statvfs initializes the output structure when it returns successfully.
    let result = unsafe { libc::statvfs(path.as_ptr(), stats.as_mut_ptr()) };
    if result != 0 {
        return None;
    }
    let stats = unsafe { stats.assume_init() };
    let total = (stats.f_blocks as u128).checked_mul(stats.f_frsize as u128)?;
    let free = (stats.f_bavail as u128).checked_mul(stats.f_frsize as u128)?;
    if total == 0 {
        return None;
    }
    Some(((total.saturating_sub(free)) as f64 / total as f64 * 100.0).clamp(0.0, 100.0))
}

fn battery_percent() -> Option<u8> {
    for entry in fs::read_dir("/sys/class/power_supply").ok()?.flatten() {
        let path = entry.path();
        if fs::read_to_string(path.join("type"))
            .ok()
            .is_some_and(|kind| kind.trim() == "Battery")
        {
            if let Ok(capacity) = fs::read_to_string(path.join("capacity")) {
                return capacity.trim().parse().ok();
            }
        }
    }
    None
}

fn wifi_interface() -> Option<String> {
    let entries = fs::read_dir("/sys/class/net").ok()?;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with("wl") || entry.path().join("wireless").exists() {
            return Some(name);
        }
    }
    None
}

fn executable_exists(program: &str) -> bool {
    std::env::var_os("PATH")
        .into_iter()
        .flat_map(|paths| std::env::split_paths(&paths).collect::<Vec<_>>())
        .any(|path| path.join(program).is_file())
}

fn run_output(program: &str, args: &[&str]) -> Result<String, String> {
    let output = Command::new(program)
        .args(args)
        .env("LC_ALL", "C")
        .output()
        .map_err(|error| format!("Não foi possível executar {program}: {error}"))?;
    if !output.status.success() {
        let error = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if error.is_empty() {
            format!("{program} terminou com erro.")
        } else {
            error
        });
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn audio_state() -> (Option<f64>, Option<bool>) {
    if executable_exists("wpctl") {
        if let Ok(output) = run_output("wpctl", &["get-volume", "@DEFAULT_AUDIO_SINK@"]) {
            let volume = output
                .split_whitespace()
                .find_map(|part| part.parse::<f64>().ok())
                .map(|value| (value * 100.0).clamp(0.0, 100.0));
            return (volume, Some(output.contains("MUTED")));
        }
    }
    if executable_exists("pactl") {
        if let Ok(output) = run_output("pactl", &["get-sink-volume", "@DEFAULT_SINK@"]) {
            let volume = output
                .split_whitespace()
                .find_map(|part| part.strip_suffix('%')?.parse::<f64>().ok())
                .map(|value| value.clamp(0.0, 100.0));
            let muted = run_output("pactl", &["get-sink-mute", "@DEFAULT_SINK@"])
                .ok()
                .map(|value| value.ends_with("yes"));
            return (volume, muted);
        }
    }
    (None, None)
}

fn brightness_percent() -> Option<u8> {
    let current = run_output("brightnessctl", &["get"])
        .ok()?
        .parse::<u64>()
        .ok()?;
    let maximum = run_output("brightnessctl", &["max"])
        .ok()?
        .parse::<u64>()
        .ok()?;
    if maximum == 0 {
        return None;
    }
    Some(((current as f64 / maximum as f64 * 100.0).round() as u8).min(100))
}

fn split_nmcli_fields(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut current = String::new();
    let mut escaped = false;
    for character in line.chars() {
        if escaped {
            current.push(character);
            escaped = false;
        } else if character == '\\' {
            escaped = true;
        } else if character == ':' {
            fields.push(std::mem::take(&mut current));
        } else {
            current.push(character);
        }
    }
    if escaped {
        current.push('\\');
    }
    fields.push(current);
    fields
}

fn wifi_state() -> (Option<bool>, Option<String>) {
    if !executable_exists("nmcli") {
        return (None, None);
    }
    let enabled = run_output("nmcli", &["radio", "wifi"])
        .ok()
        .map(|value| value.eq_ignore_ascii_case("enabled"));
    let active = run_output(
        "nmcli",
        &[
            "--terse",
            "--escape",
            "yes",
            "--fields",
            "NAME,TYPE",
            "connection",
            "show",
            "--active",
        ],
    )
    .ok();
    let name = active.and_then(|output| {
        output
            .lines()
            .filter_map(|line| {
                let fields = split_nmcli_fields(line);
                (fields.len() >= 2 && fields[1].contains("wireless")).then(|| fields[0].clone())
            })
            .next()
    });
    (enabled, name)
}

fn system_snapshot(sampler: &MetricsSampler) -> SystemSnapshot {
    let (memory_percent, memory_used_mb, memory_total_mb) = match memory_usage() {
        Some((percent, used, total)) => (Some(percent), Some(used), Some(total)),
        None => (None, None, None),
    };
    let (wifi_enabled, wifi_name) = wifi_state();
    let (audio_percent, audio_muted) = audio_state();
    SystemSnapshot {
        cpu_percent: cpu_usage(sampler),
        memory_percent,
        memory_used_mb,
        memory_total_mb,
        storage_percent: storage_usage(),
        battery_percent: battery_percent(),
        wifi_enabled,
        wifi_name,
        wifi_interface: wifi_interface(),
        audio_percent,
        audio_muted,
        brightness_percent: brightness_percent(),
    }
}

fn desktop_dirs() -> Vec<PathBuf> {
    let mut dirs = vec![
        PathBuf::from("/usr/share/applications"),
        PathBuf::from("/usr/local/share/applications"),
    ];
    if let Some(home) = std::env::var_os("HOME") {
        dirs.push(PathBuf::from(home).join(".local/share/applications"));
    }
    dirs
}

fn parse_desktop_app(path: &Path) -> Option<AppEntry> {
    let contents = fs::read_to_string(path).ok()?;
    let mut in_entry = false;
    let mut name: Option<String> = None;
    let mut icon: Option<String> = None;
    let mut hidden = false;
    let mut app_type = false;
    for line in contents.lines().map(str::trim) {
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
        } else if in_entry {
            if line == "Type=Application" {
                app_type = true;
            }
            if let Some(value) = line.strip_prefix("Name=") {
                name = Some(value.to_string());
            }
            if let Some(value) = line.strip_prefix("Icon=") {
                icon = Some(value.to_string());
            }
            if line == "NoDisplay=true" || line == "Hidden=true" {
                hidden = true;
            }
        }
    }
    if hidden || !app_type {
        return None;
    }
    let name = name.filter(|value| !value.trim().is_empty())?;
    let id = path.file_name()?.to_string_lossy().to_string();
    Some(AppEntry { id, name, icon })
}

fn scan_applications() -> Vec<AppEntry> {
    let mut applications: Vec<AppEntry> = desktop_dirs()
        .into_iter()
        .flat_map(|dir| {
            fs::read_dir(dir)
                .into_iter()
                .flatten()
                .flatten()
                .filter_map(|entry| {
                    let path = entry.path();
                    (path
                        .extension()
                        .is_some_and(|extension| extension == "desktop"))
                    .then(|| parse_desktop_app(&path))
                    .flatten()
                })
                .collect::<Vec<_>>()
        })
        .collect();
    applications.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    applications.dedup_by(|a, b| a.id == b.id);
    applications
}

#[tauri::command]
fn get_system_snapshot(sampler: State<'_, MetricsSampler>) -> SystemSnapshot {
    system_snapshot(&sampler)
}

#[tauri::command]
fn list_applications() -> Vec<AppEntry> {
    scan_applications()
}

#[tauri::command]
fn launch_application(id: String) -> Result<(), String> {
    if id.contains('/') || id.contains('\\') || !id.ends_with(".desktop") {
        return Err("Identificador de aplicativo inválido.".to_string());
    }
    let path = desktop_dirs()
        .into_iter()
        .map(|dir| dir.join(&id))
        .find(|path| path.is_file())
        .ok_or_else(|| "O aplicativo não está mais instalado.".to_string())?;
    if !parse_desktop_app(&path).is_some() {
        return Err("Este aplicativo não pode ser iniciado pelo Aura.".to_string());
    }
    if !executable_exists("gio") {
        return Err("O comando gio não está disponível nesta sessão Linux.".to_string());
    }
    let status = Command::new("gio")
        .arg("launch")
        .arg(path)
        .status()
        .map_err(|error| format!("Não foi possível iniciar o aplicativo: {error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err("O ambiente gráfico recusou a abertura do aplicativo.".to_string())
    }
}

#[tauri::command]
fn set_volume(percent: u8) -> Result<(), String> {
    let value = percent.min(100).to_string();
    if executable_exists("wpctl") {
        return run_output(
            "wpctl",
            &["set-volume", "@DEFAULT_AUDIO_SINK@", &format!("{value}%")],
        )
        .map(|_| ());
    }
    if executable_exists("pactl") {
        return run_output(
            "pactl",
            &["set-sink-volume", "@DEFAULT_SINK@", &format!("{value}%")],
        )
        .map(|_| ());
    }
    Err("Nenhum controlador de áudio compatível foi encontrado.".to_string())
}

#[tauri::command]
fn set_mute(muted: bool) -> Result<(), String> {
    let value = if muted { "1" } else { "0" };
    if executable_exists("wpctl") {
        return run_output("wpctl", &["set-mute", "@DEFAULT_AUDIO_SINK@", value]).map(|_| ());
    }
    if executable_exists("pactl") {
        return run_output("pactl", &["set-sink-mute", "@DEFAULT_SINK@", value]).map(|_| ());
    }
    Err("Nenhum controlador de áudio compatível foi encontrado.".to_string())
}

#[tauri::command]
fn set_brightness(percent: u8) -> Result<(), String> {
    if !executable_exists("brightnessctl") {
        return Err("brightnessctl não está instalado.".to_string());
    }
    run_output(
        "brightnessctl",
        &["set", &format!("{}%", percent.clamp(1, 100))],
    )
    .map(|_| ())
}

#[tauri::command]
fn set_wifi_enabled(enabled: bool) -> Result<(), String> {
    if !executable_exists("nmcli") {
        return Err("NetworkManager (nmcli) não está disponível.".to_string());
    }
    run_output(
        "nmcli",
        &["radio", "wifi", if enabled { "on" } else { "off" }],
    )
    .map(|_| ())
}

fn saved_wireless_connections() -> Result<Vec<WifiEntry>, String> {
    if !executable_exists("nmcli") {
        return Err("NetworkManager (nmcli) não está disponível.".to_string());
    }
    let output = run_output(
        "nmcli",
        &[
            "--terse",
            "--escape",
            "yes",
            "--fields",
            "NAME,UUID,TYPE",
            "connection",
            "show",
        ],
    )?;
    Ok(output
        .lines()
        .filter_map(|line| {
            let fields = split_nmcli_fields(line);
            if fields.len() >= 3
                && fields[2].contains("wireless")
                && !fields[0].is_empty()
                && !fields[1].is_empty()
            {
                Some(WifiEntry {
                    name: fields[0].clone(),
                    uuid: fields[1].clone(),
                })
            } else {
                None
            }
        })
        .collect())
}

#[tauri::command]
fn list_saved_wifi() -> Result<Vec<WifiEntry>, String> {
    saved_wireless_connections()
}

#[tauri::command]
fn connect_saved_wifi(uuid: String) -> Result<(), String> {
    let connections = saved_wireless_connections()?;
    if !connections.iter().any(|connection| connection.uuid == uuid) {
        return Err("A rede não faz parte dos perfis Wi-Fi salvos.".to_string());
    }
    run_output("nmcli", &["connection", "up", "uuid", &uuid]).map(|_| ())
}

pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            let directory = app.path().app_data_dir()?;
            let state = assistant::Assistant::open(&directory).map_err(std::io::Error::other)?;
            schedules::init(&state).map_err(std::io::Error::other)?;
            app.manage(state);
            app.manage(voice::Voice::default());
            app.state::<voice::Voice>().start(app.handle().clone());
            desktop::setup(app.handle())?;
            desktop::start_monitor(app.handle().clone());
            assistant::start_scheduler(app.handle().clone());
            Ok(())
        })
        .manage(MetricsSampler::default())
        .invoke_handler(tauri::generate_handler![
            get_system_snapshot,
            list_applications,
            launch_application,
            set_volume,
            set_mute,
            set_brightness,
            set_wifi_enabled,
            list_saved_wifi,
            connect_saved_wifi,
            assistant::assistant_settings,
            assistant::configure_model,
            assistant::start_model,
            assistant::stop_model,
            assistant::cancel_chat,
            assistant::send_chat,
            assistant::chat_history,
            assistant::clear_chat,
            assistant::list_memories,
            assistant::update_memory,
            assistant::delete_memory,
            assistant::set_automatic_memory,
            assistant::execute_proposal,
            assistant::add_project,
            assistant::list_projects,
            assistant::remove_project,
            assistant::refresh_project,
            assistant::save_routine,
            assistant::list_routines,
            assistant::set_routine_enabled,
            assistant::delete_routine,
            assistant::assistant_events,
            schedules::list_schedules,
            schedules::create_schedule,
            schedules::cancel_schedule,
            schedules::edit_schedule,
            voice::voice_status,
            voice::save_voice,
            voice::stop_voice,
            voice::test_voice,
            desktop::background_window,
            desktop::quit_aura
        ])
        .build(tauri::generate_context!())
        .expect("falha ao iniciar Aura")
        .run(|app, event| {
            if let tauri::RunEvent::WindowEvent {
                label,
                event: tauri::WindowEvent::CloseRequested { api, .. },
                ..
            } = &event
            {
                if label == "main" {
                    api.prevent_close();
                    desktop::background(app);
                }
            }
            if matches!(event, tauri::RunEvent::Exit) {
                app.state::<voice::Voice>().shutdown();
                app.state::<assistant::Assistant>().shutdown();
            }
        });
}
