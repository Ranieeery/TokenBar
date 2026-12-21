# TokenBar

App desktop leve para **Windows 11** que fica ancorado na barra de tarefas mostrando os limites de uso (**% restante**) das suas IAs, com ícone dinâmico na bandeja (System Tray) e painel detalhado estilo Quick Settings ao clicar.

> Baixe a última versão na página de [Releases](https://github.com/Ranieeery/tokenbar/releases) (`setup.exe` recomendado ou `portable.exe`).

## Provedores suportados (v0.1.0)

Zero extração de tokens OAuth ou cookies — apenas caminhos locais e oficiais:

- **Claude Code (`CLD`)** — Hook oficial `statusLine` em **binário único** (`tokenbar.exe --claude-hook`, interceptado antes do Tauri/WebView2). O botão de 1 clique em `Ajustes` faz backup automático de `~/.claude/settings.json`, preserva todos os hooks existentes (como Orca) e encadeia qualquer `statusLine` anterior via Git Bash. Também exibe o plano oficial via `claude auth status` e possui **fallback invisível ConPTY `/usage`** (sem abrir janela e sem gastar cota) para atualizar limites mesmo usando apenas o Claude Desktop.
- **ChatGPT / Codex (`CDX`)** — Watcher em tempo real no `rollout-*.jsonl` mais recente em `~/.codex/sessions/` (lendo apenas o trecho final do arquivo e filtrando janelas não-nulas) + `codex.exe app-server` (JSON-RPC `account/rateLimits/read`) ao iniciar, a cada 10 min e sob demanda. Descoberta automática do pacote MSIX `OpenAI.Codex_*` via registro ou `codex.exe` no `PATH`.
- **Antigravity (`AGY`)** — `agy usage --json` a cada 5 min e sob demanda, exibindo grupos `Gemini` e `Claude / GPT` (`5h` e `7d`).
- **OpenCode Go (`OPC`, opcional / desligado por padrão)** — API oficial `GET https://opencode.ai/zen/go/v1/usage` com sua API key do OpenCode Go salva localmente em `%LOCALAPPDATA%\TokenBar\opencode_key.txt` (cotas `5h`, `7d` e `30d`). *(Planos Free usam limites dinâmicos sem endpoint de porcentagem.)*

## Recursos

- **Visual Windows 11 Fluent / WinUI 3** com **Acrylic nativo do DWM** e **Modo Claro/Escuro automático** (`AppsUseLightTheme` no painel e `SystemUsesLightTheme` na barra e no ícone do tray), alternando ao vivo sem reiniciar.
- **Auto-Hide sincronizado (~60 FPS)** via `SetWinEventHook(EVENT_OBJECT_LOCATIONCHANGE)` + fade/slide de 95 ms, com modo **Sempre visível** em pill flutuante quando a barra recolhe.
- **Z-order inteligente**: acompanha a taskbar sem ficar acima da Ferramenta de Captura (`Win+Shift+S`), Menu Iniciar ou apps em tela cheia.
- **Seletor `Auto / 5h / 7d`** no footer do painel e no tray: se `7d` (ou `30d`) chegar a `0%`, a barra trava em `0%` até o reset.
- **Crescimento direcional**: ancorado à esquerda cresce para a direita; ancorado à direita cresce para a esquerda. Inclui stepper preciso de offset (`±4 px`, `Shift: 1 px`, `Ctrl: 16 px`).
- **Multi-monitor**: `Principal`, `Secundário` ou `Ambos`.
- **Toggles individuais por provedor** no tray e em `Ajustes` (ocultam o chip e pausam a coleta).
- **Iniciar com o Windows** ativado por padrão (`HKCU\...\Run`).
- **Alertas discretos (Toast)**: 1 aviso ao cruzar `≤ 15%` restante e 1 aviso opcional quando uma janela esgotada reseta.

## Estrutura do repositório

```text
tokenbar/
├── Cargo.toml                  # Workspace Cargo
├── src/
│   ├── shared/                 # Tipos TS, formatadores e tokens CSS Fluent (Dark & Light)
│   ├── widget/                 # Overlay compacto (1 a 4 chips)
│   └── panel/                  # Flyout WinUI 3 (Uso / Ajustes)
├── src-tauri/
│   ├── src/
│   │   ├── alerts.rs           # Alertas Toast <= 15% e recuperação pós-reset
│   │   ├── commands.rs         # Orquestração, estado e comandos IPC
│   │   ├── config.rs           # Persistência em %LOCALAPPDATA%\TokenBar
│   │   ├── hook_cli.rs         # Modo CLI `--claude-hook` (zero Tauri/WebView2)
│   │   ├── models.rs           # Modelos compartilhados
│   │   ├── providers/          # Claude (+ ConPTY fallback), Codex, Antigravity e OpenCode Go
│   │   ├── tray.rs             # Menu de contexto e sync do tray
│   │   └── win32/              # Overlay Win32, Auto-Hide 60fps, tema, fullscreen e ícone RGBA
│   └── icons/                  # Ícones gerados via scripts/generate-icons.ts
└── scripts/
    ├── generate-icons.ts       # Gerador PNG/ICO puro em Bun/TS
    └── release.ts              # Empacotamento setup + portable + SHA256SUMS.txt
```

## Desenvolvimento e build

> Requer Rust (`x86_64-pc-windows-msvc`), MSVC/Windows SDK, WebView2 e Bun.

```bash
# Instalar dependências frontend
bun install

# Regerar ícones (opcional)
bun run icons

# Build frontend (TypeScript + Vite)
bun run build

# Testes unitários Rust
cargo test --workspace

# Compilar em modo debug
cargo build --workspace

# Rodar em desenvolvimento
bun run tauri dev

# Gerar pacote completo de distribuição em release/ (setup + portable + SHA256SUMS.txt)
bun run release
```

## Licença

Distribuído sob a licença [MIT](LICENSE).
