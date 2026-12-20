# Aura

![Aura](src-tauri/aura-icon.svg)

**Central de controle e assistente pessoal local para Linux.** O Aura combina uma interface inspirada em JARVIS e Matrix com um globo 3D, controles do computador, conversa em português, memória local e rotinas agendadas.

A versão 0.3 está em desenvolvimento e foi pensada para uso em Linux, com foco inicial no Arch Linux. O modelo de linguagem e a voz são instalados separadamente.

## Recursos

- Globo 3D e painel de eventos com estado do sistema.
- Monitoramento de CPU, memória, armazenamento e bateria quando disponível.
- Abertura de aplicativos e controles de áudio, brilho e Wi-Fi.
- Conversa local com modelos GGUF via `llama-server`.
- Memória editável e indexação de arquivos de texto de projetos selecionados.
- Lembretes únicos ou diários e rotinas por conversa.
- Voz local em português com Piper, notificações e modo Não perturbe.
- Execução em segundo plano enquanto o processo estiver aberto.

## Tecnologias

- Rust e Tauri 2 no aplicativo desktop.
- TypeScript, Vite e Three.js na interface.
- SQLite para memória, histórico, configurações e agendamentos.
- llama.cpp para inferência local e Piper para síntese de voz opcional.

## Instalação para desenvolvimento

### Pré-requisitos

Instale Git, Rust estável com Cargo, Node.js com npm e as dependências do Tauri para Linux. Consulte também os [pré-requisitos oficiais do Tauri](https://v2.tauri.app/start/prerequisites/).

No Arch Linux, as dependências de sistema do Tauri podem ser instaladas com

```sh
sudo pacman -Syu
sudo pacman -S --needed git rust nodejs npm webkit2gtk-4.1 base-devel curl wget file openssl appmenu-gtk-module libappindicator-gtk3 librsvg xdotool sqlite
```

Para os recursos do desktop, instale os utilitários que deseja usar. A disponibilidade depende da distribuição e da sessão gráfica.

- `notify-send` e um serviço de notificações do desktop para avisos.
- `gio` para abrir aplicativos.
- `wpctl` ou `pactl` para áudio.
- `brightnessctl` para brilho.
- `nmcli` com NetworkManager para Wi-Fi.
- `pw-play` ou `paplay` para reproduzir a voz.

### Executar

Clone o repositório usando o endereço exibido no botão **Code** do GitHub e entre na pasta criada.

```sh
git clone <URL_DO_REPOSITORIO> aura
cd aura
npm ci
npm run tauri dev
```

A prévia web com `npm run dev` usa dados simulados. Os módulos que dependem de Rust exigem o aplicativo desktop.

Para gerar um AppImage

```sh
npm run tauri build
```

Os artefatos são gerados em `src-tauri/target/release/bundle/`.

## Configurar a conversa

1. Instale o [llama.cpp](https://github.com/ggml-org/llama.cpp) e localize o executável `llama-server`.
2. Baixe `Qwen3-1.7B-Q4_K_M.gguf` na [página do modelo](https://huggingface.co/ggml-org/Qwen3-1.7B-GGUF/tree/main), ou escolha outro GGUF compatível.
3. Abra **Modelo** no Aura e informe os caminhos absolutos do executável e do GGUF.
4. Salve e abra **Conversa**. O servidor também pode ser iniciado pela primeira mensagem.

A configuração inicial usa quatro threads de CPU, contexto de 2.048 tokens e até 256 tokens por resposta. O consumo varia conforme o modelo e o computador.

## Configurar a voz

1. Instale o [Piper](https://github.com/OHF-Voice/piper1-gpl) conforme a documentação oficial.
2. Baixe uma voz no [catálogo de português brasileiro](https://huggingface.co/rhasspy/piper-voices/tree/main/pt/pt_BR). Mantenha o arquivo `.onnx.json` ao lado do `.onnx` com o mesmo nome.
3. Em **Voz**, informe os caminhos absolutos do executável Piper e do modelo `.onnx`.
4. Desmarque **Silenciar voz**, salve e selecione **Testar voz**.

A voz fala respostas, lembretes e resultados de rotinas. Comentários sobre recursos do sistema têm intervalo mínimo de 30 minutos. **Não perturbe** silencia anúncios automáticos e mantém os avisos visuais. O Aura não usa microfone.

## Lembretes e rotinas

Experimente escrever em **Conversa**

- `Me lembra às 10 horas de tirar o lixo`
- `Todos os dias às 18h me lembra de estudar`
- `Abre o VS Code todos os dias às 9h`
- `Às 20h coloca o volume em 30%`
- `Me mostra meus lembretes`
- `Muda o lembrete do lixo para às 11h`
- `Cancela o lembrete do lixo`

Comandos claros criam o agendamento imediatamente e oferecem **Desfazer**. Sem recorrência explícita, vale a próxima ocorrência do horário local. Pedidos simples funcionam com o modelo de linguagem desligado. Ações automáticas aceitam aplicativos instalados, volume e brilho. Alterações de Wi-Fi exigem confirmação.

Em **Rotinas**, consulte, edite e cancele agendamentos. As rotinas e os lembretes funcionam enquanto o processo do Aura estiver aberto, inclusive com a janela oculta. Ao sair pelo menu, os agendamentos deixam de executar. Lembretes únicos vencidos durante o período fechado são marcados como perdidos na próxima abertura.

A bandeja depende do suporte do desktop. Sem ela, a janela é minimizada pelo compositor. No Hyprland, o retorno depende dos atalhos e da configuração da sessão.

## Memória e dados locais

Em **Memória**, consulte, edite, apague ou desative a gravação automática de preferências. Em **Projetos**, selecione pastas de texto para indexação e atualize o índice quando necessário. Os arquivos originais permanecem intactos.

O banco fica normalmente em `~/.local/share/dev.aura.desktop/assistant.sqlite3`. Ele contém histórico, memórias e configurações e não é criptografado pelo Aura. Evite incluir senhas ou outros dados sensíveis nas conversas e nos projetos.

## Estrutura

- `src/` contém a interface TypeScript, os estilos e o globo.
- `src-tauri/src/` contém o núcleo Rust, o agendador, a voz e a integração com o modelo.
- `src-tauri/` contém a configuração do Tauri e os ícones.

## Testes

```sh
npm run build
cargo test --manifest-path src-tauri/Cargo.toml
```

A personalização usa memória e contexto local. O Aura não treina os pesos do modelo durante as conversas. Reconhecimento de voz, inicialização automática com o Linux e treinamento LoRA ficam para versões futuras.
