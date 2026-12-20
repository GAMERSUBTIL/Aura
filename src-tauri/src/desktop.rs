use crate::{assistant::Assistant, voice};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Manager};

#[derive(Default)]
pub struct Desktop {
    tray: AtomicBool,
    hidden: AtomicBool,
}

fn watcher() -> bool {
    Command::new("busctl")
        .args([
            "--user",
            "--no-pager",
            "status",
            "org.kde.StatusNotifierWatcher",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}
fn restore(app: &AppHandle) {
    app.state::<Desktop>().hidden.store(false, Ordering::SeqCst);
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}
pub fn background(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        if app.state::<Desktop>().tray.load(Ordering::SeqCst) && watcher() {
            if window.hide().is_ok() {
                app.state::<Desktop>().hidden.store(true, Ordering::SeqCst);
            }
        } else {
            let _ = window.minimize();
        }
    }
}
pub fn setup(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    app.manage(Desktop::default());
    let open = MenuItem::with_id(app, "open", "Abrir Aura", true, None::<&str>)?;
    let mute = MenuItem::with_id(app, "mute", "Alternar silêncio da voz", true, None::<&str>)?;
    let quiet = MenuItem::with_id(app, "quiet", "Alternar Não perturbe", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Sair", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &mute, &quiet, &quit])?;
    let mut tray = TrayIconBuilder::with_id("aura").menu(&menu).tooltip("Aura");
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    match tray
        .on_menu_event(|app, event| match event.id.as_ref() {
            "open" => restore(app),
            "mute" | "quiet" => match voice::toggle(app, event.id.as_ref() == "quiet") {
                Ok(value) => voice::notify(if event.id.as_ref() == "quiet" {
                    if value {
                        "Não perturbe ativado"
                    } else {
                        "Não perturbe desativado"
                    }
                } else if value {
                    "Voz silenciada"
                } else {
                    "Voz ativada"
                }),
                Err(e) => {
                    voice::notify(&e);
                    app.state::<Assistant>().event(&e, "warn");
                }
            },
            "quit" => app.exit(0),
            _ => {}
        })
        .build(app)
    {
        Ok(_) => app.state::<Desktop>().tray.store(true, Ordering::SeqCst),
        Err(e) => app
            .state::<Assistant>()
            .event(&format!("Bandeja indisponível: {e}"), "warn"),
    }
    Ok(())
}
pub fn start_monitor(app: AppHandle) {
    std::thread::spawn(move || {
        let sampler = crate::MetricsSampler::default();
        let mut last = None::<std::time::Instant>;
        let mut high = 0u8;
        let mut low_reported = false;
        loop {
            std::thread::sleep(std::time::Duration::from_secs(60));
            let state = app.state::<Assistant>();
            if state.is_stopping() {
                break;
            }
            if app.state::<Desktop>().hidden.load(Ordering::SeqCst) && !watcher() {
                // A bandeja pode desaparecer durante a sessão.
                restore(&app);
            }
            let snapshot = crate::system_snapshot(&sampler);
            let low = snapshot.battery_percent.is_some_and(|p| p <= 15);
            let busy = snapshot.cpu_percent.is_some_and(|p| p >= 85.0)
                || snapshot.memory_percent.is_some_and(|p| p >= 90.0);
            high = if busy { high.saturating_add(1) } else { 0 };
            let message = if low && !low_reported {
                Some("A bateria está com carga baixa.")
            } else if high >= 3 {
                Some("O uso de recursos do sistema está elevado.")
            } else {
                None
            };
            if let Some(message) = message {
                if last.is_none_or(|t| t.elapsed().as_secs() >= 1800) {
                    voice::comment(&app, message);
                    last = Some(std::time::Instant::now());
                    if low {
                        low_reported = true;
                    }
                    high = 0;
                }
            }
            if !low {
                low_reported = false;
            }
        }
    });
}
#[tauri::command]
pub fn background_window(app: AppHandle) {
    background(&app);
}
#[tauri::command]
pub fn quit_aura(app: AppHandle) {
    app.exit(0);
}
