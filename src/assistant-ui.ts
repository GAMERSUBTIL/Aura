import { invoke } from "@tauri-apps/api/core";

export type AssistantModule = "chat" | "memory" | "projects" | "routines" | "model" | "voice";
export type AuraMood = "ready" | "processing" | "pending" | "error";
export function isAssistantModule(id: string): id is AssistantModule {
  return ["chat", "memory", "projects", "routines", "model", "voice"].includes(id);
}

type Options = {
  native: boolean;
  notify: (message: string, error?: boolean) => void;
  mood: (mood: AuraMood) => void;
  open: (module: AssistantModule) => void;
  confirm: (title: string, copy: string, run: () => Promise<void>) => void;
};
type Message = { id: number; role: "user" | "assistant"; content: string };
type Proposal = { id: number; label: string; disruptive: boolean };
type Schedule = { id: number; kind: string; label: string; time: string; daily: boolean; status: string; actions: Action[]; nextAt: number };
type VoiceConfig = { executable: string; model: string; volume: number; speed: number; muted: boolean; dnd: boolean; dndManual: boolean; dndStart: string; dndEnd: string };
type VoiceStatus = { config: VoiceConfig; speaking: boolean; error: string | null };
type ChatResult = { schedule: Schedule | null; message: Message; proposal: Proposal | null; tokensPerSecond: number | null; elapsedMs: number };
type Memory = { id: number; kind: string; text: string };
type Project = { id: number; path: string; files: number };
type Action = { type: "launch_app"; value: string } | { type: "set_volume" | "set_brightness"; value: number };
type Routine = { id: number; name: string; time: string; actions: Action[]; enabled: boolean };
type App = { id: string; name: string };
type Settings = { model: { executable: string; model: string }; automaticMemory: boolean; status: { state: string; error: string | null } };

const data = {
  messages: [] as Message[], schedules: [] as Schedule[], cards: new Map<number, Schedule>(), voice: null as VoiceStatus | null, proposals: new Map<number, Proposal>(), memories: [] as Memory[],
  projects: [] as Project[], routines: [] as Routine[], apps: [] as App[],
  settings: null as Settings | null, pending: false, chatError: "", chatDraft: "", performance: "",
  editingMemory: 0, projectPath: "", routineName: "", routineTime: "09:00", draftActions: [] as Action[],
  modelExecutable: "", modelPath: "", loadingModel: false,
};

function escapeHtml(value: string): string {
  return value.replace(/[&<>"']/g, (char) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[char]!);
}
function labelAction(action: Action): string {
  if (action.type === "launch_app") return "Abrir " + (data.apps.find((app) => app.id === action.value)?.name || action.value);
  return (action.type === "set_volume" ? "Volume " : "Brilho ") + action.value + "%";
}
function heading(kicker: string, title: string, extra = ""): string {
  return '<div class="panel-heading"><div><p class="eyebrow">' + kicker + '</p><h2>' + title + '</h2></div>' + extra + '</div>';
}
function button(label: string, attr: string, quiet = false): string {
  return '<button type="button" class="button ' + (quiet ? "quiet" : "") + '" ' + attr + ">" + label + "</button>";
}

export function mountAssistantPanel(panel: HTMLElement, module: AssistantModule, options: Options): void {
  panel.dataset.assistant = module;
  const active = () => panel.dataset.assistant === module;
  const draw = () => { if (active()) render(); };
  const fail = (error: unknown) => { options.notify(String(error), true); options.mood("error"); };
  const run = async <T>(command: string, args?: Record<string, unknown>): Promise<T> => {
    if (!options.native) throw new Error("Este módulo precisa do Aura desktop.");
    return invoke<T>(command, args);
  };
  const task = (work: () => Promise<void>) => { void work().catch(fail); };
  const on = (selector: string, event: string, handler: (element: HTMLElement) => void) => {
    panel.querySelectorAll<HTMLElement>(selector).forEach((element) => element.addEventListener(event, () => handler(element)));
  };
  const reload = async () => {
    if (!options.native) { draw(); return; }
    if (module === "chat" && !data.pending) data.messages = await run<Message[]>("chat_history");
    if (module === "memory") {
      const [memories, settings] = await Promise.all([run<Memory[]>("list_memories"), run<Settings>("assistant_settings")]);
      data.memories = memories; data.settings = settings;
    }
    if (module === "projects") data.projects = await run<Project[]>("list_projects");
    if (module === "routines") {
      const [routines, apps] = await Promise.all([run<Routine[]>("list_routines"), run<App[]>("list_applications")]);
      data.routines = routines; data.apps = apps;
      data.schedules = await run<Schedule[]>("list_schedules");
    }
    if (module === "voice") data.voice = await run<VoiceStatus>("voice_status");
    if (module === "model") {
      data.settings = await run<Settings>("assistant_settings");
      data.modelExecutable = data.settings.model.executable;
      data.modelPath = data.settings.model.model;
    }
    draw();
  };
  const confirmRun = (title: string, copy: string, work: () => Promise<void>) => options.confirm(title, copy, async () => {
    try { await work(); } catch (error) { fail(error); }
  });

  function render() {
    if (!options.native) {
      panel.innerHTML = heading("MODO DE DEMONSTRAÇÃO", "Assistente local") + '<p class="module-hint">Abra o Aura desktop para usar o modelo, a memória e as rotinas locais.</p>';
      return;
    }
    if (module === "chat") { renderChat(); return; }
    if (module === "memory") { renderMemory(); return; }
    if (module === "projects") { renderProjects(); return; }
    if (module === "routines") { renderRoutines(); renderSchedules(); return; }
    if (module === "voice") { renderVoice(); return; }
    renderModel();
  }

  function renderChat() {
    const messages = data.messages.map((message) => {
      const proposal = data.proposals.get(message.id);
      return '<div class="chat-message ' + message.role + '"><small>' + (message.role === "user" ? "VOCÊ" : "AURA") +
        '</small><p>' + escapeHtml(message.content) + '</p>' + (data.cards.has(message.id)
          ? '<div class="schedule-card"><small>AGENDAMENTO ATIVO</small><p>' + escapeHtml(data.cards.get(message.id)!.label) +
            ' · ' + escapeHtml(data.cards.get(message.id)!.time) + '</p>' + button("DESFAZER", 'data-undo="' + message.id + '"', true) + '</div>' : "") + (proposal
          ? button("EXECUTAR · " + escapeHtml(proposal.label), 'data-proposal="' + proposal.id + '"') : "") + "</div>";
    }).join("");
    panel.innerHTML = heading("CONVERSA LOCAL", "Converse com o Aura", button("CONFIGURAR MODELO", "data-model", true)) +
      '<div class="chat-history" aria-live="polite">' + (messages || '<p class="empty-state">Comece uma conversa. Suas preferências explícitas podem ser lembradas automaticamente.</p>') +
      (data.pending ? '<div class="chat-message assistant"><small>AURA</small><p>Processando sua mensagem…</p></div>' : "") +
      (data.chatError ? '<p class="inline-error">' + escapeHtml(data.chatError) + "</p>" : "") + "</div>" +
      '<form class="assistant-form" id="chat-form"><textarea id="chat-input" maxlength="1000" rows="2" placeholder="Escreva uma mensagem…">' + escapeHtml(data.chatDraft) +
      '</textarea><div class="assistant-actions"><small>' + escapeHtml(data.performance || "PROCESSAMENTO LOCAL") + '</small>' +
      (data.pending ? button("INTERROMPER", "data-cancel") : '<button class="button" type="submit">ENVIAR ↗</button>') + "</div></form>" +
      button("LIMPAR CONVERSA", "data-clear-chat", true);
    const input = panel.querySelector<HTMLTextAreaElement>("#chat-input")!;
    input.addEventListener("input", () => { data.chatDraft = input.value; });
    panel.querySelector("#chat-form")!.addEventListener("submit", (event) => {
      event.preventDefault();
      const message = input.value.trim();
      if (!message || data.pending) return;
      data.chatDraft = ""; data.chatError = ""; data.pending = true;
      data.messages.push({ id: -Date.now(), role: "user", content: message });
      options.mood("processing"); draw();
      task(async () => {
        try {
          const result = await run<ChatResult>("send_chat", { message });
          data.messages.push(result.message);
          if (result.schedule) data.cards.set(result.message.id, result.schedule);
          if (result.proposal) data.proposals.set(result.message.id, result.proposal);
          data.performance = (result.elapsedMs / 1000).toFixed(1) + " S" +
            (result.tokensPerSecond == null ? "" : " · " + result.tokensPerSecond.toFixed(1) + " TOKENS/S");
          options.mood(result.proposal ? "pending" : "ready");
        } catch (error) {
          data.chatError = String(error); options.mood("error");
        } finally { data.pending = false; draw(); }
      });
    });
    on("[data-undo]", "click", (element) => task(async () => {
      const key = Number(element.dataset.undo);
      const item = data.cards.get(key);
      if (!item) return;
      await run("cancel_schedule", { id: item.id });
      data.cards.delete(key); options.notify("Agendamento desfeito."); draw();
    }));
    on("[data-model]", "click", () => options.open("model"));
    on("[data-cancel]", "click", () => task(async () => { await run("cancel_chat"); }));
    on("[data-clear-chat]", "click", () => confirmRun("Limpar a conversa?", "O histórico de conversa será apagado. As memórias editáveis permanecem.", async () => {
      await run("clear_chat"); data.messages = []; data.proposals.clear(); data.chatError = ""; draw();
    }));
    on("[data-proposal]", "click", (element) => {
      const id = Number(element.dataset.proposal);
      const proposal = [...data.proposals.values()].find((p) => p.id === id);
      if (!proposal) return;
      const execute = async () => {
        try { await run("execute_proposal", { id }); options.notify("Ação concluída · " + proposal.label); options.mood("ready"); }
        finally {
          for (const [messageId, item] of data.proposals) if (item.id === id) data.proposals.delete(messageId);
          draw();
        }
      };
      if (proposal.disruptive) confirmRun(proposal.label + "?", "A conexão atual pode ser alterada.", execute);
      else task(execute);
    });
    const history = panel.querySelector(".chat-history");
    if (history) history.scrollTop = history.scrollHeight;
  }

  function renderMemory() {
    const enabled = data.settings?.automaticMemory ?? true;
    panel.innerHTML = heading("MEMÓRIA PESSOAL", "O que o Aura lembra", button(enabled ? "DESATIVAR MEMÓRIA" : "ATIVAR MEMÓRIA", "data-auto", true)) +
      '<p class="module-hint">Preferências explícitas são salvas automaticamente neste computador. Você pode editá-las ou apagá-las.</p><div class="assistant-list">' +
      (data.memories.map((memory) => '<div class="assistant-row"><small>' + escapeHtml(memory.kind) + "</small>" +
        (data.editingMemory === memory.id ? '<form data-edit-form="' + memory.id + '"><input maxlength="240" value="' + escapeHtml(memory.text) + '"/><button class="button" type="submit">SALVAR</button></form>'
          : "<p>" + escapeHtml(memory.text) + '</p><div>' + button("EDITAR", 'data-edit="' + memory.id + '"', true) +
            button("APAGAR", 'data-delete-memory="' + memory.id + '"', true) + "</div>") + "</div>").join("") || '<p class="empty-state">Nenhuma memória salva ainda.</p>') + "</div>";
    on("[data-auto]", "click", () => task(async () => { await run("set_automatic_memory", { enabled: !enabled }); await reload(); }));
    on("[data-edit]", "click", (el) => { data.editingMemory = Number(el.dataset.edit); draw(); });
    panel.querySelectorAll<HTMLFormElement>("[data-edit-form]").forEach((form) => form.addEventListener("submit", (event) => {
      event.preventDefault();
      task(async () => {
        const text = form.querySelector("input")!.value;
        await run("update_memory", { id: Number(form.dataset.editForm), text }); data.editingMemory = 0; await reload();
      });
    }));
    on("[data-delete-memory]", "click", (el) => confirmRun("Apagar memória?", "Esta informação será removida da memória local.", async () => {
      await run("delete_memory", { id: Number(el.dataset.deleteMemory) }); await reload();
    }));
  }

  function renderProjects() {
    panel.innerHTML = heading("CONTEXTO LOCAL", "Projetos") +
      '<p class="module-hint">Informe o caminho absoluto de uma pasta. O Aura indexa arquivos de texto selecionados e lê seu conteúdo quando relevante.</p>' +
      '<form id="project-form" class="assistant-form"><input id="project-path" placeholder="/home/usuario/Projetos/meu-projeto" value="' + escapeHtml(data.projectPath) +
      '"/><button class="button" type="submit">ADICIONAR PASTA</button></form><div class="assistant-list">' +
      (data.projects.map((project) => '<div class="assistant-row"><small>PROJETO · ' + project.files + ' ARQUIVOS</small><p>' + escapeHtml(project.path) + "</p><div>" +
        button("ATUALIZAR", 'data-refresh-project="' + project.id + '"', true) + button("REMOVER", 'data-remove-project="' + project.id + '"', true) + "</div></div>").join("") ||
        '<p class="empty-state">Nenhuma pasta selecionada.</p>') + "</div>";
    const input = panel.querySelector<HTMLInputElement>("#project-path")!;
    input.addEventListener("input", () => { data.projectPath = input.value; });
    panel.querySelector("#project-form")!.addEventListener("submit", (event) => {
      event.preventDefault();
      task(async () => { await run("add_project", { path: input.value.trim() }); data.projectPath = ""; options.notify("Projeto indexado"); await reload(); });
    });
    on("[data-refresh-project]", "click", (el) => task(async () => {
      await run("refresh_project", { id: Number(el.dataset.refreshProject) }); options.notify("Índice atualizado"); await reload();
    }));
    on("[data-remove-project]", "click", (el) => confirmRun("Remover projeto?", "O índice será apagado. Os arquivos originais serão preservados.", async () => {
      await run("remove_project", { id: Number(el.dataset.removeProject) }); await reload();
    }));
  }

  function renderRoutines() {
    panel.innerHTML = heading("AUTOMAÇÃO AUTORIZADA", "Rotinas diárias") +
      '<p class="module-hint">As rotinas executam enquanto o Aura estiver aberto. Escolha ações na ordem desejada e autorize a rotina.</p>' +
      '<div class="assistant-form"><input id="routine-name" maxlength="80" placeholder="Nome da rotina" value="' + escapeHtml(data.routineName) +
      '"/><input id="routine-time" type="time" value="' + escapeHtml(data.routineTime) + '"/>' +
      '<select id="routine-type"><option value="launch_app">Abrir aplicativo</option><option value="set_volume">Ajustar volume</option><option value="set_brightness">Ajustar brilho</option></select>' +
      '<div id="routine-value"></div>' + button("ADICIONAR AÇÃO", "data-add-action", true) +
      '<div class="draft-actions">' + data.draftActions.map((action, index) => '<div>' + escapeHtml(labelAction(action)) + " " + button("×", 'data-remove-action="' + index + '"', true) + "</div>").join("") + "</div>" +
      button("AUTORIZAR ROTINA", "data-save-routine") + '</div><div class="assistant-list">' +
      (data.routines.map((routine) => '<div class="assistant-row"><small>' + escapeHtml(routine.time) + " · " + (routine.enabled ? "ATIVA" : "PAUSADA") +
        "</small><p>" + escapeHtml(routine.name) + "</p><small>" + escapeHtml(routine.actions.map(labelAction).join(" → ")) + "</small><div>" +
        button(routine.enabled ? "PAUSAR" : "ATIVAR", 'data-toggle-routine="' + routine.id + '"', true) +
        button("APAGAR", 'data-delete-routine="' + routine.id + '"', true) + "</div></div>").join("") || '<p class="empty-state">Nenhuma rotina autorizada.</p>') + "</div>";
    const name = panel.querySelector<HTMLInputElement>("#routine-name")!;
    const time = panel.querySelector<HTMLInputElement>("#routine-time")!;
    const type = panel.querySelector<HTMLSelectElement>("#routine-type")!;
    name.addEventListener("input", () => { data.routineName = name.value; });
    time.addEventListener("input", () => { data.routineTime = time.value; });
    const renderValue = () => {
      const value = panel.querySelector("#routine-value")!;
      value.innerHTML = type.value === "launch_app" ? '<select id="action-value"><option value="">Selecione um aplicativo</option>' +
        data.apps.map((app) => '<option value="' + escapeHtml(app.id) + '">' + escapeHtml(app.name) + "</option>").join("") + "</select>"
        : '<input id="action-value" type="number" min="' + (type.value === "set_brightness" ? 1 : 0) + '" max="100" value="50"/>';
    };
    renderValue(); type.addEventListener("change", renderValue);
    on("[data-add-action]", "click", () => {
      const value = panel.querySelector<HTMLInputElement | HTMLSelectElement>("#action-value")!.value;
      if (!value || data.draftActions.length >= 8) { options.notify("Selecione uma ação válida, até oito por rotina.", true); return; }
      if (type.value === "launch_app") data.draftActions.push({ type: "launch_app", value });
      else {
        const number = Number(value);
        if (!Number.isInteger(number) || number < (type.value === "set_brightness" ? 1 : 0) || number > 100) { options.notify("Informe um percentual válido.", true); return; }
        data.draftActions.push({ type: type.value as "set_volume" | "set_brightness", value: number });
      }
      draw();
    });
    on("[data-remove-action]", "click", (el) => { data.draftActions.splice(Number(el.dataset.removeAction), 1); draw(); });
    on("[data-save-routine]", "click", () => {
      if (!name.value.trim() || !time.value || !data.draftActions.length) { options.notify("Informe nome, horário e ações.", true); return; }
      confirmRun("Autorizar rotina?", data.draftActions.map(labelAction).join(" → ") + " · Todos os dias às " + time.value, async () => {
        await run("save_routine", { name: name.value.trim(), time: time.value, actions: data.draftActions });
        data.routineName = ""; data.draftActions = []; options.notify("Rotina autorizada"); await reload();
      });
    });
    on("[data-toggle-routine]", "click", (el) => task(async () => {
      const routine = data.routines.find((r) => r.id === Number(el.dataset.toggleRoutine))!;
      await run("set_routine_enabled", { id: routine.id, enabled: !routine.enabled }); await reload();
    }));
    on("[data-delete-routine]", "click", (el) => confirmRun("Apagar rotina?", "A rotina deixará de executar.", async () => {
      await run("delete_routine", { id: Number(el.dataset.deleteRoutine) }); await reload();
    }));
  }

  function renderSchedules() {
    const section = document.createElement("section");
    section.className = "schedule-list";
    section.innerHTML = '<div class="panel-heading"><div><p class="eyebrow">AGENDA LOCAL</p><h2>Lembretes e agendamentos</h2></div></div>' +
      (data.schedules.filter(item => item.status === "pending").map(item =>
        '<div class="assistant-row"><small>' + (item.kind === "reminder" ? "LEMBRETE" : "ROTINA") + ' · ' +
        escapeHtml(item.time) + (item.daily ? ' · DIÁRIO' : ' · ÚNICO') + '</small><p>' + escapeHtml(item.label) +
        '</p><div>' + button("EDITAR", 'data-edit-schedule="' + item.id + '"', true) +
        button("CANCELAR", 'data-cancel-schedule="' + item.id + '"', true) + '</div></div>').join("") || '<p class="empty-state">Nenhum agendamento ativo.</p>') +
      button("NOVO LEMBRETE", "data-new-reminder");
    panel.append(section);
    const editor = document.createElement("div");
    section.append(editor);
    const edit = (item?: Schedule) => {
      editor.innerHTML = '<form class="assistant-form"><input name="label" maxlength="160" required placeholder="Descrição" value="' +
        escapeHtml(item?.label || "") + '"><input name="time" type="time" required value="' + escapeHtml(item?.time || "09:00") +
        '"><label><input name="daily" type="checkbox" ' + (item?.daily ? "checked" : "") +
        '> Todos os dias</label><button class="button" type="submit">SALVAR</button>' + button("FECHAR", "data-close-editor", true) + '</form>';
      editor.querySelector("[data-close-editor]")!.addEventListener("click", () => { editor.innerHTML = ""; });
      editor.querySelector("form")!.addEventListener("submit", event => {
        event.preventDefault();
        const form = new FormData(event.currentTarget as HTMLFormElement);
        const values = { label: String(form.get("label")), time: String(form.get("time")), daily: form.has("daily") };
        task(async () => {
          if (item) await run("edit_schedule", { id: item.id, ...values });
          else await run("create_schedule", { kind: "reminder", actions: [], ...values });
          options.notify("Agendamento salvo."); await reload();
        });
      });
    };
    section.querySelector("[data-new-reminder]")!.addEventListener("click", () => edit());
    section.querySelectorAll<HTMLElement>("[data-edit-schedule]").forEach(el => el.addEventListener("click", () => {
      const item = data.schedules.find(s => s.id === Number(el.dataset.editSchedule)); if (item) edit(item);
    }));
    section.querySelectorAll<HTMLElement>("[data-cancel-schedule]").forEach(el => el.addEventListener("click", () =>
      confirmRun("Cancelar agendamento?", "O agendamento deixará de executar.", async () => {
        await run("cancel_schedule", { id: Number(el.dataset.cancelSchedule) }); await reload();
      })));
  }

  function renderVoice() {
    const config = data.voice?.config;
    if (!config) { panel.innerHTML = '<p class="empty-state">Configure a voz no Aura desktop.</p>'; return; }
    panel.innerHTML = heading("SÍNTESE LOCAL", "Voz do Aura") +
      '<p class="module-hint">Configure o Piper e o arquivo de voz brasileiro. O arquivo .onnx.json deve ficar ao lado do .onnx.</p>' +
      '<form class="assistant-form" id="voice-form"><label>Executável Piper<input name="executable" placeholder="/caminho/piper" value="' + escapeHtml(config.executable) +
      '"></label><label>Modelo de voz .onnx<input name="model" placeholder="/caminho/pt_BR-faber-medium.onnx" value="' + escapeHtml(config.model) +
      '"></label><label>Volume (%)<input name="volume" type="number" min="0" max="100" value="' + config.volume +
      '"></label><label>Velocidade (%)<input name="speed" type="number" min="70" max="150" value="' + config.speed +
      '"></label><label><input name="muted" type="checkbox" ' + (config.muted ? "checked" : "") + '> Silenciar voz</label>' +
      '<label><input name="dnd" type="checkbox" ' + (config.dnd ? "checked" : "") + '> Agendar Não perturbe</label>' +
      '<label><input name="dndManual" type="checkbox" ' + (config.dndManual ? "checked" : "") + '> Não perturbe agora</label>' +
      '<label>Início<input name="dndStart" type="time" required value="' + escapeHtml(config.dndStart) +
      '"></label><label>Fim<input name="dndEnd" type="time" required value="' + escapeHtml(config.dndEnd) +
      '"></label><button class="button" type="submit">SALVAR</button></form><div class="assistant-actions">' +
      button("TESTAR VOZ", "data-test-voice", true) + button("INTERROMPER", "data-stop-voice", true) + '</div>' +
      (data.voice?.error ? '<p class="inline-error">' + escapeHtml(data.voice.error) + '</p>' : "");
    panel.querySelector("#voice-form")!.addEventListener("submit", event => {
      event.preventDefault();
      const form = new FormData(event.currentTarget as HTMLFormElement);
      const config = { executable: String(form.get("executable")), model: String(form.get("model")),
        volume: Number(form.get("volume")), speed: Number(form.get("speed")), muted: form.has("muted"),
        dnd: form.has("dnd"), dndManual: form.has("dndManual"), dndStart: String(form.get("dndStart")), dndEnd: String(form.get("dndEnd")) };
      task(async () => { await run("save_voice", { config }); options.notify("Voz configurada."); await reload(); });
    });
    on("[data-test-voice]", "click", () => task(async () => { await run("test_voice"); }));
    on("[data-stop-voice]", "click", () => task(async () => { await run("stop_voice"); }));
  }

  function renderModel() {
    const status = data.loadingModel ? "loading" : data.settings?.status.state || "off";
    panel.innerHTML = heading("CONFIGURAÇÃO DO MODELO", "Servidor local", '<span class="panel-tag">' +
      ({ off: "DESLIGADO", loading: "CARREGANDO", ready: "PRONTO" }[status] || "DESLIGADO") + "</span>") +
      '<p class="module-hint">Informe os caminhos absolutos do llama-server e do modelo GGUF já instalados.</p>' +
      '<form class="assistant-form" id="model-form"><label>Executável llama-server<input id="model-executable" placeholder="/usr/bin/llama-server" value="' +
      escapeHtml(data.modelExecutable) + '"/></label><label>Arquivo GGUF<input id="model-path" placeholder="/home/usuario/modelos/Qwen3-1.7B-Q4_K_M.gguf" value="' +
      escapeHtml(data.modelPath) + '"/></label><div class="assistant-actions"><button class="button" type="submit">SALVAR CAMINHOS</button>' +
      button(status === "ready" || status === "loading" ? "PARAR SERVIDOR" : "INICIAR SERVIDOR", "data-server") + "</div></form>" +
      (data.settings?.status.error ? '<p class="inline-error">' + escapeHtml(data.settings.status.error) + "</p>" : "") +
      '<p class="module-hint">Configuração inicial · 2.048 tokens · 4 threads de CPU · respostas de até 256 tokens.</p>';
    const executable = panel.querySelector<HTMLInputElement>("#model-executable")!;
    const path = panel.querySelector<HTMLInputElement>("#model-path")!;
    executable.addEventListener("input", () => { data.modelExecutable = executable.value; });
    path.addEventListener("input", () => { data.modelPath = path.value; });
    panel.querySelector("#model-form")!.addEventListener("submit", (event) => {
      event.preventDefault();
      task(async () => {
        await run("configure_model", { config: { executable: executable.value.trim(), model: path.value.trim() } });
        options.notify("Modelo configurado"); await reload();
      });
    });
    on("[data-server]", "click", () => task(async () => {
      if (status === "ready" || status === "loading") { await run("stop_model"); data.loadingModel = false; await reload(); return; }
      data.loadingModel = true; options.mood("processing"); draw();
      try { await run("start_model"); options.mood("ready"); options.notify("Modelo pronto"); }
      finally { data.loadingModel = false; await reload(); }
    }));
  }

  draw();
  task(reload);
}
