# Themes and Plugins

All themes and plugins live in a single directory: `wp-content/`.

```text
wp-content/
├── themes/
│   ├── twentytwentyfive/     # Block theme (theme.json + HTML templates, no Rust)
│   ├── twentytwentyfour/     # Block theme
│   ├── twentytwentythree/    # Block theme
│   └── twentytwentyone/      # Classic theme (Rust crate + style.css + assets/)
└── plugins/
    └── oxipress-cf/              # Rust plugin crate + oxipress-cf.php + assets
```

Static web assets inside any `wp-content/themes/<slug>/` or `wp-content/plugins/<slug>/` directory (`style.css`, `screenshot.png`, `assets/`, CSS, JS, images, fonts) are served automatically by `oxipress`. Rust sources (`src/`, `Cargo.toml`, `Cargo.lock`, `target/`), PHP files, and config JSON (`theme.json`, `oxipress-cf-json/`, `acf-json/`) are always kept private and stripped from release bundles.

## Block Themes (Zero Rust)

Block themes use `theme.json`, HTML `templates/`, `parts/`, `patterns/`, and `style.css`. Drop the theme directory directly into `wp-content/themes/<slug>/` and activate it in **Appearance → Themes** or via `oxipress wp theme activate <slug>`.

## Classic Themes

Because `oxipress` executes no PHP, a classic theme is a Rust crate implementing `oxipress_theme::classic::Theme<C>` alongside its `style.css` and `assets/` in the same `wp-content/themes/<slug>/` folder.

1. Scaffold a working starter theme:

```bash
oxipress new theme my-theme
```

This creates `wp-content/themes/my-theme/` with `Cargo.toml`, `style.css`, `assets/css/theme.css`, and a ready-to-edit `src/lib.rs` implementing `header`, `footer`, `index`, `single`, `page`, and `404` templates.

2. Wire it into the workspace:
   - Add `"wp-content/themes/my-theme"` to `[workspace].members` in `Cargo.toml`.
   - Add `oxipress-theme-my-theme = { path = "../../wp-content/themes/my-theme" }` to `crates/oxipress/Cargo.toml`.
   - Add `&oxipress_theme_my_theme::THEME` to `CLASSIC_THEMES` in `crates/oxipress/src/main.rs`.

3. Rebuild and enable it in `oxipress.toml`:

```bash
cargo build --release
```

```toml
[themes]
installed = ["my-theme"]
```

4. Activate it in **Appearance → Themes** or via:

```bash
oxipress wp --config=oxipress.toml theme activate my-theme
```

See `wp-content/themes/twentytwentyone/` for a complete production classic theme with customizer mods, nav menus, widgets, dark mode, and template parts.

## Plugins

1. Scaffold a plugin:

```bash
oxipress new plugin my-plugin
```

This creates `wp-content/plugins/my-plugin/` with `Cargo.toml`, `my-plugin.php` (header descriptor for WP Admin), and `src/lib.rs` implementing `oxipress_sdk::Plugin<C>`.

2. Wire it into the workspace:
   - Add `"wp-content/plugins/my-plugin"` to `[workspace].members` in `Cargo.toml`.
   - Add `oxipress-plugin-my-plugin = { path = "../../wp-content/plugins/my-plugin" }` to `crates/oxipress/Cargo.toml`.
   - Register the plugin in `crates/oxipress/src/main.rs` alongside `oxipress_plugin_cf`.

3. Rebuild and activate in **Plugins → Installed Plugins** or via:

```bash
oxipress wp --config=oxipress.toml plugin activate my-plugin
```
