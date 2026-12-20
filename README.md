# TokenBar

App desktop leve para **Windows 11** que fica ancorado na barra de tarefas mostrando os limites de uso (**% restante**) das suas IAs, com ícone dinâmico na bandeja (System Tray) e painel detalhado ao clicar.

## Provedores suportados (v1)

Zero extração de tokens OAuth ou cookies — 100% caminhos oficiais e locais:

- **Claude Code (`CLD`)** — Hook oficial `statusLine` via helper `tokenbar-hook.exe` (zero dependências). Botão de 1 clique no painel faz backup automático de `~/.claude/settings.json`, preserva todos os hooks existentes (como Orca) e encadeia qualquer `statusLine` anterior. Sinaliza leituras com mais de 30 min e reseta automaticamente para 100% quando `resets_at` vence.
- **ChatGPT / Codex (`CDX`)** — Watcher em tempo real no `rollout-*.jsonl` mais recente em `~/.codex/sessions/` (lendo apenas o trecho final do arquivo e filtrando janelas não-nulas) + `codex.exe app-server` (JSON-RPC `account/rateLimits/read`) ao abrir, a cada 10 min e sob demanda. Descoberta automática do pacote MSIX `OpenAI.Codex_*` ou `codex.exe` no `PATH`.
- **Antigravity (`AGY`)** — `agy usage --json` a cada 5 min e sob demanda, exibindo grupos `Gemini` e `Claude / GPT` (`5h` e `7d`).

## Recursos

- Overlay transparente ancorado na barra de tarefas (esquerda por padrão; configurável para direita + offset).
- Acompanha o **Auto-Hide** da barra por padrão, com toggle de 1 clique para **Sempre visível** (vira pill flutuante quando a barra recolhe e oculta automaticamente em tela cheia).
- Suporte a múltiplos monitores (`Principal`, `Secundário` ou `Ambos`).
- Toggles individuais por provedor no tray e no painel (ocultam o chip e pausam a coleta).
- **Iniciar com o Windows** ativado por padrão (`HKCU\...\Run`).
- **Notificação discreta do Windows (Toast)**: 1 aviso por janela ao cruzar `≤ 15%` restante (silenciável).

## Estrutura do repositório

```text
tokenbar/
├── Cargo.toml                  # Workspace Cargo (app + helper)
├── crates/
│   └── tokenbar-hook/          # Binário auxiliar zero-deps para statusLine do Claude Code
├── src/
│   ├── shared/                 # Tipos TS, formatadores e tokens CSS Fluent Dark
│   ├── widget/                 # Overlay compacto (CLD / CDX / AGY)
│   └── panel/                  # Flyout detalhado (Uso / Ajustes)
├── src-tauri/
│   ├── src/
│   │   ├── alerts.rs           # Deduplicação e alertas Toast <= 15%
│   │   ├── commands.rs         # Orquestração, estado e comandos IPC
│   │   ├── config.rs           # Persistência em %LOCALAPPDATA%\TokenBar
│   │   ├── models.rs           # Modelos compartilhados
│   │   ├── providers/          # Coletores Claude, Codex e Antigravity
│   │   ├── tray.rs             # Menu de contexto e sync do tray
│   │   └── win32/              # Overlay Win32, Auto-Hide, fullscreen, multi-monitor e ícone RGBA
│   └── icons/                  # Ícones gerados via scripts/generate-icons.ts
└── scripts/
    └── generate-icons.ts       # Gerador PNG/ICO puro em Bun/TS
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

# Testes unitários Rust (todo o workspace)
cargo test --workspace

# Compilar app + tokenbar-hook.exe em modo debug
cargo build --workspace

# Rodar em desenvolvimento
bun run tauri dev

# Gerar instalador release (NSIS)
bun run tauri build
```

> **Distribuição:** Ao empacotar para terceiros, inclua `tokenbar-hook.exe` junto ao executável `tokenbar.exe` (ou em `resources/tokenbar-hook.exe`) para que o botão de 1 clique do Claude Code funcione automaticamente.
