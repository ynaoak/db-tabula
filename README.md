# db-tabula

ブラウザで動く、マルチ DB 対応の **schema-as-code + ビジュアル ER 設計ツール**です。
Rust → WASM のコアが SQL DDL をパースし、PostgreSQL / MySQL / SQLite / SQL Server など複数の方言のあいだで変換します。
同じコアを使った CLI（`db-tabula`）とデスクトップ GUI（`db-tabula-gui`）も提供しています。

> **ライセンス**: ソース公開（source-available）。[PolyForm Noncommercial 1.0.0](LICENSE.md)
> （非商用は自由に利用・改変・再配布可）。

## 使い方

| 形態 | 入手先 | 内容 |
| --- | --- | --- |
| Web アプリ | <https://db-tabula.ynaoak.dev> | ブラウザだけで使える ER 設計ツール（インストール不要） |
| CLI (`db-tabula`) | [Releases](https://github.com/ynaoak/db-tabula/releases/latest) | スキーマの introspect・マイグレーション計画・差分同期などのコマンドラインツール。詳細は [apps/cli/README.md](apps/cli/README.md) |
| GUI (`db-tabula-gui`) | [Releases](https://github.com/ynaoak/db-tabula/releases/latest) | ER / スキーマスタジオと DB クライアントを備えたデスクトップアプリ。詳細は [apps/desktop/README.md](apps/desktop/README.md) |

## ダウンロード

ビルド済みの CLI と GUI は [Releases](https://github.com/ynaoak/db-tabula/releases/latest) から入手できます
（`X.Y.Z` はバージョン）。整合性は同梱の `SHA256SUMS.txt` で確認できます。

| OS | CLI | GUI |
| --- | --- | --- |
| Windows (x86_64) | `db-tabula-cli_X.Y.Z_windows-x86_64.zip` | `db-tabula-gui_X.Y.Z_windows-x86_64.zip` |
| macOS (Apple Silicon / Intel 共通) | `db-tabula-cli_X.Y.Z_macos-universal.tar.gz` | `db-tabula-gui_X.Y.Z_macos-universal.app.zip` |
| Linux (x86_64) | `db-tabula-cli_X.Y.Z_linux-x86_64.tar.gz` | `db-tabula-gui_X.Y.Z_linux-x86_64.tar.gz` |

コード署名をしていないため、初回起動時に OS の警告が出ることがあります
（Windows SmartScreen は「詳細情報 → 実行」、macOS は右クリック →「開く」）。
ダウンロード版の GUI は新しいリリースがあると通知します（インストールは手動です）。

## ソースからビルド

前提: [Node.js 22+](https://nodejs.org/)、[pnpm 10](https://pnpm.io/)、[Rust（stable）](https://rustup.rs/)
（Linux で GUI をビルドする場合は `libxkbcommon-dev` と `libgtk-3-dev`）

```sh
# Web アプリ
pnpm install
pnpm build:web      # apps/web/dist
pnpm dev            # 開発サーバ

# CLI / GUI
pnpm build:cli      # target/release/db-tabula
pnpm build:desktop  # target/release/db-tabula-gui
pnpm run:cli --help

# テスト
pnpm test
```

WASM コア（`packages/core-wasm/pkg`）はコミット済みです。Rust 側を変更した場合は `rustup target add wasm32-unknown-unknown`、
`cargo install wasm-pack` のうえ `pnpm build:wasm` で再生成してください。

| パス | 内容 |
| --- | --- |
| `apps/web/` | Web アプリ（React + Vite） |
| `apps/cli/` | CLI（Rust） |
| `apps/desktop/` | デスクトップ GUI（Rust / iced）。パッケージング手順は [PACKAGING.md](apps/desktop/PACKAGING.md) |
| `apps/mcp-worker/` | MCP サーバの HTTP 入口（[docs/mcp.md](docs/mcp.md)） |
| `packages/` | Rust コア（`core-wasm`）と TypeScript バインディング・共通型 |
| `docs/` | [型マッピング](docs/type-mapping.md)・[MCP](docs/mcp.md) |
| `.github/` | CI（`ci.yml`）、リリースビルド（`release.yml`）、開発リポジトリからの同期（`sync-from-dev.yml`） |

## このリポジトリについて

開発は非公開リポジトリで行い、リリースごとにソースをこのリポジトリへ反映しています。
リリースの同期（`sync-from-dev.yml`）とビルド（`release.yml`）はこのリポジトリの GitHub Actions で行われます。
不具合報告・要望は [Issues](https://github.com/ynaoak/db-tabula/issues) へお願いします。
