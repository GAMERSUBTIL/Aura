use serde::Serialize;
use serde_json::{json, Value};
use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Default, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelConfig {
    pub executable: String,
    pub model: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelStatus {
    pub state: String,
    pub error: Option<String>,
}

#[derive(Default)]
pub struct LocalModel {
    child: Mutex<Option<Child>>,
    port: AtomicU16,
    state: AtomicU8,
    error: Mutex<Option<String>>,
    log: Arc<Mutex<String>>,
}

impl LocalModel {
    fn log_excerpt(&self) -> String {
        self.log
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .trim()
            .chars()
            .rev()
            .take(600)
            .collect::<String>()
            .chars()
            .rev()
            .collect()
    }

    pub fn status(&self) -> ModelStatus {
        let mut child = self.child.lock().unwrap_or_else(|e| e.into_inner());
        if child
            .as_mut()
            .is_some_and(|process| process.try_wait().ok().flatten().is_some())
        {
            *child = None;
            self.state.store(0, Ordering::SeqCst);
            *self.error.lock().unwrap_or_else(|e| e.into_inner()) =
                Some(format!("O servidor local terminou. {}", self.log_excerpt()));
        }
        ModelStatus {
            state: match self.state.load(Ordering::SeqCst) {
                1 => "loading",
                2 => "ready",
                _ => "off",
            }
            .into(),
            error: self.error.lock().unwrap_or_else(|e| e.into_inner()).clone(),
        }
    }

    pub fn start(&self, config: &ModelConfig, cancel: &AtomicBool) -> Result<(), String> {
        if self
            .state
            .compare_exchange(0, 1, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return if self.state.load(Ordering::SeqCst) == 2 {
                Ok(())
            } else {
                Err("O modelo já está carregando.".into())
            };
        }
        let result: Result<(), String> = (|| {
            if !Path::new(&config.executable).is_file() || !Path::new(&config.model).is_file() {
                return Err("Configure os caminhos do servidor e do arquivo GGUF primeiro.".into());
            }
            let listener =
                TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(|e| e.to_string())?;
            let port = listener.local_addr().map_err(|e| e.to_string())?.port();
            drop(listener);
            self.log.lock().unwrap_or_else(|e| e.into_inner()).clear();
            let mut process = Command::new(&config.executable)
                .args([
                    "--model",
                    &config.model,
                    "--host",
                    "127.0.0.1",
                    "--port",
                    &port.to_string(),
                    "--ctx-size",
                    "2048",
                    "--threads",
                    "4",
                    "--parallel",
                    "1",
                    "--n-gpu-layers",
                    "0",
                    "--jinja",
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|e| format!("Não foi possível iniciar o servidor local: {e}"))?;
            if let Some(mut stderr) = process.stderr.take() {
                let log = Arc::clone(&self.log);
                std::thread::spawn(move || {
                    let mut buffer = [0u8; 1024];
                    while let Ok(count) = stderr.read(&mut buffer) {
                        if count == 0 {
                            break;
                        }
                        let mut output = log.lock().unwrap_or_else(|e| e.into_inner());
                        output.push_str(&String::from_utf8_lossy(&buffer[..count]));
                        if output.len() > 8192 {
                            let keep: String = output
                                .chars()
                                .rev()
                                .take(4096)
                                .collect::<String>()
                                .chars()
                                .rev()
                                .collect();
                            *output = keep;
                        }
                    }
                });
            }
            self.port.store(port, Ordering::SeqCst);
            *self.child.lock().unwrap_or_else(|e| e.into_inner()) = Some(process);
            let deadline = Instant::now() + Duration::from_secs(120);
            loop {
                if cancel.load(Ordering::SeqCst) {
                    return Err("Carregamento interrompido.".into());
                }
                if Instant::now() > deadline {
                    return Err("O modelo demorou demais para carregar.".into());
                }
                {
                    let mut child = self.child.lock().unwrap_or_else(|e| e.into_inner());
                    let process = child.as_mut().ok_or("Servidor encerrado.")?;
                    if process.try_wait().map_err(|e| e.to_string())?.is_some() {
                        return Err(format!(
                            "O servidor encerrou ao carregar o modelo. {}",
                            self.log_excerpt()
                        ));
                    }
                }
                if request(port, "GET", "/health", "", cancel, Duration::from_secs(1)).is_ok() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(400));
            }
            self.state.store(2, Ordering::SeqCst);
            *self.error.lock().unwrap_or_else(|e| e.into_inner()) = None;
            Ok(())
        })();
        if let Err(error) = &result {
            self.stop();
            *self.error.lock().unwrap_or_else(|e| e.into_inner()) = Some(error.clone());
        }
        result
    }

    pub fn stop(&self) {
        let mut child = self.child.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(mut process) = child.take() {
            let _ = process.kill();
            let _ = process.wait();
        }
        self.state.store(0, Ordering::SeqCst);
    }

    pub fn complete(
        &self,
        messages: Value,
        cancel: &AtomicBool,
    ) -> Result<(String, Option<f64>), String> {
        if self.state.load(Ordering::SeqCst) != 2 {
            return Err("O modelo local está desligado.".into());
        }
        let body = json!({
            "messages": messages, "temperature": 0.3, "max_tokens": 256, "stream": false,
            "chat_template_kwargs": { "enable_thinking": false },
            "response_format": { "type": "json_schema", "json_schema": {
                "name": "aura_reply", "strict": true, "schema": {
                    "type": "object", "properties": {
                        "reply": { "type": "string" },
                        "memories": { "type": "array", "items": { "type": "string" }, "maxItems": 2 },
                        "action": { "type": "object", "properties": {
                            "type": { "type": "string", "enum": ["none", "launch_app", "set_volume", "set_brightness", "set_wifi_enabled", "connect_wifi"] },
                            "value": { "type": "string" }
                        }, "required": ["type", "value"], "additionalProperties": false }
                    }, "required": ["reply", "memories", "action"], "additionalProperties": false
                }
            }}
        }).to_string();
        let start = Instant::now();
        let response = request(
            self.port.load(Ordering::SeqCst),
            "POST",
            "/v1/chat/completions",
            &body,
            cancel,
            Duration::from_secs(300),
        )?;
        let value: Value = serde_json::from_str(&response)
            .map_err(|_| "Resposta inválida do servidor local.".to_string())?;
        let content = value["choices"][0]["message"]["content"]
            .as_str()
            .ok_or("O modelo não retornou uma mensagem.")?;
        let speed = value["usage"]["completion_tokens"]
            .as_f64()
            .map(|tokens| tokens / start.elapsed().as_secs_f64().max(0.001));
        Ok((content.to_string(), speed))
    }
}

impl Drop for LocalModel {
    fn drop(&mut self) {
        self.stop();
    }
}

fn request(
    port: u16,
    method: &str,
    path: &str,
    body: &str,
    cancel: &AtomicBool,
    timeout: Duration,
) -> Result<String, String> {
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let mut stream = TcpStream::connect_timeout(&address, Duration::from_millis(700))
        .map_err(|e| e.to_string())?;
    stream
        .set_read_timeout(Some(Duration::from_millis(200)))
        .map_err(|e| e.to_string())?;
    stream
        .set_write_timeout(Some(Duration::from_secs(3)))
        .map_err(|e| e.to_string())?;
    let headers = format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
    stream
        .write_all(headers.as_bytes())
        .and_then(|_| stream.write_all(body.as_bytes()))
        .map_err(|e| e.to_string())?;
    let deadline = Instant::now() + timeout;
    let mut bytes = Vec::new();
    let mut buffer = [0u8; 8192];
    loop {
        if cancel.load(Ordering::SeqCst) {
            return Err("Resposta interrompida.".into());
        }
        if Instant::now() > deadline {
            return Err("Tempo de espera do modelo esgotado.".into());
        }
        match stream.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => {
                bytes.extend_from_slice(&buffer[..count]);
                if bytes.len() > 2 * 1024 * 1024 {
                    return Err("Resposta do servidor excedeu o limite.".into());
                }
            }
            Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                continue
            }
            Err(error) => return Err(error.to_string()),
        }
    }
    let split = bytes
        .windows(4)
        .position(|part| part == b"\r\n\r\n")
        .ok_or("Resposta HTTP incompleta.")?;
    let headers = String::from_utf8_lossy(&bytes[..split]).to_lowercase();
    let status = headers
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .unwrap_or("");
    if status != "200" {
        return Err(format!("Servidor local respondeu HTTP {status}."));
    }
    let body = &bytes[split + 4..];
    let decoded = if headers.contains("transfer-encoding: chunked") {
        decode_chunks(body)?
    } else {
        body.to_vec()
    };
    String::from_utf8(decoded).map_err(|e| e.to_string())
}

fn decode_chunks(mut bytes: &[u8]) -> Result<Vec<u8>, String> {
    let mut result = Vec::new();
    loop {
        let end = bytes
            .windows(2)
            .position(|part| part == b"\r\n")
            .ok_or("Bloco HTTP inválido.")?;
        let size = std::str::from_utf8(&bytes[..end])
            .ok()
            .and_then(|s| usize::from_str_radix(s.split(';').next()?, 16).ok())
            .ok_or("Tamanho HTTP inválido.")?;
        bytes = &bytes[end + 2..];
        if size == 0 {
            return Ok(result);
        }
        if size > bytes.len() || bytes.len() < size + 2 {
            return Err("Bloco HTTP incompleto.".into());
        }
        result.extend_from_slice(&bytes[..size]);
        bytes = &bytes[size + 2..];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_chunked_local_response() {
        let result = decode_chunks(b"5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n").unwrap();
        assert_eq!(result, b"hello world");
        assert!(decode_chunks(b"8\r\nshort").is_err());
    }
}
