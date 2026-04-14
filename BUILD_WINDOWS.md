# Thuki Windows Build Guide

## Prerequisites

1. **Node.js + Bun**
   ```bash
   # Install Bun (https://bun.sh)
   curl -fsSL https://bun.sh/install | bash
   ```

2. **Rust**
   ```bash
   # Install Rust (includes cargo)
   curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
   source ~/.cargo/env
   rustup target add x86_64-pc-windows-msvc
   ```

3. **Visual Studio Build Tools** (Windows only)
   - Download from: https://visualstudio.microsoft.com/downloads/#build-tools-for-visual-studio
   - Select "C++ Build Tools" during installation

## Build Steps

```bash
# 1. Clone the repo
git clone https://github.com/your-username/thuki-windows.git
cd thuki-windows

# 2. Install frontend dependencies
bun install

# 3. Install Rust backend dependencies
cd src-tauri
cargo fetch
cargo check  # Verify compilation

# 4. Build for Windows
bun run build:all   # Full production build

# 5. Find the .exe
ls src-tauri/target/release/bundle/
```

## Key Differences from macOS

| Component | macOS (original) | Windows (fork) |
|-----------|-----------------|----------------|
| Hotkey | CoreGraphics event tap | `GetAsyncKeyState` polling |
| Screenshot | `screencapture -i` | `BitBlt` Win32 API |
| Window | NSPanel (fullscreen overlay) | Standard Tauri window (alwaysOnTop) |
| Permissions | Accessibility + Screen Recording | None required |

## Architecture

```
activator.rs   → Polls keyboard every 10ms for double-Ctrl
screenshot.rs   → BitBlt → PNG → app data dir
lib.rs         → Tauri setup, tray, hotkey listener
```

## Configuration

Set these environment variables before running:

```bash
OLLAMA_URL=http://127.0.0.1:11434
OLLAMA_MODEL=qwen3:1.7b  # or any local model
```
