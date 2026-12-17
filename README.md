# Welcome to SENORU

SENORU is a Simple Secure Notepad in Rust featuring a Terminal User Interface (TUI). It uses the following libraries:

- [Ratatui](https://ratatui.rs/) & [Crossterm](https://github.com/crossterm-rs/crossterm)
- [tui-textarea](https://github.com/rhysd/tui-textarea)
- [Passwords](https://docs.rs/passwords/3.1.2/passwords/)
- [Diesel](http://diesel.rs/) & SQLite
- [Magic-Crypt](https://docs.rs/magic-crypt/) (AES-256 encryption)

## Getting Started

### Prerequisites

You only need SQLite:
```bash
sudo apt-get -y install sqlite3 libsqlite3-dev
```

### Run

```bash
cargo run --release
```

You can optionally specify a custom database location:
```bash
cargo run --release -- --database /path/to/senoru.db
```

## Keybindings & Navigation

| Shortcut | Description |
|---|---|
| `Tab` / `Shift+Tab` | Cycle focus between Search, Notes List, and Note Editor |
| `Esc` | Close popup modal / Return focus to Notes List |
| `Ctrl+N` | Create a new note |
| `Ctrl+S` | Save the current note |
| `Ctrl+R` | Rename the current note |
| `Ctrl+D` | Delete the current note |
| `Ctrl+F` | Focus the search bar |
| `Ctrl+G` | Open Password Generator modal |
| `Ctrl+K` | Open Change Master Key modal |
| `Ctrl+E` | Bulk export all decrypted notes to `~/.senoru/export/` |
| `Ctrl+I` | Import a file into a new note (via file picker) |
| `Ctrl+A` | About dialog |
| `Ctrl+Q` / `Ctrl+C` | Quit application |
