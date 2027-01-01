# Copilot for Winc

English-first GitHub Copilot inline ghost-text completions and Next Edit Suggestions (NES) plugin for [Winc](https://github.com/DEEIX-AI/Winc) (`>= 0.4.390`). Supports Windows, macOS, and Linux on both x64 and ARM64.

## Features

- **Inline Code Completions:** Ghost-text suggestions while typing (`Tab` to accept, `Esc` to dismiss, `Ctrl+Alt+I` to trigger manually).
- **Next Edit Suggestions (NES):** Preview follow-up edits in the editor (`Tab` to accept, `Esc` to dismiss, `Ctrl+Alt+N` to request manually).
- **Automatic `nvm` / Node.js Discovery:** Detects `@github/copilot-language-server` and `node` from `PATH`, `nvm`, Homebrew, and npm global prefixes.
- **Privacy Controls:** Respects `.gitignore`, `.copilot-suggestions-ignore`, and blocks sensitive files (`.env*`, `.pem`, `.key`, etc.) from syncing to CLS.

## Usage

1. Install Node.js LTS + npm, or install the official Copilot Language Server:
   ```bash
   npm install -g --omit=optional @github/copilot-language-server
   ```
2. In Winc, open **Settings → Plugins → Add Plugin → Install from Git** and enter:
   ```text
   https://github.com/bhuneshvar-k/winc-copilot
   ```
3. Enable the plugin, click the **Copilot** status bar / toolbar button, and select **Sign in to GitHub Copilot…** to complete the GitHub device authorization flow.

## Development & Verification

```bash
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --release
```
