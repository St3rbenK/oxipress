# Contributing to Oxipress (`oxipress`)

Contributions, bug reports, and pull requests are welcome.

## Development Setup

Requirements:

- Stable Rust toolchain (`rustup`)
- SQLite works out of the box (bundled via `rusqlite`); MySQL 8.0+ or PostgreSQL 14+ are optional for live database testing.

```bash
git clone https://github.com/St3rbenK/oxipress.git
cd oxipress
cargo test --workspace
```

## Running Locally (SQLite)

```bash
cp deploy/oxipress.toml.sqlite.example oxipress.toml
cargo run -p oxipress --bin oxipress -- install --config oxipress.toml \
  --url http://127.0.0.1:8080 --title "Dev Site" \
  --admin-user admin --admin-email admin@example.test
cargo run -p oxipress --bin oxipress -- serve --config oxipress.toml --listen 127.0.0.1:8080
```

## Before Opening a Pull Request

Run formatting, lints, and tests:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

For database adapter changes, also run the end-to-end smoke suite:

```bash
cargo build -p oxipress --bin oxipress
python3 deploy/ci_db_e2e.py --binary target/debug/oxipress --driver sqlite
```

## Writing Plugins and Themes

See [docs/EXTENSIONS.md](docs/EXTENSIONS.md) for the `oxipress-sdk` guide covering Rust plugins, classic themes, and block themes.
