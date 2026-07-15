# ssh-manager

A terminal UI (TUI) server inventory manager with built-in SSH connectivity, written in Rust.

Select a server from the list, press Enter, and `ssh-manager` connects — no password prompt, no external SSH client required.

## Features

- **Server CRUD** — add, edit, delete server entries (name, IP, port, username, password)
- **One-key SSH** — select a server and press Enter to start an interactive SSH session via `russh`
- **SFTP transfer** — dual-pane local/remote browser (`Ctrl+T`); local panel starts at the shell cwd
- **Data persistence** — servers stored in `~/.config/ssh-manager/servers.toml`
- **Input validation** — IP format, port range, unique name, non-empty fields

## Keyboard shortcuts

### Server list

| Key | Action |
|-----|--------|
| `j` / `↓` | Move selection down |
| `k` / `↑` | Move selection up |
| `n` | Add a new server |
| `e` | Edit selected server |
| `d` | Delete selected server |
| `Enter` | SSH connect to selected server |
| `Ctrl+T` | Open SFTP file transfer for selected server |
| `Esc` | Cancel form / delete prompt |
| `Tab` / `Shift+Tab` | Switch form fields |
| `Ctrl+C` | Quit |

### File transfer (`Ctrl+T`)

| Key | Action |
|-----|--------|
| `Tab` | Switch local / remote panel |
| `j` / `k` or arrows | Move selection |
| `Enter` | Enter directory |
| `Backspace` | Parent directory |
| `u` | Upload selected (local → remote) |
| `w` | Download selected (remote → local) |
| `Delete` | Delete selected (confirm with `y`/`n`) |
| `/` | Fuzzy filter filenames |
| `Esc` | Exit transfer / cancel search or confirm |

## Installation

### Prerequisites

- Rust toolchain (edition 2021) — [rustup.rs](https://rustup.rs/)
- Linux or macOS

Install Rust (new machine, once):

```bash
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
source "$HOME/.cargo/env"
```

Ensure `~/.cargo/bin` is on your `PATH` (rustup usually does this). If `ssh-manager` is not found after install:

```bash
echo 'export PATH="$HOME/.cargo/bin:$PATH"' >> ~/.zshrc   # bash: ~/.bashrc
source ~/.zshrc
```

### Install globally (recommended)

From a clone of this repo, install the release binary into `~/.cargo/bin` so you can run it from **any directory**:

```bash
git clone <repo-url>
cd ssh-manager
cargo install --path . --force
```

Then:

```bash
cd ~/any/project
ssh-manager
```

The transfer mode **local panel** uses the current working directory where you launched the command.

Update after `git pull`:

```bash
cd ssh-manager
git pull
cargo install --path . --force
```

### Build / run from the repo (without installing)

```bash
git clone <repo-url> && cd ssh-manager
cargo build --release          # binary: target/release/ssh-manager
cargo run --release            # run in place; local panel = this cwd
```

Optional manual install:

```bash
cp target/release/ssh-manager ~/.local/bin/   # ensure ~/.local/bin is on PATH
```

## Usage

1. Launch `ssh-manager` (from any directory if installed globally).
2. Press `n` to add a server — fill in name, IP, port (default 22), username, and password.
3. Select a server with `j`/`k` and press `Enter` to SSH into it.
4. Exit the SSH session (`exit` or `Ctrl+D`) to return to the server list.
5. Use `e` to edit or `d` to delete a server when selected.
6. Press `Ctrl+T` for SFTP transfer; local side starts at the directory where you ran `ssh-manager`.

### Data file

Servers are stored in TOML format at:

```
~/.config/ssh-manager/servers.toml
```

You can edit this file by hand if needed. The file is re-read on startup.

Example:

```toml
[[servers]]
name = "production-web"
ip = "192.168.1.100"
port = 22
username = "root"
password = "your_password"

[[servers]]
name = "staging-db"
ip = "10.0.0.5"
port = 2222
username = "admin"
password = "another_password"
```

## Security notice

**This is v1 (MVP).** Passwords are stored in **plain text** in `~/.config/ssh-manager/servers.toml`. Anyone with read access to that file can see all passwords.

- Use only in trusted, single-user environments.
- Do not use on shared machines or in production without encryption.
- A future version will add encrypted password storage.

## Project structure

```
src/
├── main.rs          # Entry point
├── app.rs           # Application state machine and event loop
├── app_transfer.rs  # SFTP dual-pane UI state and keys
├── transfer.rs      # SFTP session / list / upload / download
├── models.rs        # Server model, FormField, FileEntry, validation
├── storage.rs       # TOML file read/write
├── ssh.rs           # Interactive SSH shell via russh
├── handler.rs       # Shared russh client handler
└── ui.rs            # Ratatui rendering
```

## Technology stack

| Layer | Choice |
|-------|--------|
| Language | Rust (edition 2021) |
| TUI framework | [Ratatui](https://ratatui.rs/) + crossterm |
| SSH library | [russh](https://github.com/Eugeny/russh) (pure Rust) |
| SFTP | [russh-sftp](https://github.com/AspectUnk/russh-sftp) |
| Serialization | serde + toml |
| Async runtime | tokio |
| Error handling | anyhow |

## License

MIT
