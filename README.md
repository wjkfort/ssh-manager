# ssh-manager

A terminal UI (TUI) server inventory manager with built-in SSH connectivity, written in Rust.

Select a server from the list, press Enter, and `ssh-manager` connects — no password prompt, no external SSH client required.

## Features

- **Server CRUD** — add, edit, delete server entries (name, IP, port, username, password)
- **One-key SSH** — select a server and press Enter to start an interactive SSH session via `russh`
- **Data persistence** — servers stored in `~/.config/ssh-manager/servers.toml`
- **Input validation** — IP format, port range, unique name, non-empty fields

## Keyboard shortcuts

| Key | Action |
|-----|--------|
| `j` / `↓` | Move selection down |
| `k` / `↑` | Move selection up |
| `n` | Add a new server |
| `e` | Edit selected server |
| `d` | Delete selected server |
| `Enter` | SSH connect to selected server |
| `Esc` | Cancel form / delete prompt |
| `Tab` / `Shift+Tab` | Switch form fields |
| `Ctrl+C` | Quit |

## Installation

### Prerequisites

- Rust toolchain (edition 2021) — [rustup.rs](https://rustup.rs/)

### Build from source

```bash
git clone <repo-url> && cd ssh-manager
cargo build --release
```

The binary is at `target/release/ssh-manager`.

### Run

```bash
cargo run --release
```

Or copy the binary to a directory in your `PATH`:

```bash
cp target/release/ssh-manager ~/.local/bin/
```

## Usage

1. Launch `ssh-manager` in your terminal.
2. Press `n` to add a server — fill in name, IP, port (default 22), username, and password.
3. Select a server with `j`/`k` and press `Enter` to SSH into it.
4. Exit the SSH session (`exit` or `Ctrl+D`) to return to the server list.
5. Use `e` to edit or `d` to delete a server when selected.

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
├── main.rs       # Entry point
├── app.rs        # Application state machine and event loop
├── models.rs     # Server model, FormField, validation
├── storage.rs    # TOML file read/write
├── ssh.rs        # SSH connection via russh
└── ui.rs         # Ratatui rendering
```

## Technology stack

| Layer | Choice |
|-------|--------|
| Language | Rust (edition 2021) |
| TUI framework | [Ratatui](https://ratatui.rs/) + crossterm |
| SSH library | [russh](https://github.com/Eugeny/russh) (pure Rust) |
| Serialization | serde + toml |
| Async runtime | tokio |
| Error handling | anyhow |

## License

MIT
