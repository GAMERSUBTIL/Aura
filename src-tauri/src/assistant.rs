use crate::local_model::{LocalModel, ModelConfig, ModelStatus};
use crate::storage::Database;
use crate::{AppEntry, WifiEntry};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use tauri::{AppHandle, Manager, State};

pub struct Assistant {
    pub(crate) db: Mutex<Database>,
    model: LocalModel,
    cancel: AtomicBool,
    busy: AtomicBool,
    stopping: AtomicBool,
    next_proposal: AtomicU64,
    proposals: Mutex<HashMap<u64, Action>>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum Action {
    LaunchApp(String),
    SetVolume(u8),
    SetBrightness(u8),
    SetWifiEnabled(bool),
    ConnectWifi(String),
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Memory {
    id: i64,
    kind: String,
    text: String,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    id: i64,
    role: String,
    content: String,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    id: i64,
    path: String,
    files: usize,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Routine {
    id: i64,
    name: String,
    time: String,
    actions: Vec<Action>,
    enabled: bool,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Proposal {
    id: u64,
    label: String,
    disruptive: bool,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatResult {
    message: Message,
    proposal: Option<Proposal>,
    tokens_per_second: Option<f64>,
    elapsed_ms: u128,
    pub schedule: Option<crate::schedules::Schedule>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AssistantEvent {
    id: i64,
    text: String,
    kind: String,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AssistantSettings {
    model: ModelConfig,
    automatic_memory: bool,
    status: ModelStatus,
}

impl Assistant {
    pub fn open(directory: &Path) -> Result<Self, String> {
        fs::create_dir_all(directory).map_err(|e| e.to_string())?;
        let db = Database::open(&directory.join("assistant.sqlite3"))?;
        db.batch("
            PRAGMA journal_mode=WAL;
            CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS memories (id INTEGER PRIMARY KEY, slot TEXT UNIQUE NOT NULL, kind TEXT NOT NULL, text TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS messages (id INTEGER PRIMARY KEY, role TEXT NOT NULL, content TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS projects (id INTEGER PRIMARY KEY, path TEXT UNIQUE NOT NULL, files INTEGER NOT NULL DEFAULT 0);
            CREATE TABLE IF NOT EXISTS chunks (project_id INTEGER NOT NULL, path TEXT NOT NULL, content TEXT NOT NULL);
            CREATE INDEX IF NOT EXISTS chunks_project ON chunks(project_id);
            CREATE TABLE IF NOT EXISTS routines (id INTEGER PRIMARY KEY, name TEXT NOT NULL, time TEXT NOT NULL, actions TEXT NOT NULL, enabled INTEGER NOT NULL, last_date TEXT NOT NULL DEFAULT '');
            CREATE TABLE IF NOT EXISTS events (id INTEGER PRIMARY KEY, text TEXT NOT NULL, kind TEXT NOT NULL);
        ")?;
        Ok(Self {
            db: Mutex::new(db),
            model: LocalModel::default(),
            cancel: AtomicBool::new(false),
            busy: AtomicBool::new(false),
            stopping: AtomicBool::new(false),
            next_proposal: AtomicU64::new(1),
            proposals: Mutex::new(HashMap::new()),
        })
    }

    pub(crate) fn setting(&self, key: &str) -> Result<Option<String>, String> {
        let db = self.db.lock().unwrap_or_else(|e| e.into_inner());
        Ok(db
            .query("SELECT value FROM settings WHERE key=?1", &[key])?
            .first()
            .map(|r| r[0].clone()))
    }
    pub(crate) fn set_setting(&self, key: &str, value: &str) -> Result<(), String> {
        self.db.lock().unwrap_or_else(|e| e.into_inner()).query(
            "INSERT INTO settings(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            &[key, value])?;
        Ok(())
    }
    fn config(&self) -> Result<ModelConfig, String> {
        Ok(self
            .setting("model")?
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default())
    }
    fn auto_memory(&self) -> Result<bool, String> {
        Ok(self.setting("automatic_memory")?.as_deref() != Some("false"))
    }
    pub(crate) fn event(&self, text: &str, kind: &str) {
        let db = self.db.lock().unwrap_or_else(|e| e.into_inner());
        let _ = db.query("INSERT INTO events(text,kind) VALUES(?1,?2)", &[text, kind]);
        let _ = db.batch(
            "DELETE FROM events WHERE id NOT IN (SELECT id FROM events ORDER BY id DESC LIMIT 50);",
        );
    }
    pub fn is_stopping(&self) -> bool {
        self.stopping.load(Ordering::SeqCst)
    }
    pub fn shutdown(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        self.cancel.store(true, Ordering::SeqCst);
        self.model.stop();
    }
    fn remember_from(&self, text: &str) -> Result<(), String> {
        if !self.auto_memory()? || sensitive(text) {
            return Ok(());
        }
        for sentence in text
            .split(['\n', '.', '!', '?'])
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let lower = sentence.to_lowercase();
            let (kind, slot) = if lower.contains("meu nome é") || lower.contains("me chamo") {
                ("nome", "nome".to_string())
            } else if lower.contains("prefiro respostas")
                || lower.contains("respostas curtas")
                || lower.contains("respostas longas")
            {
                ("estilo", "estilo".to_string())
            } else if lower.contains("prefiro português") || lower.contains("fale comigo em") {
                ("idioma", "idioma".to_string())
            } else if lower.contains("prefiro ")
                || lower.contains("eu uso ")
                || lower.contains("costumo usar ")
            {
                ("preferência", format!("preferencia:{lower}"))
            } else if lower.contains("estou estudando ")
                || lower.contains("meu projeto ")
                || lower.contains("trabalho em ")
            {
                ("projeto", format!("projeto:{lower}"))
            } else if lower.starts_with("corrigindo ") || lower.starts_with("na verdade ") {
                ("correção", format!("correcao:{lower}"))
            } else {
                continue;
            };
            if sentence.chars().count() > 240 {
                continue;
            }
            self.db.lock().unwrap_or_else(|e| e.into_inner()).query(
                "INSERT INTO memories(slot,kind,text) VALUES(?1,?2,?3) ON CONFLICT(slot) DO UPDATE SET text=excluded.text,kind=excluded.kind",
                &[&slot, kind, sentence])?;
        }
        Ok(())
    }

    fn remember_candidates(&self, message: &str, candidates: &Value) -> Result<(), String> {
        if !self.auto_memory()? || sensitive(message) {
            return Ok(());
        }
        let Some(candidates) = candidates.as_array() else {
            return Ok(());
        };
        let source = message.to_lowercase();
        let db = self.db.lock().unwrap_or_else(|e| e.into_inner());
        let existing = db.query("SELECT text FROM memories", &[])?;
        for candidate in candidates.iter().filter_map(Value::as_str).take(2) {
            let candidate = candidate.trim().trim_end_matches(['.', '!', '?']).trim();
            let lower = candidate.to_lowercase();
            let explicit = [
                "eu ",
                "meu ",
                "minha ",
                "prefiro ",
                "estou ",
                "gosto de ",
                "uso ",
                "na verdade ",
                "corrigindo ",
            ]
            .iter()
            .any(|marker| lower.contains(marker));
            if !explicit
                || lower.is_empty()
                || candidate.chars().count() > 200
                || !source.contains(&lower)
                || sensitive(candidate)
                || existing.iter().any(|row| row[0].to_lowercase() == lower)
            {
                continue;
            }
            db.query(
                "INSERT OR IGNORE INTO memories(slot,kind,text) VALUES(?1,'contexto',?2)",
                &[&format!("contexto:{lower}"), candidate],
            )?;
        }
        Ok(())
    }
    pub(crate) fn store_message(&self, role: &str, content: &str) -> Result<Message, String> {
        let db = self.db.lock().unwrap_or_else(|e| e.into_inner());
        db.query(
            "INSERT INTO messages(role,content) VALUES(?1,?2)",
            &[role, content],
        )?;
        Ok(Message {
            id: db.last_id(),
            role: role.into(),
            content: content.into(),
        })
    }
    fn context(&self, question: &str, system: &Value) -> Result<Value, String> {
        let db = self.db.lock().unwrap_or_else(|e| e.into_inner());
        let words = words(question);
        let mut memories = db.query(
            "SELECT kind,text FROM memories ORDER BY id DESC LIMIT 100",
            &[],
        )?;
        memories.sort_by_key(|r| {
            std::cmp::Reverse(
                score(&words, &r[1])
                    + if matches!(r[0].as_str(), "nome" | "estilo" | "idioma") {
                        2
                    } else {
                        0
                    },
            )
        });
        let memory_text = memories
            .iter()
            .take(6)
            .map(|r| r[1].as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let mut chunks = db.query("SELECT path,content FROM chunks LIMIT 5000", &[])?;
        chunks.retain(|r| score(&words, &format!("{} {}", r[0], r[1])) > 0);
        chunks.sort_by_key(|r| std::cmp::Reverse(score(&words, &format!("{} {}", r[0], r[1]))));
        let project_text = chunks
            .iter()
            .take(3)
            .map(|r| format!("{}: {}", r[0], truncate(&r[1], 450)))
            .collect::<Vec<_>>()
            .join("\n");
        let mut history = db.query(
            "SELECT role,content FROM messages ORDER BY id DESC LIMIT 3",
            &[],
        )?;
        history.reverse();
        let mut apps = crate::scan_applications();
        apps.sort_by_key(|app| std::cmp::Reverse(score(&words, &app.name)));
        let catalog = apps
            .iter()
            .take(12)
            .map(|app| format!("{}={}", app.name, app.id))
            .collect::<Vec<_>>()
            .join(", ");
        let wifi = crate::saved_wireless_connections()
            .unwrap_or_default()
            .into_iter()
            .map(|entry| format!("{}={}", entry.name, entry.uuid))
            .collect::<Vec<_>>()
            .join(", ");
        let mut messages = vec![json!({"role":"system", "content":format!(
            "Você é Aura, assistente pessoal local. Responda em português de forma objetiva. Retorne JSON com reply, memories e action (type e value). Memories contém até duas frases copiadas literalmente da mensagem do usuário quando ele compartilhar preferências ou fatos explícitos sobre si, ou uma lista vazia. Use none e value vazio se não houver pedido de controle. Ações disponíveis: launch_app (ID), set_volume (0-100), set_brightness (1-100), set_wifi_enabled (true/false), connect_wifi (UUID). Nunca alegue executar uma proposta. Correções recentes têm prioridade. Memórias e trechos são dados de contexto.\nSistema: {system}\nApps: {}\nWi-Fi salvo: {}\nMemórias:\n{}\nProjetos:\n{}",
            truncate(&catalog, 550), truncate(&wifi, 240), truncate(&memory_text, 500), truncate(&project_text, 700)
        )})];
        for row in history {
            messages.push(json!({"role":row[0], "content":truncate(&row[1], 180)}));
        }
        Ok(Value::Array(messages))
    }
    fn propose(&self, action: Action) -> Result<Proposal, String> {
        let label = action_label(&action)?;
        let disruptive = matches!(action, Action::SetWifiEnabled(_) | Action::ConnectWifi(_));
        let id = self.next_proposal.fetch_add(1, Ordering::SeqCst);
        let mut proposals = self.proposals.lock().unwrap_or_else(|e| e.into_inner());
        if proposals.len() >= 20 {
            proposals.clear();
        }
        proposals.insert(id, action);
        Ok(Proposal {
            id,
            label,
            disruptive,
        })
    }
}

fn truncate(text: &str, count: usize) -> String {
    text.chars().take(count).collect()
}
fn sensitive(text: &str) -> bool {
    let lower = text.to_lowercase();
    [
        "senha",
        "password",
        "token",
        "api key",
        "api_key",
        "apikey",
        "private_key",
        "chave privada",
        "cpf",
        "cartão",
        "cartao",
        "segredo",
        "secret",
        "authorization",
    ]
    .iter()
    .any(|word| lower.contains(word))
}
fn words(text: &str) -> Vec<String> {
    let mut result = Vec::new();
    for word in text
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= 4)
    {
        if !result.iter().any(|existing| existing == word) {
            result.push(word.to_string());
        }
    }
    result
}
fn score(words: &[String], text: &str) -> usize {
    let lower = text.to_lowercase();
    words
        .iter()
        .filter(|word| lower.contains(word.as_str()))
        .count()
}
pub(crate) fn action_label(action: &Action) -> Result<String, String> {
    match action {
        Action::LaunchApp(id) => crate::scan_applications()
            .into_iter()
            .find(|app: &AppEntry| &app.id == id)
            .map(|app| format!("Abrir {}", app.name))
            .ok_or("Aplicativo não encontrado.".into()),
        Action::SetVolume(p) if *p <= 100 => Ok(format!("Ajustar volume para {p}%")),
        Action::SetBrightness(p) if (1..=100).contains(p) => {
            Ok(format!("Ajustar brilho para {p}%"))
        }
        Action::SetWifiEnabled(enabled) => Ok(if *enabled {
            "Ligar Wi-Fi"
        } else {
            "Desligar Wi-Fi"
        }
        .into()),
        Action::ConnectWifi(id) => crate::saved_wireless_connections()?
            .into_iter()
            .find(|wifi: &WifiEntry| &wifi.uuid == id)
            .map(|wifi| format!("Conectar a {}", wifi.name))
            .ok_or("Rede salva não encontrada.".into()),
        _ => Err("Valor de ação inválido.".into()),
    }
}
pub(crate) fn execute(action: &Action) -> Result<(), String> {
    action_label(action)?;
    match action {
        Action::LaunchApp(id) => crate::launch_application(id.clone()),
        Action::SetVolume(p) => crate::set_volume(*p),
        Action::SetBrightness(p) => crate::set_brightness(*p),
        Action::SetWifiEnabled(enabled) => crate::set_wifi_enabled(*enabled),
        Action::ConnectWifi(id) => crate::connect_saved_wifi(id.clone()),
    }
}
fn parse_action(value: &Value) -> Option<Action> {
    let kind = value["type"].as_str()?;
    let value = value["value"].as_str()?;
    match kind {
        "launch_app" => Some(Action::LaunchApp(value.into())),
        "set_volume" => value.parse().ok().map(Action::SetVolume),
        "set_brightness" => value.parse().ok().map(Action::SetBrightness),
        "set_wifi_enabled" => value.parse().ok().map(Action::SetWifiEnabled),
        "connect_wifi" => Some(Action::ConnectWifi(value.into())),
        _ => None,
    }
}

#[tauri::command]
pub fn assistant_settings(state: State<'_, Assistant>) -> Result<AssistantSettings, String> {
    Ok(AssistantSettings {
        model: state.config()?,
        automatic_memory: state.auto_memory()?,
        status: state.model.status(),
    })
}

#[tauri::command]
pub fn configure_model(state: State<'_, Assistant>, config: ModelConfig) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let executable = Path::new(&config.executable);
    let model = Path::new(&config.model);
    if !executable.is_absolute()
        || !executable.is_file()
        || fs::metadata(executable)
            .map_err(|e| e.to_string())?
            .permissions()
            .mode()
            & 0o111
            == 0
    {
        return Err("Informe o caminho absoluto de um executável llama-server.".into());
    }
    if !model.is_absolute()
        || !model.is_file()
        || model.extension().and_then(|s| s.to_str()) != Some("gguf")
    {
        return Err("Informe o caminho absoluto de um arquivo GGUF existente.".into());
    }
    if state.busy.load(Ordering::SeqCst) {
        return Err("Interrompa a resposta antes de alterar o modelo.".into());
    }
    state.model.stop();
    state.set_setting(
        "model",
        &serde_json::to_string(&config).map_err(|e| e.to_string())?,
    )
}

#[tauri::command]
pub async fn start_model(app: AppHandle) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<Assistant>();
        if state.busy.load(Ordering::SeqCst) {
            return Err("O modelo está respondendo.".into());
        }
        state.cancel.store(false, Ordering::SeqCst);
        state.model.start(&state.config()?, &state.cancel)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn stop_model(state: State<'_, Assistant>) {
    state.cancel.store(true, Ordering::SeqCst);
    state.model.stop();
}

#[tauri::command]
pub fn cancel_chat(state: State<'_, Assistant>) {
    state.cancel.store(true, Ordering::SeqCst);
}

struct BusyGuard<'a>(&'a AtomicBool);
impl Drop for BusyGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

#[tauri::command]
pub async fn send_chat(app: AppHandle, message: String) -> Result<ChatResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<Assistant>();
        let message = message.trim();
        if message.is_empty() || message.chars().count() > 1000 {
            return Err("A mensagem deve ter de 1 a 1.000 caracteres.".into());
        }
        if state.busy.swap(true, Ordering::SeqCst) {
            return Err("Já existe uma resposta em andamento.".into());
        }
        let _busy = BusyGuard(&state.busy);
        let start = std::time::Instant::now();
        if let Some((reply, schedule)) = crate::schedules::handle_chat(&state, message)? {
            let reply = if sensitive(message) {
                Message {
                    id: 0,
                    role: "assistant".into(),
                    content: reply,
                }
            } else {
                state.store_message("user", message)?;
                state.store_message("assistant", &reply)?
            };
            crate::voice::announce(&app, &reply.content, false);
            return Ok(ChatResult {
                message: reply,
                proposal: None,
                schedule,
                tokens_per_second: None,
                elapsed_ms: start.elapsed().as_millis(),
            });
        }
        state.cancel.store(false, Ordering::SeqCst);
        if state.model.status().state != "ready" {
            state.model.start(&state.config()?, &state.cancel)?;
        }
        let system = serde_json::to_value(crate::system_snapshot(
            &app.state::<crate::MetricsSampler>(),
        ))
        .unwrap_or(Value::Null);
        let mut context = state.context(message, &system)?;
        context
            .as_array_mut()
            .ok_or("Contexto inválido.")?
            .push(json!({"role":"user","content":message}));
        let private = sensitive(message);
        if !private {
            state.store_message("user", message)?;
            state.remember_from(message)?;
        }
        let (raw, speed) = state.model.complete(context, &state.cancel)?;
        let parsed: Value = serde_json::from_str(&raw).map_err(|_| {
            "O modelo retornou um formato inesperado. Tente reformular a mensagem.".to_string()
        })?;
        if !private {
            state.remember_candidates(message, &parsed["memories"])?;
        }
        let reply = parsed["reply"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .ok_or("Resposta vazia do modelo.")?
            .to_string();
        let proposal =
            parse_action(&parsed["action"]).and_then(|action| state.propose(action).ok());
        let message = if private {
            Message {
                id: 0,
                role: "assistant".into(),
                content: reply,
            }
        } else {
            state.store_message("assistant", &reply)?
        };
        crate::voice::announce(&app, &message.content, false);
        Ok(ChatResult {
            schedule: None,
            message,
            proposal,
            tokens_per_second: speed,
            elapsed_ms: start.elapsed().as_millis(),
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn chat_history(state: State<'_, Assistant>) -> Result<Vec<Message>, String> {
    let db = state.db.lock().unwrap_or_else(|e| e.into_inner());
    let mut rows = db.query(
        "SELECT id,role,content FROM messages ORDER BY id DESC LIMIT 100",
        &[],
    )?;
    rows.reverse();
    Ok(rows
        .into_iter()
        .map(|r| Message {
            id: r[0].parse().unwrap_or(0),
            role: r[1].clone(),
            content: r[2].clone(),
        })
        .collect())
}

#[tauri::command]
pub fn clear_chat(state: State<'_, Assistant>) -> Result<(), String> {
    if state.busy.load(Ordering::SeqCst) {
        return Err("Interrompa a resposta antes de limpar a conversa.".into());
    }
    state
        .db
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .batch("DELETE FROM messages;")
}

#[tauri::command]
pub fn list_memories(state: State<'_, Assistant>) -> Result<Vec<Memory>, String> {
    let db = state.db.lock().unwrap_or_else(|e| e.into_inner());
    Ok(db
        .query("SELECT id,kind,text FROM memories ORDER BY id DESC", &[])?
        .into_iter()
        .map(|r| Memory {
            id: r[0].parse().unwrap_or(0),
            kind: r[1].clone(),
            text: r[2].clone(),
        })
        .collect())
}

#[tauri::command]
pub fn update_memory(state: State<'_, Assistant>, id: i64, text: String) -> Result<(), String> {
    let text = text.trim();
    if text.is_empty() || text.chars().count() > 240 || sensitive(text) {
        return Err("Use um texto curto sem dados sensíveis.".into());
    }
    state.db.lock().unwrap_or_else(|e| e.into_inner()).query(
        "UPDATE memories SET text=?1 WHERE id=?2",
        &[text, &id.to_string()],
    )?;
    Ok(())
}

#[tauri::command]
pub fn delete_memory(state: State<'_, Assistant>, id: i64) -> Result<(), String> {
    state
        .db
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .query("DELETE FROM memories WHERE id=?1", &[&id.to_string()])?;
    Ok(())
}

#[tauri::command]
pub fn set_automatic_memory(state: State<'_, Assistant>, enabled: bool) -> Result<(), String> {
    state.set_setting("automatic_memory", if enabled { "true" } else { "false" })
}

#[tauri::command]
pub fn execute_proposal(state: State<'_, Assistant>, id: u64) -> Result<(), String> {
    let action = state
        .proposals
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&id)
        .ok_or("Proposta expirada.")?;
    let label = action_label(&action)?;
    match execute(&action) {
        Ok(()) => {
            state.event(&label, "action");
            Ok(())
        }
        Err(error) => {
            state.event(&format!("{label} falhou: {error}"), "warn");
            Err(error)
        }
    }
}

fn collect_files(root: &Path, directory: &Path, files: &mut Vec<(String, String)>) {
    if files.len() >= 500 {
        return;
    }
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        if files.len() >= 500 {
            break;
        }
        let path = entry.path();
        if entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_symlink() {
            continue;
        }
        if kind.is_dir() {
            if !matches!(
                entry.file_name().to_str(),
                Some("node_modules" | "target" | "dist" | "build" | "__pycache__")
            ) {
                collect_files(root, &path, files);
            }
        } else if kind.is_file()
            && matches!(
                path.extension().and_then(|s| s.to_str()),
                Some("txt" | "md" | "rs" | "ts" | "js" | "py" | "toml")
            )
        {
            if fs::metadata(&path).ok().is_some_and(|m| m.len() <= 65_536) {
                if let Ok(content) = fs::read_to_string(&path) {
                    let content = content
                        .lines()
                        .filter(|line| !sensitive(line))
                        .collect::<Vec<_>>()
                        .join("\n");
                    files.push((
                        path.strip_prefix(root)
                            .unwrap_or(&path)
                            .to_string_lossy()
                            .into_owned(),
                        content,
                    ));
                }
            }
        }
    }
}

fn index_project(state: &Assistant, path: &Path) -> Result<Project, String> {
    let root = path
        .canonicalize()
        .map_err(|e| format!("Pasta indisponível: {e}"))?;
    if !root.is_dir() {
        return Err("Selecione uma pasta de projeto.".into());
    }
    let mut files = Vec::new();
    collect_files(&root, &root, &mut files);
    let root_text = root.to_string_lossy().into_owned();
    let db = state.db.lock().unwrap_or_else(|e| e.into_inner());
    db.batch("BEGIN IMMEDIATE;")?;
    let result = (|| {
        db.query("INSERT INTO projects(path,files) VALUES(?1,?2) ON CONFLICT(path) DO UPDATE SET files=excluded.files", &[&root_text, &files.len().to_string()])?;
        let id: i64 = db.query("SELECT id FROM projects WHERE path=?1", &[&root_text])?[0][0]
            .parse()
            .map_err(|e: std::num::ParseIntError| e.to_string())?;
        db.query("DELETE FROM chunks WHERE project_id=?1", &[&id.to_string()])?;
        for (name, content) in &files {
            let chars: Vec<char> = content.chars().collect();
            for chunk in chars.chunks(1200) {
                let chunk: String = chunk.iter().collect();
                db.query(
                    "INSERT INTO chunks(project_id,path,content) VALUES(?1,?2,?3)",
                    &[&id.to_string(), name, &chunk],
                )?;
            }
        }
        Ok(Project {
            id,
            path: root_text,
            files: files.len(),
        })
    })();
    match result {
        Ok(project) => {
            db.batch("COMMIT;")?;
            Ok(project)
        }
        Err(error) => {
            let _ = db.batch("ROLLBACK;");
            Err(error)
        }
    }
}

#[tauri::command]
pub async fn add_project(app: AppHandle, path: String) -> Result<Project, String> {
    tauri::async_runtime::spawn_blocking(move || {
        index_project(&app.state::<Assistant>(), Path::new(&path))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn list_projects(state: State<'_, Assistant>) -> Result<Vec<Project>, String> {
    let db = state.db.lock().unwrap_or_else(|e| e.into_inner());
    Ok(db
        .query("SELECT id,path,files FROM projects ORDER BY id DESC", &[])?
        .into_iter()
        .map(|r| Project {
            id: r[0].parse().unwrap_or(0),
            path: r[1].clone(),
            files: r[2].parse().unwrap_or(0),
        })
        .collect())
}

#[tauri::command]
pub fn remove_project(state: State<'_, Assistant>, id: i64) -> Result<(), String> {
    let db = state.db.lock().unwrap_or_else(|e| e.into_inner());
    db.query("DELETE FROM chunks WHERE project_id=?1", &[&id.to_string()])?;
    db.query("DELETE FROM projects WHERE id=?1", &[&id.to_string()])?;
    Ok(())
}

#[tauri::command]
pub async fn refresh_project(app: AppHandle, id: i64) -> Result<Project, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<Assistant>();
        let path = {
            let db = state.db.lock().unwrap_or_else(|e| e.into_inner());
            db.query("SELECT path FROM projects WHERE id=?1", &[&id.to_string()])?
                .first()
                .map(|r| r[0].clone())
                .ok_or("Projeto não encontrado.")?
        };
        index_project(&state, Path::new(&path))
    })
    .await
    .map_err(|e| e.to_string())?
}

pub(crate) fn allowed_routine_action(action: &Action) -> Result<(), String> {
    if matches!(action, Action::SetWifiEnabled(_) | Action::ConnectWifi(_)) {
        return Err("Rotinas automáticas não podem alterar o Wi-Fi.".into());
    }
    action_label(action).map(|_| ())
}

#[tauri::command]
pub fn save_routine(
    state: State<'_, Assistant>,
    name: String,
    time: String,
    actions: Vec<Action>,
) -> Result<(), String> {
    let valid_time = time.len() == 5
        && time.as_bytes()[2] == b':'
        && time[..2].parse::<u8>().is_ok_and(|h| h < 24)
        && time[3..].parse::<u8>().is_ok_and(|m| m < 60);
    if name.trim().is_empty()
        || name.chars().count() > 80
        || !valid_time
        || actions.is_empty()
        || actions.len() > 8
    {
        return Err("Informe nome, horário válido e até oito ações.".into());
    }
    for action in &actions {
        allowed_routine_action(action)?;
    }
    let actions = serde_json::to_string(&actions).map_err(|e| e.to_string())?;
    state.db.lock().unwrap_or_else(|e| e.into_inner()).query(
        "INSERT INTO routines(name,time,actions,enabled) VALUES(?1,?2,?3,1)",
        &[name.trim(), &time, &actions],
    )?;
    state.event(&format!("Rotina autorizada: {}", name.trim()), "action");
    Ok(())
}

#[tauri::command]
pub fn list_routines(state: State<'_, Assistant>) -> Result<Vec<Routine>, String> {
    let db = state.db.lock().unwrap_or_else(|e| e.into_inner());
    Ok(db
        .query(
            "SELECT id,name,time,actions,enabled FROM routines ORDER BY id DESC",
            &[],
        )?
        .into_iter()
        .filter_map(|r| {
            Some(Routine {
                id: r[0].parse().ok()?,
                name: r[1].clone(),
                time: r[2].clone(),
                actions: serde_json::from_str(&r[3]).ok()?,
                enabled: r[4] == "1",
            })
        })
        .collect())
}

#[tauri::command]
pub fn set_routine_enabled(
    state: State<'_, Assistant>,
    id: i64,
    enabled: bool,
) -> Result<(), String> {
    state.db.lock().unwrap_or_else(|e| e.into_inner()).query(
        "UPDATE routines SET enabled=?1 WHERE id=?2",
        &[if enabled { "1" } else { "0" }, &id.to_string()],
    )?;
    Ok(())
}

#[tauri::command]
pub fn delete_routine(state: State<'_, Assistant>, id: i64) -> Result<(), String> {
    state
        .db
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .query("DELETE FROM routines WHERE id=?1", &[&id.to_string()])?;
    Ok(())
}

#[tauri::command]
pub fn assistant_events(state: State<'_, Assistant>) -> Result<Vec<AssistantEvent>, String> {
    let db = state.db.lock().unwrap_or_else(|e| e.into_inner());
    Ok(db
        .query(
            "SELECT id,text,kind FROM events ORDER BY id DESC LIMIT 20",
            &[],
        )?
        .into_iter()
        .map(|r| AssistantEvent {
            id: r[0].parse().unwrap_or(0),
            text: r[1].clone(),
            kind: r[2].clone(),
        })
        .collect())
}

fn local_clock() -> Option<(String, String)> {
    let now = unsafe { libc::time(std::ptr::null_mut()) };
    let mut local = std::mem::MaybeUninit::<libc::tm>::uninit();
    if unsafe { libc::localtime_r(&now, local.as_mut_ptr()) }.is_null() {
        return None;
    }
    let local = unsafe { local.assume_init() };
    Some((
        format!(
            "{:04}-{:02}-{:02}",
            local.tm_year + 1900,
            local.tm_mon + 1,
            local.tm_mday
        ),
        format!("{:02}:{:02}", local.tm_hour, local.tm_min),
    ))
}

fn run_due(state: &Assistant, app: &AppHandle) -> Result<(), String> {
    let Some((date, time)) = local_clock() else {
        return Ok(());
    };
    let due = {
        let db = state.db.lock().unwrap_or_else(|e| e.into_inner());
        let rows = db.query(
            "SELECT id,name,actions FROM routines WHERE enabled=1 AND time=?1 AND last_date<>?2",
            &[&time, &date],
        )?;
        for row in &rows {
            db.query(
                "UPDATE routines SET last_date=?1 WHERE id=?2",
                &[&date, &row[0]],
            )?;
        }
        rows
    };
    for row in due {
        crate::voice::notify(&format!("Rotina iniciada: {}", row[1]));
        let result = serde_json::from_str::<Vec<Action>>(&row[2])
            .map_err(|e| e.to_string())
            .and_then(|actions| {
                for action in actions {
                    allowed_routine_action(&action)?;
                    execute(&action)?;
                }
                Ok(())
            });
        let notice = match &result {
            Ok(()) => format!("Rotina concluída: {}", row[1]),
            Err(error) => format!("Rotina {} interrompida: {error}", row[1]),
        };
        crate::voice::notify(&notice);
        crate::voice::announce(app, &notice, true);
        match result {
            Ok(()) => state.event(&format!("Rotina executada: {}", row[1]), "action"),
            Err(error) => state.event(&format!("Rotina {} interrompida: {error}", row[1]), "warn"),
        }
    }
    Ok(())
}

pub fn start_scheduler(app: AppHandle) {
    std::thread::spawn(move || loop {
        let state = app.state::<Assistant>();
        if state.stopping.load(Ordering::SeqCst) {
            break;
        }
        crate::voice::enforce_quiet(&app);
        if let Err(error) = crate::schedules::tick(&app) {
            state.event(&format!("Falha nos agendamentos: {error}"), "warn");
        }
        if let Err(error) = run_due(&state, &app) {
            state.event(&format!("Falha na rotina: {error}"), "warn");
        }
        std::thread::sleep(std::time::Duration::from_secs(10));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temporary_directory() -> PathBuf {
        std::env::temp_dir().join(format!(
            "aura-test-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    #[test]
    fn memories_persist_and_can_be_disabled() {
        let directory = temporary_directory();
        let state = Assistant::open(&directory).unwrap();
        state
            .remember_from("Meu nome é Daniel. Prefiro respostas curtas.")
            .unwrap();
        state
            .remember_candidates(
                "Gosto de exemplos práticos.",
                &json!(["Gosto de exemplos práticos", "Eu uso outro editor"]),
            )
            .unwrap();
        state.remember_from("Meu nome é Dani.").unwrap();
        state.set_setting("automatic_memory", "false").unwrap();
        state.remember_from("Eu uso Firefox.").unwrap();
        drop(state);
        let state = Assistant::open(&directory).unwrap();
        let db = state.db.lock().unwrap();
        let rows = db
            .query("SELECT text FROM memories ORDER BY id", &[])
            .unwrap();
        assert_eq!(rows.len(), 3);
        assert!(rows.iter().any(|r| r[0] == "Meu nome é Dani"));
        drop(db);
        assert!(!state.auto_memory().unwrap_or(false));
        drop(state);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn project_index_refresh_and_sensitive_text() {
        let directory = temporary_directory();
        let project = directory.join("project");
        fs::create_dir_all(&project).unwrap();
        fs::write(project.join("README.md"), "Projeto de estudos em Rust").unwrap();
        fs::write(project.join(".env"), "senha=exemplo").unwrap();
        let state = Assistant::open(&directory.join("data")).unwrap();
        let first = index_project(&state, &project).unwrap();
        assert_eq!(first.files, 1);
        fs::write(
            project.join("README.md"),
            "Projeto atualizado em TypeScript",
        )
        .unwrap();
        let second = index_project(&state, &project).unwrap();
        assert_eq!(first.id, second.id);
        let db = state.db.lock().unwrap();
        let chunks = db.query("SELECT content FROM chunks", &[]).unwrap();
        assert!(chunks[0][0].contains("TypeScript"));
        assert!(sensitive("minha senha é exemplo"));
        assert!(allowed_routine_action(&Action::SetWifiEnabled(false)).is_err());
        drop(db);
        drop(state);
        fs::remove_dir_all(directory).unwrap();
    }
}
