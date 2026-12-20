import * as THREE from "three";
import { invoke } from "@tauri-apps/api/core";
import { isAssistantModule, mountAssistantPanel, type AssistantModule, type AuraMood } from "./assistant-ui";
import "./style.css";

type ModuleId = "overview" | "apps" | "audio" | "display" | "wifi" | AssistantModule;
type Snapshot = {
  cpuPercent: number | null;
  memoryPercent: number | null;
  memoryUsedMb: number | null;
  memoryTotalMb: number | null;
  storagePercent: number | null;
  batteryPercent: number | null;
  wifiEnabled: boolean | null;
  wifiName: string | null;
  wifiInterface: string | null;
  audioPercent: number | null;
  audioMuted: boolean | null;
  brightnessPercent: number | null;
};
type AppEntry = { id: string; name: string; icon: string | null };
type WifiEntry = { name: string; uuid: string };

const runningInTauri = "__TAURI_INTERNALS__" in window;
const modules: { id: ModuleId; label: string; icon: string; detail: string }[] = [
  { id: "overview", label: "Visão geral", icon: "◈", detail: "NÚCLEO DO SISTEMA" },
  { id: "apps", label: "Aplicativos", icon: "▦", detail: "APLICATIVOS INSTALADOS" },
  { id: "audio", label: "Áudio", icon: "♫", detail: "SAÍDA DE ÁUDIO" },
  { id: "display", label: "Tela", icon: "▣", detail: "BRILHO DO PAINEL" },
  { id: "wifi", label: "Wi-Fi", icon: "⌁", detail: "REDE SEM FIO" },
];
const assistantModules: { id: AssistantModule; label: string; icon: string; detail: string }[] = [
  { id: "chat", label: "Conversa", icon: "◫", detail: "ASSISTENTE LOCAL" },
  { id: "memory", label: "Memória", icon: "◇", detail: "PREFERÊNCIAS LOCAIS" },
  { id: "projects", label: "Projetos", icon: "▱", detail: "CONTEXTO DE PROJETOS" },
  { id: "routines", label: "Rotinas", icon: "◷", detail: "AÇÕES AGENDADAS" },
  { id: "voice", label: "Voz", icon: "♫", detail: "SÍNTESE LOCAL" },
  { id: "model", label: "Modelo", icon: "◎", detail: "CONFIGURAÇÃO LOCAL" },
];
const allModules = [...modules, ...assistantModules];

const app = document.querySelector<HTMLDivElement>("#app")!;
app.innerHTML = `
  <canvas class="matrix-rain" aria-hidden="true"></canvas>
  <div class="shell">
    <header class="topbar">
      <a class="brand" href="#overview" aria-label="Aura, visão geral">
        <span class="brand-mark"><i></i><i></i><i></i></span>
        <span><strong>AURA</strong><small>LOCAL SYSTEM INTELLIGENCE</small></span>
      </a>
      <div class="top-status"><span class="pulse-dot"></span><span id="connection-label">${runningInTauri ? "NÚCLEO LOCAL CONECTADO" : "MODO DE DEMONSTRAÇÃO"}</span></div>
      <div class="top-right"><span class="build-tag">ARCH LINUX <b>·</b> 01</span><time id="clock">--:--:--</time><button id="background-aura" class="window-control" title="Minimizar Aura" aria-label="Minimizar Aura">−</button><button id="quit-aura" class="window-control" title="Sair do Aura" aria-label="Sair do Aura">×</button></div>
    </header>
    <main class="workspace">
      <aside class="rail" aria-label="Módulos do Aura">
        <div class="rail-label">MÓDULOS</div>
        <nav id="module-nav"></nav>
        <div class="rail-bottom"><span class="rail-orbit">◎</span><span>CORE<br/>ONLINE</span></div>
      </aside>
      <section class="main-stage">
        <div class="section-head">
          <div><p class="eyebrow" id="module-detail">NÚCLEO DO SISTEMA</p><h1 id="page-title">Visão geral</h1></div>
          <div class="session-state"><span class="state-bars"><i></i><i></i><i></i><i></i></span><span>SESSÃO PROTEGIDA</span></div>
        </div>
        <div class="hero-layout">
          <div class="globe-card">
            <div class="globe-topline"><span>MAPA DO SISTEMA</span><span class="live-label"><i></i> AO VIVO</span></div>
            <div class="globe-area" id="globe-area">
              <div class="globe-fallback" aria-hidden="true"><div class="fallback-core"><span>A</span></div><i></i><i></i><i></i></div>
              <div class="globe-caption"><span class="caption-kicker">AURA // CORE</span><strong id="globe-state">Consciência local</strong><small>ESTADO DO DISPOSITIVO EM TEMPO REAL</small></div>
            </div>
            <div class="globe-legend"><span><i class="legend-green"></i> NORMAL</span><span><i class="legend-cyan"></i> MÓDULO ATIVO</span><span id="sample-time">ATUALIZANDO…</span></div>
          </div>
          <aside class="readout" aria-label="Estado do sistema">
            <div class="readout-head"><span>LEITURAS DO NÚCLEO</span><span class="tiny-cross">✣</span></div>
            <div class="metric-row"><div class="metric-icon">⌁</div><div class="metric-info"><span>PROCESSADOR</span><strong id="cpu-value">—</strong><div class="meter"><i id="cpu-meter"></i></div></div><small id="cpu-note">CPU</small></div>
            <div class="metric-row"><div class="metric-icon">▤</div><div class="metric-info"><span>MEMÓRIA</span><strong id="memory-value">—</strong><div class="meter"><i id="memory-meter"></i></div></div><small id="memory-note">RAM</small></div>
            <div class="metric-row"><div class="metric-icon">◒</div><div class="metric-info"><span>ARMAZENAMENTO</span><strong id="storage-value">—</strong><div class="meter"><i id="storage-meter"></i></div></div><small>ROOT</small></div>
            <div class="metric-row"><div class="metric-icon">⌑</div><div class="metric-info"><span>ENERGIA</span><strong id="battery-value">—</strong><div class="meter"><i id="battery-meter"></i></div></div><small>BAT</small></div>
            <div class="readout-foot"><span class="foot-square"></span><span id="health-label">COLETANDO TELEMETRIA</span><span class="readout-foot-right">SYS.01</span></div>
          </aside>
        </div>
        <section class="module-panel" id="module-panel" aria-live="polite"></section>
      </section>
      <aside class="event-panel">
        <div class="event-head"><div><p class="eyebrow">SISTEMA DE EVENTOS</p><h2>Fluxo local</h2></div><span class="event-count" id="event-count">00</span></div>
        <div class="event-summary"><span class="summary-orb"></span><div><strong id="summary-title">Núcleo em inicialização</strong><small id="summary-copy">Aguardando primeira leitura do sistema</small></div></div>
        <div id="system-suggestion" class="system-suggestion" hidden></div>
        <div class="event-list" id="event-list"></div>
        <div class="event-bottom"><span class="event-lock">▣</span><span>NENHUM DADO ENVIADO<br/>PARA SERVIÇOS EXTERNOS</span><span class="matrix-glyph">⟊</span></div>
      </aside>
    </main>
    <footer class="footer"><span><i></i> ASSISTENTE LOCAL <b>·</b> AURA 0.2</span><span>BUILD 0.2.0 <b>·</b> ARCH LINUX</span><span>LOCAL FIRST <b>·</b> MATRIX MODE</span></footer>
    <div class="toast" id="toast" role="status" aria-live="polite"></div>
    <dialog id="confirm-dialog" class="confirm-dialog"><form method="dialog"><span class="dialog-kicker">CONFIRMAÇÃO DE AÇÃO</span><h2 id="confirm-title">Confirmar alteração?</h2><p id="confirm-copy"></p><div class="dialog-actions"><button class="button quiet" value="cancel">CANCELAR</button><button class="button danger" id="confirm-accept" value="confirm">CONTINUAR</button></div></form></dialog>
  </div>`;

let selectedModule: ModuleId = "overview";
let latest: Snapshot | null = null;
let applications: AppEntry[] = runningInTauri ? [] : [
  { id: "firefox.desktop", name: "Firefox", icon: null },
  { id: "org.gnome.Nautilus.desktop", name: "Arquivos", icon: null },
  { id: "org.gnome.Terminal.desktop", name: "Terminal", icon: null },
];
let savedWifi: WifiEntry[] = runningInTauri ? [] : [
  { name: "AURA-LAB", uuid: "demo-aura-lab" },
  { name: "Rede salva", uuid: "demo-saved-network" },
];
let events: { time: string; text: string; kind: "normal" | "action" | "warn" }[] = [];
let toastTimer = 0;
let currentConfirm: (() => Promise<void>) | null = null;
let currentMood: AuraMood = "ready";
let suggestionVisible = false;
let highCpuSince = 0;
let dismissedSuggestion = "";
let lastAssistantEvent = 0;
const demo: Snapshot = {
  cpuPercent: 18, memoryPercent: 46, memoryUsedMb: 7110, memoryTotalMb: 15360,
  storagePercent: 62, batteryPercent: 84, wifiEnabled: true, wifiName: "Rede local",
  wifiInterface: "wlp0s20f3", audioPercent: 32, audioMuted: false, brightnessPercent: 68,
};

const nav = document.querySelector<HTMLElement>("#module-nav")!;
nav.innerHTML = allModules.map((item) => `<button class="nav-item ${item.id === selectedModule ? "active" : ""}" data-module="${item.id}" aria-label="${item.label}" title="${item.label}"><span>${item.icon}</span><small>${item.label}</small></button>`).join("");
nav.querySelectorAll<HTMLButtonElement>("[data-module]").forEach((button) => button.addEventListener("click", () => selectModule(button.dataset.module as ModuleId)));

function esc(value: string): string {
  return value.replace(/[&<>"']/g, (char) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[char]!);
}

function now(): string { return new Date().toLocaleTimeString("pt-BR", { hour12: false }); }
function log(text: string, kind: "normal" | "action" | "warn" = "normal") {
  events.unshift({ time: now(), text, kind });
  events = events.slice(0, 8);
  document.querySelector("#event-count")!.textContent = String(events.length).padStart(2, "0");
  document.querySelector("#event-list")!.innerHTML = events.map((event) => `<div class="event-item ${event.kind}"><span class="event-marker"></span><time>${event.time}</time><p>${esc(event.text)}</p></div>`).join("");
}
function toast(message: string, error = false) {
  const element = document.querySelector<HTMLElement>("#toast")!;
  element.textContent = message;
  element.className = `toast show ${error ? "error" : ""}`;
  window.clearTimeout(toastTimer);
  toastTimer = window.setTimeout(() => element.classList.remove("show"), 3100);
}

function setMood(mood: AuraMood) {
  currentMood = mood;
  const effective = mood === "ready" && suggestionVisible ? "pending" : mood;
  orbit?.setMood(effective);
  document.querySelector("#globe-state")!.textContent = {
    ready: "Consciência local", processing: "Processando", pending: "Aguardando decisão", error: "Atenção necessária",
  }[effective];
}

function updateSuggestion(snapshot: Snapshot) {
  if ((snapshot.cpuPercent ?? 0) > 90) highCpuSince ||= Date.now();
  else highCpuSince = 0;
  const issue = snapshot.batteryPercent != null && snapshot.batteryPercent <= 20 ? "battery"
    : highCpuSince && Date.now() - highCpuSince >= 60000 ? "cpu" : "";
  const box = document.querySelector<HTMLElement>("#system-suggestion")!;
  if (!issue) {
    box.hidden = true; dismissedSuggestion = ""; suggestionVisible = false; setMood(currentMood); return;
  }
  if (issue === dismissedSuggestion) { box.hidden = true; suggestionVisible = false; setMood(currentMood); return; }
  if (box.dataset.issue === issue && !box.hidden) return;
  box.dataset.issue = issue;
  box.hidden = false;
  suggestionVisible = true;
  setMood(currentMood);
  box.innerHTML = '<small>SUGESTÃO DO AURA</small><p></p><div><button class="button" data-view>VER</button><button class="text-button" data-dismiss>DISPENSAR</button></div>';
  box.querySelector("p")!.textContent = issue === "battery" ? "Bateria baixa. Você pode reduzir o brilho." : "CPU com uso elevado há um minuto. Confira as leituras.";
  box.querySelector("[data-view]")!.addEventListener("click", () => selectModule(issue === "battery" ? "display" : "overview"));
  box.querySelector("[data-dismiss]")!.addEventListener("click", () => {
    dismissedSuggestion = issue; box.hidden = true; suggestionVisible = false; setMood(currentMood);
  });
}

async function pollAssistantEvents() {
  if (!runningInTauri) return;
  try {
    const items = await call<{ id: number; text: string; kind: string }[]>("assistant_events");
    for (const item of items.filter((entry) => entry.id > lastAssistantEvent).reverse()) {
      log(item.text, item.kind === "warn" ? "warn" : "action");
      lastAssistantEvent = item.id;
    }
  } catch { /* O painel principal continua disponível. */ }
}

function selectModule(id: ModuleId) {
  selectedModule = id;
  document.querySelectorAll(".nav-item").forEach((button) => button.classList.toggle("active", (button as HTMLElement).dataset.module === id));
  const item = allModules.find((module) => module.id === id)!;
  document.querySelector("#module-detail")!.textContent = item.detail;
  document.querySelector("#page-title")!.textContent = item.label;
  renderPanel();
  orbit?.setFocus(id);
}

function renderPanel() {
  const panel = document.querySelector<HTMLElement>("#module-panel")!;
  if (isAssistantModule(selectedModule)) {
    mountAssistantPanel(panel, selectedModule, {
      native: runningInTauri,
      notify: (message, error = false) => { toast(message, error); log(message, error ? "warn" : "action"); },
      mood: (mood) => setMood(mood),
      open: (id) => selectModule(id),
      confirm: (title, copy, run) => confirmAction(title, copy, run),
    });
    return;
  }
  delete panel.dataset.assistant;
  if (selectedModule === "overview") {
    panel.innerHTML = `<div class="panel-heading"><div><p class="eyebrow">INTERFACES DE CONTROLE</p><h2>Seu sistema, em um só lugar.</h2></div><span class="panel-tag">LOCAL // 01</span></div><button class="assistant-entry" data-open="chat"><span>◫</span><strong>Abrir conversa com o Aura</strong><b>↗</b></button><div class="quick-modules">${modules.slice(1).map((item) => `<button class="quick-card" data-open="${item.id}"><span class="quick-icon">${item.icon}</span><span><strong>${item.label}</strong><small>${item.id === "apps" ? "Inicie um aplicativo instalado" : item.id === "audio" ? "Volume e silêncio" : item.id === "display" ? "Brilho da tela" : "Rádio e redes salvas"}</small></span><b>↗</b></button>`).join("")}</div><div class="system-note"><span class="note-symbol">⌘</span><span><b>Um sistema que explica cada ação.</b><small>O assistente usa a memória local e propõe ações que você pode executar.</small></span><span class="note-code">AURA / CORE</span></div>`;
    panel.querySelectorAll<HTMLButtonElement>("[data-open]").forEach((button) => button.addEventListener("click", () => selectModule(button.dataset.open as ModuleId)));
    return;
  }
  if (selectedModule === "apps") {
    panel.innerHTML = `<div class="panel-heading"><div><p class="eyebrow">CATÁLOGO LOCAL</p><h2>Aplicativos</h2></div><button class="button" id="reload-apps">↻ ATUALIZAR</button></div><div class="app-grid">${applications.length ? applications.map((entry) => `<button class="app-card" data-launch="${esc(entry.id)}"><span class="app-letter">${esc(entry.name.slice(0, 1).toUpperCase())}</span><span><strong>${esc(entry.name)}</strong><small>APLICATIVO INSTALADO</small></span><b>ABRIR ↗</b></button>`).join("") : `<div class="empty-state">${runningInTauri ? "Buscando aplicativos instalados…" : "A demonstração não acessa os aplicativos do laptop."}</div>`}</div>`;
    panel.querySelector("#reload-apps")?.addEventListener("click", () => void loadApps());
    panel.querySelectorAll<HTMLButtonElement>("[data-launch]").forEach((button) => button.addEventListener("click", () => void launchApp(button.dataset.launch!)));
    return;
  }
  if (selectedModule === "audio") {
    const percent = latest?.audioPercent ?? 0;
    const muted = latest?.audioMuted ?? false;
    panel.innerHTML = `<div class="panel-heading"><div><p class="eyebrow">MIXER DO SISTEMA</p><h2>Áudio</h2></div><span class="panel-tag">${latest?.audioPercent == null ? "DISPOSITIVO INDISPONÍVEL" : "SAÍDA PADRÃO"}</span></div><div class="control-card audio-card"><div class="control-icon">♫</div><div class="control-main"><div class="control-title"><div><strong>Volume principal</strong><small>DISPOSITIVO DE SAÍDA PADRÃO</small></div><b id="volume-label">${latest?.audioPercent == null ? "—" : `${Math.round(percent)}%`}</b></div><input id="volume-slider" class="range-control" type="range" min="0" max="100" value="${Math.round(percent)}" ${latest?.audioPercent == null ? "disabled" : ""} aria-label="Volume" /><div class="control-actions"><button class="button" id="mute-button" ${latest?.audioPercent == null ? "disabled" : ""}>${muted ? "ATIVAR ÁUDIO" : "SILENCIAR"}</button><span class="inline-state"><i class="${muted ? "muted" : ""}"></i>${muted ? "SILENCIADO" : "ATIVO"}</span></div></div></div><p class="module-hint">Ajustes de volume são aplicados diretamente ao mixer local.</p>`;
    const slider = panel.querySelector<HTMLInputElement>("#volume-slider");
    slider?.addEventListener("input", () => { panel.querySelector("#volume-label")!.textContent = `${slider.value}%`; });
    slider?.addEventListener("change", () => void changeVolume(Number(slider.value)));
    panel.querySelector("#mute-button")?.addEventListener("click", () => void changeMute(!muted));
    return;
  }
  if (selectedModule === "display") {
    const percent = latest?.brightnessPercent ?? 0;
    panel.innerHTML = `<div class="panel-heading"><div><p class="eyebrow">PAINEL INTEGRADO</p><h2>Brilho da tela</h2></div><span class="panel-tag">${latest?.brightnessPercent == null ? "CONTROLE INDISPONÍVEL" : "CONTROLE LOCAL"}</span></div><div class="control-card display-card"><div class="sun-dial">☼</div><div class="control-main"><div class="control-title"><div><strong>Brilho</strong><small>AJUSTE DO PAINEL PRINCIPAL</small></div><b id="brightness-label">${latest?.brightnessPercent == null ? "—" : `${Math.round(percent)}%`}</b></div><input id="brightness-slider" class="range-control" type="range" min="1" max="100" value="${Math.max(1, Math.round(percent))}" ${latest?.brightnessPercent == null ? "disabled" : ""} aria-label="Brilho da tela" /><div class="control-actions"><span class="inline-state"><i></i>VALOR ATUAL</span><span class="action-note">Aplicado imediatamente</span></div></div></div><p class="module-hint">O controle aparece quando o sistema expõe um painel de brilho e a sessão tem permissão para ajustá-lo.</p>`;
    const slider = panel.querySelector<HTMLInputElement>("#brightness-slider");
    slider?.addEventListener("input", () => { panel.querySelector("#brightness-label")!.textContent = `${slider.value}%`; });
    slider?.addEventListener("change", () => void changeBrightness(Number(slider.value)));
    return;
  }
  const enabled = latest?.wifiEnabled ?? false;
  const wifiName = latest?.wifiName;
  panel.innerHTML = `<div class="panel-heading"><div><p class="eyebrow">GERENCIADOR DE REDE</p><h2>Wi-Fi</h2></div><span class="panel-tag">${latest?.wifiEnabled == null ? "NETWORKMANAGER INDISPONÍVEL" : enabled ? "RÁDIO ATIVO" : "RÁDIO DESATIVADO"}</span></div><div class="wifi-state-card"><div class="wifi-symbol ${enabled ? "on" : ""}">⌁</div><div class="wifi-current"><small>ESTADO DA CONEXÃO</small><strong>${enabled ? esc(wifiName || "Rádio Wi-Fi ativo") : "Wi-Fi desligado"}</strong><span>${esc(latest?.wifiInterface || "Interface não detectada")}</span></div><button class="button ${enabled ? "danger-outline" : ""}" id="wifi-toggle" ${latest?.wifiEnabled == null ? "disabled" : ""}>${enabled ? "DESLIGAR WI-FI" : "LIGAR WI-FI"}</button></div><div class="saved-networks"><div class="saved-heading"><span>REDES SALVAS</span><button class="text-button" id="refresh-wifi">ATUALIZAR ↻</button></div>${savedWifi.length ? savedWifi.map((network) => `<button class="network-row" data-connect="${esc(network.uuid)}"><span class="network-mark">⌁</span><strong>${esc(network.name)}</strong><small>CONECTAR</small><b>↗</b></button>`).join("") : `<div class="empty-state">${runningInTauri ? "Carregando redes salvas…" : "Redes locais aparecem aqui na versão desktop."}</div>`}</div><p class="module-hint">Ligar, desligar ou trocar a rede pede confirmação porque pode interromper a conexão.</p>`;
  panel.querySelector("#wifi-toggle")?.addEventListener("click", () => confirmAction(enabled ? "Desligar o Wi-Fi?" : "Ligar o Wi-Fi?", enabled ? "A conexão atual pode ser interrompida." : "O sistema poderá se conectar a uma rede salva.", () => setWifiEnabled(!enabled)));
  panel.querySelector("#refresh-wifi")?.addEventListener("click", () => void loadWifi());
  panel.querySelectorAll<HTMLButtonElement>("[data-connect]").forEach((button) => button.addEventListener("click", () => {
    const network = savedWifi.find((item) => item.uuid === button.dataset.connect);
    if (network) confirmAction(`Conectar a ${network.name}?`, "A conexão atual pode ser substituída.", () => connectWifi(network.uuid));
  }));
}

function setMetric(id: string, value: number | null, suffix = "%") {
  const node = document.querySelector<HTMLElement>(`#${id}-value`)!;
  const meter = document.querySelector<HTMLElement>(`#${id}-meter`)!;
  node.textContent = value == null ? "—" : `${Math.round(value)}${suffix}`;
  meter.style.width = value == null ? "0%" : `${Math.max(1, Math.min(value, 100))}%`;
  meter.classList.toggle("meter-warn", value != null && value > 82);
}
function renderSnapshot(snapshot: Snapshot) {
  latest = snapshot;
  setMetric("cpu", snapshot.cpuPercent);
  setMetric("memory", snapshot.memoryPercent);
  setMetric("storage", snapshot.storagePercent);
  setMetric("battery", snapshot.batteryPercent);
  document.querySelector("#memory-note")!.textContent = snapshot.memoryUsedMb == null || snapshot.memoryTotalMb == null ? "RAM" : `${(snapshot.memoryUsedMb / 1024).toFixed(1)} / ${(snapshot.memoryTotalMb / 1024).toFixed(1)} GB`;
  document.querySelector("#cpu-note")!.textContent = "CPU";
  const allMetrics = [snapshot.cpuPercent, snapshot.memoryPercent, snapshot.storagePercent];
  const health = allMetrics.some((value) => value != null && value > 90) ? "RECURSO EM USO ELEVADO" : "SISTEMA OPERANDO NORMALMENTE";
  document.querySelector("#health-label")!.textContent = health;
  document.querySelector("#summary-title")!.textContent = health === "SISTEMA OPERANDO NORMALMENTE" ? "Núcleo estável" : "Atenção ao sistema";
  document.querySelector("#summary-copy")!.textContent = `CPU ${snapshot.cpuPercent == null ? "—" : Math.round(snapshot.cpuPercent) + "%"} · RAM ${snapshot.memoryPercent == null ? "—" : Math.round(snapshot.memoryPercent) + "%"} · ${snapshot.wifiEnabled ? "Wi-Fi ativo" : snapshot.wifiEnabled === false ? "Wi-Fi desligado" : "Wi-Fi —"}`;
  document.querySelector("#sample-time")!.textContent = `LEITURA ${now()}`;
  updateSuggestion(snapshot);
  const editingSlider = document.activeElement instanceof HTMLInputElement &&
    (document.activeElement.id === "volume-slider" || document.activeElement.id === "brightness-slider");
  if (!isAssistantModule(selectedModule) && (selectedModule === "overview" || !editingSlider)) renderPanel();
  orbit?.setActivity(snapshot.cpuPercent ?? 0);
}

async function call<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  if (!runningInTauri) throw new Error("Esta ação precisa do aplicativo Aura no Linux.");
  return invoke<T>(command, args);
}
async function refreshSnapshot() {
  try {
    const snapshot = runningInTauri ? await call<Snapshot>("get_system_snapshot") : demo;
    renderSnapshot(snapshot);
  } catch (error) {
    toast(`Falha ao ler o sistema: ${String(error)}`, true);
    log("Falha ao atualizar o estado do sistema", "warn");
  }
}
async function loadApps() {
  if (!runningInTauri) { applications = []; renderPanel(); return; }
  try { applications = await call<AppEntry[]>("list_applications"); renderPanel(); }
  catch (error) { toast(`Não foi possível listar aplicativos: ${String(error)}`, true); }
}
async function loadWifi() {
  if (!runningInTauri) { savedWifi = []; renderPanel(); return; }
  try { savedWifi = await call<WifiEntry[]>("list_saved_wifi"); renderPanel(); }
  catch (error) { toast(`Não foi possível ler as redes: ${String(error)}`, true); }
}
async function action(label: string, command: string, args?: Record<string, unknown>) {
  try {
    if (runningInTauri) await call<void>(command, args);
    else {
      if (command === "set_volume") demo.audioPercent = Number(args?.percent);
      if (command === "set_mute") demo.audioMuted = Boolean(args?.muted);
      if (command === "set_brightness") demo.brightnessPercent = Number(args?.percent);
      if (command === "set_wifi_enabled") demo.wifiEnabled = Boolean(args?.enabled);
      if (command === "connect_saved_wifi") {
        demo.wifiEnabled = true;
        demo.wifiName = savedWifi.find((network) => network.uuid === args?.uuid)?.name ?? demo.wifiName;
      }
    }
    log(label, "action"); toast(label);
    await refreshSnapshot();
    renderPanel();
    if (selectedModule === "wifi") await loadWifi();
  } catch (error) { log(`Ação não concluída: ${label}`, "warn"); toast(String(error), true); }
}
function launchApp(id: string) { return action("Aplicativo iniciado", "launch_application", { id }); }
function changeVolume(percent: number) { return action(`Volume ajustado para ${percent}%`, "set_volume", { percent }); }
function changeMute(muted: boolean) { return action(muted ? "Áudio silenciado" : "Áudio ativado", "set_mute", { muted }); }
function changeBrightness(percent: number) { return action(`Brilho ajustado para ${percent}%`, "set_brightness", { percent }); }
function setWifiEnabled(enabled: boolean) { return action(enabled ? "Wi-Fi ativado" : "Wi-Fi desativado", "set_wifi_enabled", { enabled }); }
function connectWifi(uuid: string) { return action("Conexão à rede salva iniciada", "connect_saved_wifi", { uuid }); }

function confirmAction(title: string, copy: string, run: () => Promise<void>) {
  const dialog = document.querySelector<HTMLDialogElement>("#confirm-dialog")!;
  document.querySelector("#confirm-title")!.textContent = title;
  document.querySelector("#confirm-copy")!.textContent = copy;
  currentConfirm = run;
  dialog.returnValue = "";
  dialog.showModal();
}
document.querySelector("#confirm-dialog")!.addEventListener("close", () => {
  if ((document.querySelector<HTMLDialogElement>("#confirm-dialog")!.returnValue === "confirm") && currentConfirm) void currentConfirm();
  currentConfirm = null;
});
document.querySelector("#confirm-accept")!.addEventListener("click", () => { document.querySelector<HTMLDialogElement>("#confirm-dialog")!.returnValue = "confirm"; });

class MatrixRain {
  private ctx: CanvasRenderingContext2D;
  private drops: number[] = [];
  private width = 0;
  private height = 0;
  private frame = 0;
  private raf = 0;
  constructor(private canvas: HTMLCanvasElement) {
    this.ctx = canvas.getContext("2d")!;
    this.resize();
    window.addEventListener("resize", () => this.resize());
    document.addEventListener("visibilitychange", () => document.hidden ? cancelAnimationFrame(this.raf) : this.draw());
    this.draw();
  }
  private resize() {
    const ratio = Math.min(window.devicePixelRatio || 1, 1.5);
    this.width = window.innerWidth; this.height = window.innerHeight;
    this.canvas.width = Math.floor(this.width * ratio); this.canvas.height = Math.floor(this.height * ratio);
    this.canvas.style.width = `${this.width}px`; this.canvas.style.height = `${this.height}px`;
    this.ctx.setTransform(ratio, 0, 0, ratio, 0, 0);
    const columns = Math.ceil(this.width / 24);
    this.drops = Array.from({ length: columns }, () => Math.random() * -35);
  }
  private draw = () => {
    if (document.hidden) return;
    this.raf = requestAnimationFrame(this.draw);
    if (++this.frame % 3 !== 0 || window.matchMedia("(prefers-reduced-motion: reduce)").matches) return;
    this.ctx.fillStyle = "rgba(3, 8, 6, 0.12)";
    this.ctx.fillRect(0, 0, this.width, this.height);
    this.ctx.font = "12px monospace";
    this.ctx.fillStyle = "rgba(49, 255, 117, 0.17)";
    this.drops.forEach((drop, index) => {
      const glyph = Math.random() > 0.5 ? "01" : "¦";
      this.ctx.fillText(glyph, index * 24, drop * 18);
      if (drop * 18 > this.height && Math.random() > 0.978) this.drops[index] = 0;
      else this.drops[index]++;
    });
  };
}

class OrbitalCore {
  private renderer: THREE.WebGLRenderer | null = null;
  private scene = new THREE.Scene();
  private camera = new THREE.PerspectiveCamera(37, 1, 0.1, 100);
  private root = new THREE.Group();
  private pulse: THREE.Mesh | null = null;
  private shellMaterial: THREE.MeshBasicMaterial | null = null;
  private mood: AuraMood = "ready";
  private nodes: THREE.Mesh[] = [];
  private raf = 0;
  private frame = 0;
  private activeId = "overview";
  private activity = 0.2;
  constructor(host: HTMLElement) {
    const fallback = host.querySelector<HTMLElement>(".globe-fallback");
    try {
      this.renderer = new THREE.WebGLRenderer({ alpha: true, antialias: true, powerPreference: "low-power" });
    } catch { return; }
    fallback?.remove();
    this.renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, 1.5));
    this.renderer.setSize(host.clientWidth, host.clientHeight);
    this.renderer.setClearColor(0x000000, 0);
    this.renderer.outputColorSpace = THREE.SRGBColorSpace;
    this.renderer.domElement.className = "globe-canvas";
    this.renderer.domElement.setAttribute("aria-hidden", "true");
    host.prepend(this.renderer.domElement);
    this.camera.position.set(0, 0.06, 5.5);
    this.scene.add(new THREE.AmbientLight(0x72ffb2, 1.5));
    const key = new THREE.PointLight(0x22ffaa, 19, 14); key.position.set(2.8, 2.5, 4); this.scene.add(key);
    const fill = new THREE.PointLight(0x35c9f2, 8, 12); fill.position.set(-3, -1.5, 2); this.scene.add(fill);
    this.scene.add(this.root);
    const shell = new THREE.Mesh(new THREE.SphereGeometry(1.12, 36, 28), new THREE.MeshBasicMaterial({ color: 0x20dc83, wireframe: true, transparent: true, opacity: 0.36 }));
    this.shellMaterial = shell.material;
    this.root.add(shell);
    const core = new THREE.Mesh(new THREE.SphereGeometry(0.88, 32, 24), new THREE.MeshStandardMaterial({ color: 0x071a12, emissive: 0x07592f, emissiveIntensity: 0.85, roughness: 0.38, metalness: 0.32, transparent: true, opacity: 0.82 }));
    this.root.add(core);
    const inner = new THREE.Mesh(new THREE.SphereGeometry(0.61, 24, 18), new THREE.MeshBasicMaterial({ color: 0x22ee83, wireframe: true, transparent: true, opacity: 0.14 }));
    this.root.add(inner);
    this.pulse = new THREE.Mesh(new THREE.SphereGeometry(0.35, 24, 18), new THREE.MeshBasicMaterial({ color: 0x21ff87, transparent: true, opacity: 0.16 }));
    this.root.add(this.pulse);
    for (let i = 0; i < 3; i++) {
      const ring = new THREE.Mesh(new THREE.TorusGeometry(1.37 + i * 0.12, 0.006, 4, 120), new THREE.MeshBasicMaterial({ color: i === 1 ? 0x20ef87 : 0x28b9a0, transparent: true, opacity: i === 1 ? 0.44 : 0.2 }));
      ring.rotation.x = 1.03 + i * 0.15; ring.rotation.y = i * 0.51; this.root.add(ring);
    }
    const points: THREE.Vector3[] = [];
    for (let i = 0; i < 250; i++) {
      const y = 1 - (i / 249) * 2;
      const radius = Math.sqrt(1 - y * y);
      const theta = Math.PI * (1 + Math.sqrt(5)) * i;
      points.push(new THREE.Vector3(Math.cos(theta) * radius, y, Math.sin(theta) * radius).multiplyScalar(1.14));
    }
    const pointGeometry = new THREE.BufferGeometry().setFromPoints(points);
    const dots = new THREE.Points(pointGeometry, new THREE.PointsMaterial({ color: 0x76ffab, size: 0.022, transparent: true, opacity: 0.7, sizeAttenuation: true }));
    this.root.add(dots);
    const positions = [new THREE.Vector3(0.06, 1.07, 0.34), new THREE.Vector3(0.91, 0.47, 0.32), new THREE.Vector3(-0.93, 0.04, 0.56), new THREE.Vector3(0.25, -0.85, 0.7), new THREE.Vector3(-0.28, -0.55, -0.8)];
    positions.forEach((position, index) => {
      const node = new THREE.Mesh(new THREE.SphereGeometry(index === 0 ? 0.09 : 0.06, 12, 10), new THREE.MeshBasicMaterial({ color: index === 1 ? 0x50dbff : 0x66ff9a, transparent: true, opacity: 0.95 }));
      node.position.copy(position); this.root.add(node); this.nodes.push(node);
    });
    const resize = () => {
      if (!this.renderer) return;
      this.camera.aspect = host.clientWidth / Math.max(host.clientHeight, 1);
      this.camera.updateProjectionMatrix();
      this.renderer.setSize(host.clientWidth, host.clientHeight);
    };
    new ResizeObserver(resize).observe(host);
    document.addEventListener("visibilitychange", () => document.hidden ? cancelAnimationFrame(this.raf) : this.animate());
    this.animate();
  }
  private animate = () => {
    if (!this.renderer || document.hidden) return;
    this.raf = requestAnimationFrame(this.animate);
    if (++this.frame % 2 !== 0) return;
    const time = performance.now() * 0.001;
    const reduced = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    const moodColor = { ready: 0x20dc83, processing: 0x35c9f2, pending: 0xf3bc58, error: 0xff5555 }[this.mood];
    this.shellMaterial?.color.set(moodColor);
    this.root.rotation.y = reduced ? 0 : time * 0.035;
    this.root.rotation.x = Math.sin(time * 0.12) * 0.035;
    const scale = 1 + Math.sin(time * 1.45) * (0.018 + this.activity * 0.013);
    this.pulse?.scale.setScalar(scale);
    this.nodes.forEach((node, index) => {
      const focused = (this.activeId === "apps" && index === 1) || (this.activeId === "audio" && index === 2) || (this.activeId === "display" && index === 3) || (this.activeId === "wifi" && index === 4) || (this.activeId === "overview" && index === 0) || (this.activeId === "chat" && index === 0) || (this.activeId === "memory" && index === 1) || (this.activeId === "projects" && index === 2) || (this.activeId === "routines" && index === 3) || (this.activeId === "model" && index === 4) || (this.activeId === "voice" && index === 0);
      (node.material as THREE.MeshBasicMaterial).color.set(focused ? 0x7ceaff : (index === 4 ? 0x48d5a0 : 0x57ff91));
      node.scale.setScalar(focused ? 1.35 + Math.sin(time * 3) * 0.12 : 1);
    });
    this.renderer.render(this.scene, this.camera);
  };
  setFocus(id: ModuleId) { this.activeId = id; }
  setActivity(value: number) { this.activity = Math.max(0, Math.min(value / 100, 1)); }
  setMood(mood: AuraMood) { this.mood = mood; }
}

new MatrixRain(document.querySelector<HTMLCanvasElement>(".matrix-rain")!);
const globeArea = document.querySelector<HTMLElement>("#globe-area")!;
const orbit = new OrbitalCore(globeArea);
renderPanel();
log("Aura iniciou em modo local", "normal");
log(runningInTauri ? "Conectado ao sistema Arch" : "Prévia visual: dados simulados", runningInTauri ? "action" : "warn");
document.querySelector("#clock")!.textContent = now();
window.setInterval(() => { document.querySelector("#clock")!.textContent = now(); }, 1000);
void refreshSnapshot();
if (runningInTauri) { void loadApps(); void loadWifi(); }
window.setInterval(() => { if (!document.hidden) void refreshSnapshot(); }, 2000);
void pollAssistantEvents();
window.setInterval(() => { if (!document.hidden) void pollAssistantEvents(); }, 10000);

document.querySelector("#background-aura")?.addEventListener("click", () => {
  if (runningInTauri) void invoke("background_window").catch(error => toast(String(error), true));
});
document.querySelector("#quit-aura")?.addEventListener("click", () => {
  if (runningInTauri) confirmAction("Sair do Aura?", "As rotinas deixarão de executar até você abrir o Aura novamente.", async () => { await invoke("quit_aura"); });
});
async function refreshVoiceState() {
  if (!runningInTauri || document.hidden) return;
  try {
    const status = await invoke<{ speaking: boolean; quiet: boolean; config: { dnd: boolean; dndManual: boolean; muted: boolean } }>("voice_status");
    document.body.classList.toggle("aura-speaking", status.speaking);
    document.body.classList.toggle("aura-quiet", status.quiet);
    const label = document.querySelector("#connection-label");
    if (label) label.textContent = status.speaking ? "AURA FALANDO" : status.quiet ? "NÃO PERTURBE" : "NÚCLEO LOCAL CONECTADO";
  } catch { /* O núcleo pode estar encerrando. */ }
}
window.setInterval(() => void refreshVoiceState(), 1500);
document.addEventListener("visibilitychange", () => { if (!document.hidden) void refreshVoiceState(); });
