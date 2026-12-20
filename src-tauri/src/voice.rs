use crate::assistant::Assistant;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Manager, State};

#[derive(Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct VoiceConfig {
    pub executable: String,
    pub model: String,
    pub volume: u8,
    pub speed: u8,
    pub muted: bool,
    pub dnd: bool,
    pub dnd_manual: bool,
    pub dnd_start: String,
    pub dnd_end: String,
}
impl Default for VoiceConfig {
    fn default() -> Self {
        Self {
            executable: String::new(),
            model: String::new(),
            volume: 80,
            speed: 100,
            muted: true,
            dnd: false,
            dnd_manual: false,
            dnd_start: "22:00".into(),
            dnd_end: "08:00".into(),
        }
    }
}
fn minutes(s: &str) -> Option<u16> {
    let (h, m) = s.split_once(':')?;
    let (h, m) = (h.parse::<u16>().ok()?, m.parse::<u16>().ok()?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}
fn now_minutes() -> u16 {
    unsafe {
        let t = libc::time(std::ptr::null_mut());
        let mut tm = std::mem::MaybeUninit::<libc::tm>::uninit();
        if libc::localtime_r(&t, tm.as_mut_ptr()).is_null() {
            return 0;
        }
        let tm = tm.assume_init();
        (tm.tm_hour * 60 + tm.tm_min) as u16
    }
}
fn quiet(config: &VoiceConfig) -> bool {
    if config.dnd_manual {
        return true;
    }
    if !config.dnd {
        return false;
    }
    let (Some(start), Some(end)) = (minutes(&config.dnd_start), minutes(&config.dnd_end)) else {
        return false;
    };
    let now = now_minutes();
    if start == end {
        true
    } else if start < end {
        now >= start && now < end
    } else {
        now >= start || now < end
    }
}
struct Job {
    text: String,
    config: VoiceConfig,
    priority: u8,
    automatic: bool,
}
#[derive(Default)]
struct Queue {
    jobs: VecDeque<Job>,
    active: Option<(u8, bool)>,
    generation: u64,
    stopped: bool,
    error: Option<String>,
}
#[derive(Clone, Default)]
pub struct Voice {
    shared: Arc<(Mutex<Queue>, Condvar)>,
}
impl Voice {
    pub fn start(&self, app: AppHandle) {
        let voice = self.clone();
        std::thread::spawn(move || loop {
            let (lock, wake) = &*voice.shared;
            let mut q = lock.lock().unwrap_or_else(|e| e.into_inner());
            while q.jobs.is_empty() && !q.stopped {
                q = wake.wait(q).unwrap_or_else(|e| e.into_inner());
            }
            if q.stopped {
                break;
            }
            let job = q.jobs.pop_front().unwrap();
            q.active = Some((job.priority, job.automatic));
            let generation = q.generation;
            drop(q);
            let result = play(&job, || {
                let q = lock.lock().unwrap_or_else(|e| e.into_inner());
                q.stopped || q.generation != generation
            });
            let mut q = lock.lock().unwrap_or_else(|e| e.into_inner());
            q.active = None;
            if let Err(error) = result {
                q.error = Some(error.clone());
                drop(q);
                app.state::<Assistant>()
                    .event(&format!("Voz indisponível: {error}"), "warn");
            }
        });
    }
    fn enqueue(&self, job: Job) {
        let (lock, wake) = &*self.shared;
        let mut q = lock.lock().unwrap_or_else(|e| e.into_inner());
        if q.stopped {
            return;
        }
        if q.active
            .is_some_and(|(priority, _)| job.priority > priority)
        {
            q.generation += 1;
            q.jobs.retain(|j| j.priority >= job.priority);
        }
        let at = q
            .jobs
            .iter()
            .position(|j| j.priority < job.priority)
            .unwrap_or(q.jobs.len());
        if q.jobs.len() >= 12 {
            q.jobs.pop_back();
        }
        let at = at.min(q.jobs.len());
        q.jobs.insert(at, job);
        q.error = None;
        wake.notify_one();
    }
    pub fn stop(&self, automatic_only: bool) {
        let (lock, wake) = &*self.shared;
        let mut q = lock.lock().unwrap_or_else(|e| e.into_inner());
        if automatic_only {
            q.jobs.retain(|j| !j.automatic);
            if q.active.is_some_and(|(_, automatic)| automatic) {
                q.generation += 1;
            }
        } else {
            q.jobs.clear();
            q.generation += 1;
        }
        wake.notify_all();
    }
    pub fn shutdown(&self) {
        let (lock, wake) = &*self.shared;
        let mut q = lock.lock().unwrap_or_else(|e| e.into_inner());
        q.stopped = true;
        q.jobs.clear();
        q.generation += 1;
        wake.notify_all();
    }
}
fn wait_child(mut child: Child, cancelled: &impl Fn() -> bool) -> Result<bool, String> {
    loop {
        if cancelled() {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(false);
        }
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            return if status.success() {
                Ok(true)
            } else {
                Err(format!("Processo terminou com {status}."))
            };
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}
fn play(job: &Job, cancelled: impl Fn() -> bool) -> Result<(), String> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "aura-voice-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    use std::os::unix::fs::DirBuilderExt;
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&dir)
        .map_err(|e| e.to_string())?;
    let result = (|| {
        let wav = dir.join("speech.wav");
        let mut child = Command::new(&job.config.executable)
            .arg("-m")
            .arg(&job.config.model)
            .arg("-f")
            .arg(&wav)
            .arg("--volume")
            .arg(format!("{:.2}", job.config.volume as f64 / 100.0))
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Não foi possível iniciar Piper: {e}"))?;
        let input = job.text.replace(['\n', '\r'], " ");
        if let Some(mut stdin) = child.stdin.take() {
            if let Err(e) = writeln!(stdin, "{input}") {
                let _ = child.kill();
                let _ = child.wait();
                return Err(e.to_string());
            }
        }
        if !wait_child(child, &cancelled)? {
            return Ok(());
        }
        if job.config.speed != 100 {
            let mut bytes = fs::read(&wav).map_err(|e| e.to_string())?;
            if bytes.len() >= 36 && &bytes[0..4] == b"RIFF" && &bytes[12..16] == b"fmt " {
                for offset in [24usize, 28] {
                    let original =
                        u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap());
                    let adjusted = (original as u64 * job.config.speed as u64 / 100) as u32;
                    bytes[offset..offset + 4].copy_from_slice(&adjusted.to_le_bytes());
                }
                fs::write(&wav, bytes).map_err(|e| e.to_string())?;
            }
        }
        let child = ["pw-play", "paplay"]
            .iter()
            .find_map(|player| {
                Command::new(player)
                    .arg(&wav)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .ok()
            })
            .ok_or("Instale pw-play ou paplay para reproduzir áudio.")?;
        wait_child(child, &cancelled).map(|_| ())
    })();
    let _ = fs::remove_dir_all(dir);
    result
}
pub fn config(state: &Assistant) -> Result<VoiceConfig, String> {
    Ok(state
        .setting("voice")?
        .and_then(|v| serde_json::from_str(&v).ok())
        .unwrap_or_default())
}
pub fn announce(app: &AppHandle, text: &str, automatic: bool) {
    let state = app.state::<Assistant>();
    let Ok(config) = config(&state) else {
        return;
    };
    if config.muted
        || (automatic && quiet(&config))
        || config.executable.is_empty()
        || config.model.is_empty()
    {
        return;
    }
    app.state::<Voice>().enqueue(Job {
        text: text.chars().take(4000).collect(),
        config,
        priority: if automatic { 2 } else { 1 },
        automatic,
    });
}
pub fn comment(app: &AppHandle, text: &str) {
    let Ok(config) = config(&app.state::<Assistant>()) else {
        return;
    };
    if config.muted || quiet(&config) || config.executable.is_empty() || config.model.is_empty() {
        return;
    }
    app.state::<Voice>().enqueue(Job {
        text: text.into(),
        config,
        priority: 0,
        automatic: true,
    });
}
pub fn notify(text: &str) {
    let text = text.to_string();
    std::thread::spawn(move || {
        let _ = Command::new("notify-send")
            .arg("--app-name=Aura")
            .arg("--")
            .arg("Aura")
            .arg(text)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    });
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceStatus {
    config: VoiceConfig,
    speaking: bool,
    quiet: bool,
    error: Option<String>,
}
#[tauri::command]
pub fn voice_status(
    state: State<'_, Assistant>,
    voice: State<'_, Voice>,
) -> Result<VoiceStatus, String> {
    let q = voice.shared.0.lock().unwrap_or_else(|e| e.into_inner());
    let config = config(&state)?;
    Ok(VoiceStatus {
        quiet: quiet(&config),
        config,
        speaking: q.active.is_some(),
        error: q.error.clone(),
    })
}
#[tauri::command]
pub fn save_voice(
    state: State<'_, Assistant>,
    voice: State<'_, Voice>,
    config: VoiceConfig,
) -> Result<(), String> {
    if config.volume > 100
        || !(70..=150).contains(&config.speed)
        || minutes(&config.dnd_start).is_none()
        || minutes(&config.dnd_end).is_none()
    {
        return Err("Volume, velocidade ou horário inválido.".into());
    }
    if !config.executable.is_empty()
        && (!Path::new(&config.executable).is_absolute()
            || !Path::new(&config.executable).is_file())
    {
        return Err("Informe o caminho absoluto do executável Piper.".into());
    }
    if !config.model.is_empty()
        && (!Path::new(&config.model).is_absolute()
            || !Path::new(&config.model).is_file()
            || Path::new(&config.model)
                .extension()
                .and_then(|s| s.to_str())
                != Some("onnx")
            || !Path::new(&format!("{}.json", config.model)).is_file())
    {
        return Err("Selecione o modelo .onnx e mantenha o .onnx.json ao lado.".into());
    }
    if !config.muted && (config.executable.is_empty() || config.model.is_empty()) {
        return Err("Configure Piper e a voz antes de ativar a fala.".into());
    }
    state.set_setting(
        "voice",
        &serde_json::to_string(&config).map_err(|e| e.to_string())?,
    )?;
    if config.muted {
        voice.stop(false);
    } else if quiet(&config) {
        voice.stop(true);
    }
    Ok(())
}
#[tauri::command]
pub fn stop_voice(voice: State<'_, Voice>) {
    voice.stop(false);
}
#[tauri::command]
pub fn test_voice(app: AppHandle) -> Result<(), String> {
    let config = config(&app.state::<Assistant>())?;
    if config.executable.is_empty() || config.model.is_empty() {
        return Err("Salve os caminhos do Piper e da voz primeiro.".into());
    }
    app.state::<Voice>().enqueue(Job {
        text: "Olá. Aqui é o Aura. A voz local está pronta.".into(),
        config,
        priority: 3,
        automatic: false,
    });
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clock_validation() {
        assert_eq!(minutes("23:59"), Some(1439));
        assert_eq!(minutes("24:00"), None);
    }
}

pub fn toggle(app: &AppHandle, dnd: bool) -> Result<bool, String> {
    let state = app.state::<Assistant>();
    let mut config = config(&state)?;
    if dnd {
        config.dnd_manual = !config.dnd_manual;
    } else {
        config.muted = !config.muted;
    }
    if !dnd && !config.muted && (config.executable.is_empty() || config.model.is_empty()) {
        return Err("Configure a voz antes de ativá-la.".into());
    }
    state.set_setting(
        "voice",
        &serde_json::to_string(&config).map_err(|e| e.to_string())?,
    )?;
    if config.muted {
        app.state::<Voice>().stop(false);
    } else if dnd && quiet(&config) {
        app.state::<Voice>().stop(true);
    }
    Ok(if dnd { config.dnd_manual } else { config.muted })
}

pub fn enforce_quiet(app: &AppHandle) {
    if config(&app.state::<Assistant>()).is_ok_and(|c| c.muted || quiet(&c)) {
        app.state::<Voice>().stop(true);
    }
}
