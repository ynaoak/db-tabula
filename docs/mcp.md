# MCP サーバ: AI アシスタントからスキーマを扱う

db-tabula のスキーマエンジン(パース・方言変換・lint・diff・リレーション推定)を、
[Model Context Protocol (MCP)](https://modelcontextprotocol.io) のツールとして
Claude や ChatGPT から呼べるようにする。

- **ローカル (stdio)** — `db-tabula mcp`。Claude Code / Claude Desktop がプロセスを起動して使う
- **リモート (Streamable HTTP)** — `https://db-tabula.ynaoak.dev/mcp`。ChatGPT のコネクタや
  claude.ai のカスタムコネクタから URL を登録するだけで使える

どちらも中身は同じ Rust コア(`packages/core-wasm/src/mcp/`)で、提供するツールも同一。

## できること / できないこと

- できる: 渡されたスキーマテキスト(SQL DDL / DBML / Tabula DSL)の解析、方言変換、
  設計ルールによる lint、2 版の差分からマイグレーション SQL 生成、レビュー用ダイジェスト、
  未宣言リレーションの推定、SQL 整形
- 参照できる: 設計レビューの知識ストア(ルール ID つきの観点集。リソース・ツール・プロンプトで公開)
- できない: **実 DB への接続**、ファイルの読み書き、Web アプリで開いているスキーマの編集。
  ツールは引数のテキストを変換して返すだけの純粋関数で、呼び出し間で状態も持たない
  (ステートレス)

## ツール一覧

| ツール | 内容 |
|---|---|
| `list_dialects` | 受け付ける方言 ID(入力・出力・マイグレーション用)とエイリアスの一覧 |
| `parse_schema` | スキーマを解析し、テーブル/カラム/PK/FK/インデックス/CHECK/enum/警告を要約。`format: "ir"` で IR 全体 |
| `convert_schema` | 方言変換(SQL 4 方言・DBML・Tabula・Atlas HCL・ドキュメント・各言語モデルコード)。変換で落ちる情報は警告で返す |
| `lint_schema` | 設計ルールで lint。`config` でルールの有効/無効・重大度を上書き可 |
| `list_lint_rules` | lint ルールのカタログ(ID・説明・既定重大度・オプション) |
| `diff_schemas` | 現行→目標の差分。変更一覧、マイグレーション SQL、破壊的変更(DROP・型の縮小・NOT NULL 化)を返す |
| `review_digest` | 呼び出し側モデルが安価にレビューできる圧縮ダイジェスト + 記法の凡例 + lint 結果 |
| `infer_relations` | FK 宣言のない参照(`orders.customer_id` など)を信頼度・根拠つきで推定 |
| `format_sql` | SQL の整形(パースしないので任意の方言・壊れた SQL でも可) |
| `get_review_knowledge` | レビュー知識ストア(下記)を引く。引数なしで索引、`topics` で文書全体、`rule_ids` でルール単位、`query` で全文検索(最大 15 件) |

入力方言 ID: `postgres` / `mysql` / `sqlite` / `mssql` / `dbml` / `tabula`
(`postgresql`・`pg`・`sqlserver`・`tbl` などのエイリアスも可)。
マイグレーション SQL の出力先: `postgres` / `mysql` / `sqlite` / `mssql`。

全ツールに `readOnlyHint: true` / `openWorldHint: false` の注釈を付けている。
JSON を返すツールは `structuredContent` と、その JSON 文字列の `text` コンテンツを両方返す
(`format_sql` はテキストのみ)。

## レビュー知識ストア

スキーマ設計レビューの観点(正規化・インデックス・スケーラビリティ・耐障害性・データ整合性・
方言ごとの注意点・よくあるアンチパターン・レビューチェックリスト)を Markdown で持ち、ビルド時に埋め込んでいる
(`packages/core-wasm/src/mcp/knowledge/*.md`)。各ファイルは front matter
(`title` / `topic` / `summary`)で始まり、ルールは `### <ID> <名前>` 見出し
(`NORM-001`、`IDX-001`、`SCALE-001`、`FT-001`、`INT-001`、`DIA-PG-001`、`AP-001` など)。
ルールのセクションは見出しから次の `###` / `##` 見出しの手前まで。

同じ中身を 3 通りで公開している。

1. **MCP リソース** — `resources/list` / `resources/read`。URI は
   `db-tabula://knowledge/<topic>`(`normalization`、`indexing`、`scaling`、`fault-tolerance`、
   `data-integrity`、`dialect-notes`、`anti-patterns`、`review-checklist`)、`mimeType` は `text/markdown`。
   name / title / description は front matter から取る。未知の URI は `-32002`(Resource not found)。
   Claude Desktop / Claude Code ではリソースとして会話に添付できる
2. **ツール `get_review_knowledge`** — リソースを使わない(主にツールだけを呼ぶ)ChatGPT 向け。
   引数 `{ topics?: string[], rule_ids?: string[], query?: string }`。
   - 引数なし: 索引(各トピックの title・summary・URI と、全ルールの ID と名前)
   - `topics`: 指定トピックの文書全体(未知のものは `unknownTopics`)
   - `rule_ids`: 指定ルールのセクションだけ(大文字小文字を区別しない。無いものは `notFound`)
   - `query`: 見出しか本文に部分一致(大文字小文字を区別しない)するルールのセクション。最大 15 件で、
     超えたら `truncated: true`
   - 引数は組み合わせ可。`review_digest` の出力にも次の一手として案内(`nextStep`)を入れている
3. **MCP プロンプト `review_schema_design`** — `prompts/list` / `prompts/get`。
   引数 `schema`(必須、DDL / DBML / Tabula)、`dialect`(必須)、`focus`
   (`normalization` / `indexing` / `scaling` / `fault-tolerance` / `anti-patterns` / `all`、既定 `all`)。
   返すメッセージ: 観点別にレビューし、各指摘をルール ID・重大度・場所・具体的な修正(必要なら DDL)
   付きで報告する指示、スキーマのダイジェストと lint 結果、チェックリスト全文、そして `focus` が
   特定観点ならその文書全文(`all` ならルール索引)。Claude Desktop ではスラッシュコマンド/
   プロンプトメニューから呼べる。不正な引数(未知のプロンプト名・必須引数なし・パース失敗・
   未知の focus)は `-32602`

### エラーの扱い

- 存在しないツール名、`arguments` がオブジェクトでない → JSON-RPC エラー `-32602`
- 引数の不足・型違い・未対応の方言 ID・パース失敗・サイズ超過 → ツール結果の
  `isError: true`(メッセージをモデルが読んで自己修正できるように)
- 文字列引数は 1 つあたり **1 MB** まで。HTTP はリクエストボディ全体で **2 MB** まで(超過は 413)

## セットアップ

### Claude Code

ローカル(CLI をビルドして PATH に置く: `pnpm build:cli` → `target/release/db-tabula`):

```bash
claude mcp add db-tabula -- db-tabula mcp
```

リモート(インストール不要):

```bash
claude mcp add --transport http db-tabula https://db-tabula.ynaoak.dev/mcp
```

### Claude Desktop

`claude_desktop_config.json`(設定 → 開発者 → 構成を編集)に追加して再起動:

```json
{
  "mcpServers": {
    "db-tabula": {
      "command": "/path/to/db-tabula",
      "args": ["mcp"]
    }
  }
}
```

### claude.ai(カスタムコネクタ)

設定のコネクタ画面から「カスタムコネクタを追加」を選び、URL に
`https://db-tabula.ynaoak.dev/mcp` を入力する。認証は不要。
(画面の名称や場所は変わることがある。プランやワークスペースの管理者設定によっては
カスタムコネクタを追加できない場合がある)

### ChatGPT

設定の「コネクタ」(Apps & Connectors)で開発者モードを有効にし、新しいコネクタとして
MCP サーバの URL `https://db-tabula.ynaoak.dev/mcp` を登録する。認証は「なし」を選ぶ。
(この機能の提供範囲・メニュー名・手順は頻繁に変わるので、OpenAI のヘルプも確認すること。
現時点ではプランやワークスペースの設定で利用可否が分かれる)

### 動作確認(curl)

```bash
curl -s https://db-tabula.ynaoak.dev/mcp \
  -H 'Content-Type: application/json' -H 'Accept: application/json, text/event-stream' \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/list"}'

curl -s https://db-tabula.ynaoak.dev/mcp \
  -H 'Content-Type: application/json' -H 'Accept: application/json, text/event-stream' \
  -H 'Mcp-Protocol-Version: 2025-06-18' \
  -d '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"convert_schema",
       "arguments":{"input":"CREATE TABLE users (id UUID PRIMARY KEY);","from":"postgres","to":"mysql"}}}'
```

ローカルでは `pnpm build` のあと `pnpm exec wrangler dev` を起動し、`http://127.0.0.1:8787/mcp`
に同じリクエストを送る。stdio 版は 1 行 1 メッセージで標準入力に流せばよい:

```bash
printf '%s\n' '{"jsonrpc":"2.0","id":1,"method":"ping"}' | db-tabula mcp
```

## プロトコル対応

- MCP **2025-06-18** に準拠。`initialize` ではクライアントの要求バージョンが
  `2025-06-18` / `2025-03-26` / `2024-11-05` ならそれを返し、それ以外は `2025-06-18` を返す
- メソッド: `initialize`、`ping`、`tools/list`、`tools/call`、`resources/list`、
  `resources/templates/list`(常に空)、`resources/read`、`prompts/list`、`prompts/get`。
  capabilities は `tools` / `resources` / `prompts`(いずれも `listChanged: false`、購読なし)。通知(`notifications/initialized` など)
  には応答しない。サーバからクライアントへのリクエストは送らない
- JSON-RPC バッチ(2025-03-26 の仕様)も受け付ける。ステートレスなので個々のメッセージが
  どのバージョンで交渉されたかを知り得ず、寛容側に倒している(2025-06-18 のクライアントは送ってこない)
- エラーコード: `-32700` 不正 JSON、`-32600` 不正なリクエスト、`-32601` 未知のメソッド、`-32602` 不正なパラメータ

### stdio(`db-tabula mcp`)

改行区切りの JSON-RPC。標準出力には MCP メッセージ以外を書かず、ログは標準エラーへ
(`-v` で詳細化)。標準入力が閉じられたら正常終了する。

### Streamable HTTP(`/mcp`)

| リクエスト | 応答 |
|---|---|
| `POST /mcp`(リクエストを含む) | `200` + `application/json`(単一 JSON。SSE は使わない — 全ツールが同期処理なので流すものがない) |
| `POST /mcp`(通知・レスポンスのみ) | `202`、ボディなし |
| `POST /mcp`(不正 JSON) | `400` + JSON-RPC エラー `-32700` |
| `POST /mcp`(未対応の `Mcp-Protocol-Version` ヘッダ) | `400` |
| `POST /mcp`(`Content-Type` が JSON 以外) | `415` |
| `POST /mcp`(2 MB 超) | `413` |
| `GET /mcp` / `DELETE /mcp` | `405`(サーバ発のストリームもセッションもない) |
| `OPTIONS /mcp` | `204`(CORS プリフライト) |

セッション(`Mcp-Session-Id`)は発行しない。全レスポンスに
`Access-Control-Allow-Origin: *` を付け、`Content-Type, Accept, Authorization, Mcp-Session-Id,
Mcp-Protocol-Version, Last-Event-ID` を許可ヘッダにしている(ブラウザ上の MCP クライアント向け)。

## セキュリティ上の判断

- **認証なし**。ツールは引数のテキストを変換するだけで、資格情報も保存データも外部通信もない。
  守るべき利用者データがサーバ側に存在しない
- **Origin を検証しない**。仕様の Origin 検証(MUST)は、ローカルで特権を持つ MCP サーバへの
  DNS リバインディング攻撃を防ぐためのもの。公開・ステートレス・無認証のこのエンドポイントでは、
  悪意あるページが Origin を偽って到達できるものは、直接呼べば誰でも到達できるものと同じなので、
  検証しても守れるものがない。ローカルの stdio 版はそもそもネットワークを開かない
- 負荷の上限は引数 1 MB・ボディ 2 MB と Workers 自体の CPU 制限。レート制限が必要になったら
  Cloudflare 側(WAF のレート制限ルール)で `/mcp` に掛ける
- ユーザーが貼ったスキーマはそのリクエストの処理にだけ使われ、保存もログ出力もしない
  (例外時のみ `console.error` にエラー内容を出す)

## 構成

```
packages/core-wasm/src/mcp/     プロトコル + ツール(純粋関数、I/O なし)
  protocol.rs                    JSON-RPC 2.0、initialize / ping / tools/*
  tools.rs                       ツール定義(説明文・inputSchema・注釈)と引数検証
  handlers.rs                    各ツールの実装(コアの Rust 関数を直接呼ぶ)
  summary.rs                     parse_schema の要約、diff 操作の 1 行説明
  knowledge.rs                   知識ストア(knowledge/*.md を include_str! で埋め込み、front matter・ルール見出しを解析)
  knowledge_tool.rs              get_review_knowledge ツール
  library.rs                     resources/* と prompts/*(review_schema_design)
packages/core-wasm/src/lib.rs   mcp_handle(message) — WASM エクスポート
packages/core-bindings          mcpHandle() — 手書きの TS ラッパ
apps/cli/src/cmd/mcp.rs         db-tabula mcp — stdio トランスポート
apps/mcp-worker/src/            Streamable HTTP トランスポート(Cloudflare Worker)
  handler.ts                     HTTP の処理(テスト可能な純粋モジュール)
  index.ts                       Worker エントリ。WASM を initSync で同期初期化
wrangler.jsonc                  main + assets.run_worker_first: ["/mcp", "/mcp/*"]
```

Worker は既存サイトと同じ `db-tabula` Worker にエントリとして同居させている。
`run_worker_first` に `/mcp` だけを列挙しているので、それ以外のリクエストは従来どおり
静的アセット(SPA フォールバック含む)として配信され、スクリプトは起動しない。
`apps/web` に入れなかったのは、ブラウザ向けの Vite/React アプリと Workers ランタイム向けの
コードで型環境・テスト・依存が異なるため。デプロイは別 Worker にせず同一ドメインで出すことで、
DNS・証明書・Workers Builds の設定を増やさずに済ませている。

WASM は Wrangler の既定ルールで `.wasm` を `WebAssembly.Module` としてバンドルし、
wasm-bindgen の `initSync({ module })` で初期化する(ブラウザ版の既定初期化は URL から
`fetch` するため Workers では使えない)。commit 済みの `packages/core-wasm/pkg/` を
そのまま使うので、Rust 側を変えたら `pnpm build:wasm` して `pkg/` も commit すること
([deploy-cloudflare-workers.md](deploy-cloudflare-workers.md) 参照)。

### プレビューデプロイ

PR のプレビュー URL(`<branch>-db-tabula.<subdomain>.workers.dev` など)でも同じ Worker が動くので、
`/mcp` もそのまま公開される。未マージのツール変更をコネクタで試すのに使える一方、
本番 URL と同じく誰でも呼べる点に注意。
