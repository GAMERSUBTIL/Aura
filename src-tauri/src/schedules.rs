use crate::assistant::{self, Action, Assistant};
use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Manager, State};

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Schedule {
    pub id: i64,
    pub kind: String,
    pub label: String,
    pub time: String,
    pub daily: bool,
    pub status: String,
    pub actions: Vec<Action>,
    pub next_at: i64,
}
fn epoch() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}
fn parse_time(s: &str) -> Option<(i32, i32)> {
    if s.len() != 5 || !s.is_ascii() {
        return None;
    }
    let (h, m) = s.split_once(':')?;
    let (h, m) = (h.parse::<i32>().ok()?, m.parse::<i32>().ok()?);
    (h < 24 && h >= 0 && m < 60 && m >= 0).then_some((h, m))
}
fn next_time(time: &str, after: i64) -> Result<i64, String> {
    let (h, m) = parse_time(time).ok_or("Horário inválido.")?;
    unsafe {
        let t = after as libc::time_t;
        let mut tm = std::mem::MaybeUninit::<libc::tm>::uninit();
        if libc::localtime_r(&t, tm.as_mut_ptr()).is_null() {
            return Err("Horário local indisponível.".into());
        }
        let mut tm = tm.assume_init();
        tm.tm_hour = h;
        tm.tm_min = m;
        tm.tm_sec = 0;
        tm.tm_isdst = -1;
        let mut result = libc::mktime(&mut tm);
        if result <= t {
            tm.tm_mday += 1;
            tm.tm_isdst = -1;
            result = libc::mktime(&mut tm);
        }
        if result < 0 {
            return Err("Horário local inválido.".into());
        }
        Ok(result as i64)
    }
}
pub fn init(state: &Assistant) -> Result<(), String> {
    let db = state.db.lock().unwrap_or_else(|e| e.into_inner());
    db.batch(
        "CREATE TABLE IF NOT EXISTS schedules (
        id INTEGER PRIMARY KEY AUTOINCREMENT, kind TEXT NOT NULL, label TEXT NOT NULL,
        time TEXT NOT NULL, daily INTEGER NOT NULL, status TEXT NOT NULL,
        actions TEXT NOT NULL, next_at INTEGER NOT NULL
    ); CREATE INDEX IF NOT EXISTS schedules_due ON schedules(status,next_at);",
    )?;
    let now = epoch();
    let missed = db.query(
        "SELECT id,time,daily FROM schedules WHERE status='pending' AND next_at < ?1",
        &[&(now - 5).to_string()],
    )?;
    for r in missed {
        if r[2] == "1" {
            db.query(
                "UPDATE schedules SET next_at=?1 WHERE id=?2",
                &[&next_time(&r[1], now)?.to_string(), &r[0]],
            )?;
        } else {
            db.query("UPDATE schedules SET status='missed' WHERE id=?1", &[&r[0]])?;
        }
    }
    Ok(())
}
fn decode(r: Vec<String>) -> Option<Schedule> {
    Some(Schedule {
        id: r[0].parse().ok()?,
        kind: r[1].clone(),
        label: r[2].clone(),
        time: r[3].clone(),
        daily: r[4] == "1",
        status: r[5].clone(),
        actions: serde_json::from_str(&r[6]).ok()?,
        next_at: r[7].parse().ok()?,
    })
}
fn list(state: &Assistant) -> Result<Vec<Schedule>, String> {
    let db = state.db.lock().unwrap_or_else(|e| e.into_inner());
    Ok(db.query("SELECT id,kind,label,time,daily,status,actions,next_at FROM schedules ORDER BY next_at,id", &[])?
        .into_iter().filter_map(decode).collect())
}
fn validate(kind: &str, label: &str, time: &str, actions: &[Action]) -> Result<(), String> {
    if label.trim().is_empty() || label.chars().count() > 160 || parse_time(time).is_none() {
        return Err("Informe uma descrição curta e um horário válido.".into());
    }
    match kind {
        "reminder" if actions.is_empty() => Ok(()),
        "routine" if !actions.is_empty() && actions.len() <= 8 => {
            for action in actions {
                assistant::allowed_routine_action(action)?;
            }
            Ok(())
        }
        _ => Err("Tipo ou ações do agendamento inválidos.".into()),
    }
}
fn create(
    state: &Assistant,
    kind: &str,
    label: &str,
    time: &str,
    daily: bool,
    actions: Vec<Action>,
) -> Result<Schedule, String> {
    validate(kind, label, time, &actions)?;
    let next = next_time(time, epoch())?;
    let serialized = serde_json::to_string(&actions).map_err(|e| e.to_string())?;
    let id = {
        let db = state.db.lock().unwrap_or_else(|e| e.into_inner());
        db.query("INSERT INTO schedules(kind,label,time,daily,status,actions,next_at) VALUES(?1,?2,?3,?4,'pending',?5,?6)",
            &[kind,label.trim(),time,if daily {"1"} else {"0"},&serialized,&next.to_string()])?;
        db.last_id()
    };
    state.event(&format!("Agendado: {label} às {time}"), "action");
    Ok(Schedule {
        id,
        kind: kind.into(),
        label: label.trim().into(),
        time: time.into(),
        daily,
        status: "pending".into(),
        actions,
        next_at: next,
    })
}
#[tauri::command]
pub fn list_schedules(state: State<'_, Assistant>) -> Result<Vec<Schedule>, String> {
    list(&state)
}
#[tauri::command]
pub fn create_schedule(
    state: State<'_, Assistant>,
    kind: String,
    label: String,
    time: String,
    daily: bool,
    actions: Vec<Action>,
) -> Result<Schedule, String> {
    create(&state, &kind, &label, &time, daily, actions)
}
#[tauri::command]
pub fn cancel_schedule(state: State<'_, Assistant>, id: i64) -> Result<(), String> {
    state.db.lock().unwrap_or_else(|e| e.into_inner()).query(
        "UPDATE schedules SET status='cancelled' WHERE id=?1 AND status='pending'",
        &[&id.to_string()],
    )?;
    state.event("Agendamento cancelado.", "action");
    Ok(())
}
#[tauri::command]
pub fn edit_schedule(
    state: State<'_, Assistant>,
    id: i64,
    label: String,
    time: String,
    daily: bool,
) -> Result<(), String> {
    let item = list(&state)?
        .into_iter()
        .find(|s| s.id == id && s.status == "pending")
        .ok_or("Agendamento ativo não encontrado.")?;
    validate(&item.kind, &label, &time, &item.actions)?;
    let next = next_time(&time, epoch())?;
    state.db.lock().unwrap_or_else(|e| e.into_inner()).query(
        "UPDATE schedules SET label=?1,time=?2,daily=?3,next_at=?4 WHERE id=?5 AND status='pending'",
        &[label.trim(),&time,if daily {"1"} else {"0"},&next.to_string(),&id.to_string()])?;
    Ok(())
}
fn normalize(s: &str) -> String {
    s.chars()
        .map(|c| match c.to_ascii_lowercase() {
            'á' | 'à' | 'ã' | 'â' | 'ä' | 'Á' | 'À' | 'Ã' | 'Â' => 'a',
            'é' | 'ê' | 'è' | 'É' | 'Ê' => 'e',
            'í' | 'ì' | 'î' | 'Í' => 'i',
            'ó' | 'ô' | 'õ' | 'ò' | 'Ó' | 'Ô' | 'Õ' => 'o',
            'ú' | 'ü' | 'ù' | 'Ú' => 'u',
            'ç' | 'Ç' => 'c',
            c if c.is_ascii() => c,
            _ => ' ',
        })
        .collect()
}
fn original_slice(s: &str, start: usize, end: usize) -> String {
    s.chars()
        .skip(start)
        .take(end.saturating_sub(start))
        .collect()
}
fn extract_time(s: &str) -> Option<(String, usize, usize)> {
    let start = s.match_indices("as ").find_map(|(i, _)| {
        let rest = &s[i + 3..];
        (rest.as_bytes().first().is_some_and(u8::is_ascii_digit)).then_some(i)
    })?;
    let rest = &s[start + 3..];
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 || digits > 2 {
        return None;
    }
    let mut h: u8 = rest[..digits].parse().ok()?;
    let mut used = digits;
    let mut m = 0;
    if rest[used..].starts_with(':') {
        let mins = rest.get(used + 1..used + 3)?;
        if !mins.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        m = mins.parse().ok()?;
        used += 3;
    } else if rest[used..].starts_with('h') {
        used += 1;
        let count = rest[used..].bytes().take_while(u8::is_ascii_digit).count();
        if count > 0 {
            if count != 2 {
                return None;
            }
            m = rest[used..used + count].parse().ok()?;
            used += count;
        }
    } else if rest[used..].starts_with(" horas") {
        used += 6;
    } else if rest[used..].starts_with(" hora") {
        used += 5;
    } else if !rest[used..].is_empty()
        && !rest[used..].starts_with(|c: char| c.is_whitespace() || ",.!?".contains(c))
    {
        return None;
    }
    for (suffix, pm) in [
        (" da tarde", true),
        (" da noite", true),
        (" da manha", false),
        (" de madrugada", false),
    ] {
        if rest[used..].starts_with(suffix) {
            if h > 12 {
                return None;
            }
            h = if pm { h % 12 + 12 } else { h % 12 };
            used += suffix.len();
            break;
        }
    }
    if h >= 24 || m >= 60 {
        return None;
    }
    Some((format!("{h:02}:{m:02}"), start, start + 3 + used))
}
pub fn handle_chat(
    state: &Assistant,
    message: &str,
) -> Result<Option<(String, Option<Schedule>)>, String> {
    let n = normalize(message);
    let n = n.trim().trim_end_matches(['.', '!', '?', ',']);
    if n.starts_with("me mostra") || n.starts_with("mostre") || n.starts_with("listar") {
        if n.contains("lembret") || n.contains("rotina") || n.contains("agendament") {
            let items = list(state)?;
            let lines: Vec<_> = items
                .iter()
                .filter(|i| i.status == "pending")
                .map(|i| {
                    format!(
                        "#{} · {} às {}{}",
                        i.id,
                        i.label,
                        i.time,
                        if i.daily { " (diário)" } else { "" }
                    )
                })
                .collect();
            return Ok(Some((
                if lines.is_empty() {
                    "Nenhum agendamento ativo.".into()
                } else {
                    lines.join("\n")
                },
                None,
            )));
        }
    }
    if ["muda ", "altera ", "edita ", "mude ", "altere ", "edite "]
        .iter()
        .any(|p| n.starts_with(p))
        && (n.contains("lembret") || n.contains("rotina") || n.contains("agendament"))
    {
        let Some((time, _, _)) = extract_time(n) else {
            return Ok(Some((
                "Informe o novo horário, por exemplo, às 11h.".into(),
                None,
            )));
        };
        let query = n
            .split(" para ")
            .next()
            .unwrap_or(n)
            .split_whitespace()
            .last()
            .unwrap_or("");
        let matches: Vec<_> = list(state)?
            .into_iter()
            .filter(|i| {
                i.status == "pending"
                    && (normalize(&i.label).contains(query) || i.id.to_string() == query)
            })
            .collect();
        if matches.len() != 1 {
            return Ok(Some((
                "Informe o número do agendamento que deseja editar.".into(),
                None,
            )));
        }
        let item = &matches[0];
        let next = next_time(&time, epoch())?;
        state.db.lock().unwrap_or_else(|e| e.into_inner()).query(
            "UPDATE schedules SET time=?1,next_at=?2 WHERE id=?3 AND status='pending'",
            &[&time, &next.to_string(), &item.id.to_string()],
        )?;
        return Ok(Some((
            format!("Alterei {} para às {}.", item.label, time),
            None,
        )));
    }
    if n.starts_with("cancela ") || n.starts_with("cancele ") || n.starts_with("apaga ") {
        if n.contains("lembret") || n.contains("rotina") || n.contains("agendament") {
            let query = n.split_whitespace().last().unwrap_or("");
            let matches: Vec<_> = list(state)?
                .into_iter()
                .filter(|i| {
                    i.status == "pending"
                        && (normalize(&i.label).contains(query) || i.id.to_string() == query)
                })
                .collect();
            if matches.len() != 1 {
                return Ok(Some((
                    "Não encontrei um único agendamento. Informe o número mostrado na lista."
                        .into(),
                    None,
                )));
            }
            state.db.lock().unwrap_or_else(|e| e.into_inner()).query(
                "UPDATE schedules SET status='cancelled' WHERE id=?1 AND status='pending'",
                &[&matches[0].id.to_string()],
            )?;
            return Ok(Some((format!("Cancelei {}.", matches[0].label), None)));
        }
    }
    let reminder = n.starts_with("me lembra ")
        || n.starts_with("me lembre ")
        || n.starts_with("lembre me ")
        || n.starts_with("lembre-me ")
        || ((n.starts_with("todos os dias ")
            || n.starts_with("todo dia ")
            || n.starts_with("as "))
            && (n.contains(" me lembra ") || n.contains(" me lembre ")));
    let routine = [
        "abre ", "abra ", "abrir ", "coloca ", "coloque ", "ajusta ", "ajuste ",
    ]
    .iter()
    .any(|p| {
        n.starts_with(p)
            || n.strip_prefix("todos os dias ")
                .is_some_and(|s| s.starts_with(p) || s.starts_with("as ") && s.contains(p))
            || n.starts_with("as ") && n.contains(p)
    });
    if !reminder && !routine {
        return Ok(None);
    }
    if [
        "amanha", "hoje", "segunda", "terca", "quarta", "quinta", "sexta", "sabado", "domingo",
        "semanal", "mensal",
    ]
    .iter()
    .any(|word| {
        n.split(|c: char| !c.is_ascii_alphanumeric())
            .any(|w| w == *word)
    }) {
        return Ok(Some((
            "Por enquanto, agende pela próxima ocorrência do horário ou diga todos os dias.".into(),
            None,
        )));
    }
    let Some((time, start, end)) = extract_time(n) else {
        return Ok(Some((
            "Qual é o horário? Informe, por exemplo, às 10h ou às 18:30.".into(),
            None,
        )));
    };
    let daily = n.contains("todos os dias") || n.contains("todo dia") || n.contains("diariamente");
    let mut stripped = format!("{} {}", &n[..start], &n[end..]);
    for word in ["todos os dias", "todo dia", "diariamente"] {
        stripped = stripped.replace(word, " ");
    }
    let stripped = stripped.trim_matches(|c: char| c.is_whitespace() || ",.!?".contains(c));
    let (kind, label, actions) = if reminder {
        let pos = n
            .find("me lembra ")
            .map(|i| (i, 10))
            .or_else(|| n.find("me lembre ").map(|i| (i, 10)))
            .or_else(|| n.find("lembre-me ").map(|i| (i, 9)))
            .or_else(|| n.find("lembre me ").map(|i| (i, 10)));
        let Some((p, len)) = pos else {
            return Ok(None);
        };
        let raw_start = p + len;
        let raw_end = if start >= raw_start { start } else { n.len() };
        let between = original_slice(message.trim(), raw_start, raw_end);
        let raw = if start >= raw_start && between.trim().is_empty() {
            original_slice(message.trim(), end, n.len())
        } else {
            between
        };
        let label = raw
            .trim()
            .trim_start_matches("de ")
            .trim_matches(|c: char| ",.!? ".contains(c))
            .to_string();
        if label.is_empty() {
            return Ok(Some(("Do que você quer que eu lembre?".into(), None)));
        }
        ("reminder", label, vec![])
    } else {
        let command = stripped.trim();
        if command.contains("wifi") || command.contains("wi-fi") {
            return Ok(Some((
                "O Wi-Fi exige confirmação e não pode ser alterado por rotina automática.".into(),
                None,
            )));
        }
        let action = if let Some(appname) = ["abre ", "abra ", "abrir "]
            .iter()
            .find_map(|p| command.strip_prefix(p))
        {
            let name = appname
                .trim()
                .trim_start_matches("o ")
                .trim_start_matches("a ");
            let apps: Vec<_> = crate::scan_applications()
                .into_iter()
                .filter(|a| {
                    let appname = normalize(&a.name);
                    let id = normalize(&a.id);
                    appname == name
                        || id.trim_end_matches(".desktop") == name
                        || (name == "vs code" && appname.contains("visual studio code"))
                })
                .collect();
            if apps.len() != 1 {
                return Ok(Some(("Não encontrei um único aplicativo com esse nome. Informe o nome exibido em Aplicativos.".into(),None)));
            }
            Action::LaunchApp(apps[0].id.clone())
        } else {
            let value = command
                .split(|c: char| !c.is_ascii_digit())
                .filter_map(|s| s.parse::<u8>().ok())
                .next();
            let Some(value) = value else {
                return Ok(Some(("Informe o percentual desejado.".into(), None)));
            };
            if command.contains("volume") {
                Action::SetVolume(value)
            } else if command.contains("brilho") {
                Action::SetBrightness(value)
            } else {
                return Ok(None);
            }
        };
        let label = assistant::action_label(&action)?;
        ("routine", label, vec![action])
    };
    let item = create(state, kind, &label, &time, daily, actions)?;
    let reply = format!(
        "Agendado às {}{} · {}.",
        time,
        if daily { " todos os dias" } else { "" },
        label
    );
    Ok(Some((reply, Some(item))))
}
fn claim_due(state: &Assistant, now: i64) -> Result<Vec<Schedule>, String> {
    let db = state.db.lock().unwrap_or_else(|e| e.into_inner());
    let rows = db.query("SELECT id,kind,label,time,daily,status,actions,next_at FROM schedules WHERE status='pending' AND next_at<=?1", &[&now.to_string()])?;
    let items: Vec<_> = rows.into_iter().filter_map(decode).collect();
    for item in &items {
        if item.daily {
            db.query(
                "UPDATE schedules SET next_at=?1 WHERE id=?2",
                &[
                    &next_time(&item.time, now)?.to_string(),
                    &item.id.to_string(),
                ],
            )?;
        } else {
            db.query(
                "UPDATE schedules SET status='fired' WHERE id=?1",
                &[&item.id.to_string()],
            )?;
        }
    }
    Ok(items)
}
pub fn tick(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<Assistant>();
    let due = claim_due(&state, epoch())?;
    for item in due {
        let notice = if item.kind == "reminder" {
            format!("Lembrete: {}", item.label)
        } else {
            crate::voice::notify(&format!("Rotina iniciada: {}", item.label));
            let result = item.actions.iter().try_for_each(|a| {
                assistant::allowed_routine_action(a)?;
                assistant::execute(a)
            });
            match result {
                Ok(()) => format!("Rotina concluída: {}", item.label),
                Err(e) => format!("Rotina interrompida: {} · {e}", item.label),
            }
        };
        state.event(
            &notice,
            if notice.starts_with("Rotina interrompida") {
                "warn"
            } else {
                "action"
            },
        );
        crate::voice::notify(&notice);
        crate::voice::announce(app, &notice, true);
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chat_reminders_persist_and_can_be_changed() {
        let dir = std::env::temp_dir().join(format!(
            "aura-schedules-test-{}-{}",
            std::process::id(),
            epoch()
        ));
        let state = Assistant::open(&dir).unwrap();
        init(&state).unwrap();
        let (_, item) = handle_chat(&state, "Me lembra às 10 horas de tirar o lixo.")
            .unwrap()
            .unwrap();
        let item = item.unwrap();
        assert_eq!(item.label, "tirar o lixo");
        assert_eq!(item.time, "10:00");
        assert!(!item.daily);
        let (_, daily) = handle_chat(&state, "Todos os dias às 18h me lembra de estudar.")
            .unwrap()
            .unwrap();
        assert!(daily.unwrap().daily);
        drop(state);
        let state = Assistant::open(&dir).unwrap();
        init(&state).unwrap();
        assert_eq!(list(&state).unwrap().len(), 2);
        handle_chat(&state, "Muda o lembrete do lixo para às 11h.")
            .unwrap()
            .unwrap();
        assert_eq!(
            list(&state)
                .unwrap()
                .iter()
                .find(|s| s.id == item.id)
                .unwrap()
                .time,
            "11:00"
        );
        handle_chat(&state, "Cancela o lembrete do lixo.")
            .unwrap()
            .unwrap();
        assert_eq!(
            list(&state)
                .unwrap()
                .iter()
                .find(|s| s.id == item.id)
                .unwrap()
                .status,
            "cancelled"
        );
        drop(state);
        let _ = std::fs::remove_dir_all(dir);
    }
    #[test]
    fn due_items_are_claimed_once() {
        let dir = std::env::temp_dir().join(format!(
            "aura-claim-test-{}-{}",
            std::process::id(),
            epoch()
        ));
        let state = Assistant::open(&dir).unwrap();
        init(&state).unwrap();
        let once = create(&state, "reminder", "Único", "10:00", false, vec![]).unwrap();
        let daily = create(&state, "reminder", "Diário", "10:00", true, vec![]).unwrap();
        let now = epoch();
        state
            .db
            .lock()
            .unwrap()
            .query("UPDATE schedules SET next_at=?1", &[&now.to_string()])
            .unwrap();
        assert_eq!(claim_due(&state, now).unwrap().len(), 2);
        assert!(claim_due(&state, now).unwrap().is_empty());
        let items = list(&state).unwrap();
        assert_eq!(
            items.iter().find(|s| s.id == once.id).unwrap().status,
            "fired"
        );
        assert!(items.iter().find(|s| s.id == daily.id).unwrap().next_at > now);
        drop(state);
        let _ = std::fs::remove_dir_all(dir);
    }
    #[test]
    fn structured_routines_are_validated() {
        let dir = std::env::temp_dir().join(format!(
            "aura-routine-test-{}-{}",
            std::process::id(),
            epoch()
        ));
        let state = Assistant::open(&dir).unwrap();
        init(&state).unwrap();
        let (_, item) = handle_chat(&state, "Às 20h coloca o volume em 30%.")
            .unwrap()
            .unwrap();
        assert!(matches!(
            item.unwrap().actions.as_slice(),
            [Action::SetVolume(30)]
        ));
        assert!(validate(
            "routine",
            "Wi-Fi",
            "10:00",
            &[Action::SetWifiEnabled(false)]
        )
        .is_err());
        assert!(validate("routine", "Volume", "10:00", &[Action::SetVolume(101)]).is_err());
        assert!(handle_chat(&state, "Não me lembra às 10h de sair")
            .unwrap()
            .is_none());
        drop(state);
        let _ = std::fs::remove_dir_all(dir);
    }
    #[test]
    fn times() {
        for (input, expected) in [
            ("me lembra as 10 horas de sair", "10:00"),
            ("as 18h30 me lembra", "18:30"),
            ("as 10 da noite", "22:00"),
        ] {
            assert_eq!(extract_time(input).unwrap().0, expected);
        }
        assert!(extract_time("as 25h").is_none());
        assert!(parse_time("éé:00").is_none());
    }
}
