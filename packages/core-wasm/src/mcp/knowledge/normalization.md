---
title: 正規化レビュー指針
topic: normalization
summary: 1NF〜BCNF の違反パターン(繰り返しグループ、区切りリスト、EAV、ポリモーフィック関連、JSON-as-schema など)と、正当な非正規化を安全に行う方法。
---

# 正規化レビュー指針

正規化の目的は「1 つの事実を 1 か所に置く」こと。違反は更新異常(片方だけ更新される)、挿入異常、削除異常を生む。ただし非正規化は性能や履歴保持のために意図的に行われることもあるため、指摘時は「意図的か」「整合性を保つ仕組みがあるか」を必ず確認する。

### NORM-001 繰り返しグループ(連番カラム)

- **重要度**: high
- **検出のヒント**: `phone1, phone2, phone3`、`tag_1..tag_5`、`item1_id, item2_id` のように同じ意味のカラムが連番・接尾辞違いで並ぶ。多くが nullable。
- **理由**: 1NF 違反。上限が固定され、検索は `WHERE phone1 = ? OR phone2 = ? ...` になりインデックスが効きにくい。上限変更のたびに DDL が必要。
- **推奨**: 子テーブルに切り出す。
  ```sql
  CREATE TABLE user_phones (
    user_id bigint NOT NULL REFERENCES users(id),
    kind    varchar(20) NOT NULL,
    phone   varchar(32) NOT NULL,
    PRIMARY KEY (user_id, phone)
  );
  ```
- **トレードオフ・例外**: 意味が異なるもの(`billing_address` と `shipping_address`)は繰り返しではない。個数が仕様上固定かつ常に一緒に読む場合(`rgb_r, rgb_g, rgb_b`)も問題ない。

### NORM-002 区切り文字リスト(カンマ区切り値)

- **重要度**: high
- **検出のヒント**: `tags text`、`role_ids varchar(255)`、`categories` など複数形の文字列カラム。コメントに「カンマ区切り」「CSV」。
- **理由**: 1NF 違反。個々の値に FK・UNIQUE・CHECK を掛けられず、`LIKE '%,3,%'` のような全件走査になる。要素の追加削除が文字列操作になり競合しやすい。
- **推奨**: 多対多の中間テーブル(NORM-013)に分解する。値の集合が小さく固定なら enum/lookup + 中間テーブル。
- **方言別の注意**: PostgreSQL の配列型は区切り文字列よりはましだが、要素に FK を張れない点は同じ(NORM-018)。
- **トレードオフ・例外**: 外部システムから受け取った生データを監査目的で保持するだけ(検索・結合しない)なら許容。

### NORM-003 部分関数従属(2NF 違反)

- **重要度**: medium
- **検出のヒント**: 複合 PK `PK(a,b)` を持つテーブルに、`a` だけで決まる属性がある。例: `order_items PK(order_id, product_id)` に `product_name`, `product_category`。
- **理由**: `product_name` は `product_id` だけに従属し、同じ値が注文行ごとに重複する。商品名変更時に更新漏れが起きる。
- **推奨**: 部分キーに従属する属性は、その部分キーを PK とするテーブル(`products`)へ移し FK で参照する。
- **トレードオフ・例外**: 購入時点の値を残す意図ならスナップショット(NORM-015)であり違反ではない。その場合はカラム名やコメントで意図を明示する(`product_name_at_purchase`)。

### NORM-004 推移的従属(3NF 違反)

- **重要度**: medium
- **検出のヒント**: 非キー属性が別の非キー属性を決める。例: `employees(department_id, department_name)`、`addresses(zip_code, prefecture, city)`、`orders(customer_id, customer_rank)`。
- **理由**: `department_name` は `department_id` 経由で決まるので、部署名変更時に全従業員行を更新する必要がある。不整合の温床。
- **推奨**: 決定項(`department_id`)をキーとするテーブルへ属性を移す。`employees` には FK だけを残す。
- **トレードオフ・例外**: 郵便番号→住所は現実には 1:1 ではなく例外が多いので、住所は入力値として保持してよい。表示用キャッシュとして意図的に持つなら NORM-016 の手順に従う。

### NORM-005 BCNF 違反(候補キーでない決定項)

- **重要度**: low
- **検出のヒント**: 複数の重なり合う候補キーがあるテーブル。例: `lessons(student_id, subject, teacher_id)` で「教師は 1 科目のみ担当」という業務ルールがある(`teacher_id → subject`)。
- **理由**: 3NF は満たしても、決定項 `teacher_id` が候補キーでないため、同じ「教師-科目」の事実が複数行に重複し、矛盾した行を挿入できる。
- **推奨**: `teachers(teacher_id PK, subject)` と `enrollments(student_id, teacher_id)` に分解する。業務ルールをヒアリングして関数従属を確認してから指摘する。
- **トレードオフ・例外**: BCNF 分解で失われる従属(元の候補キー制約)がある場合は 3NF に留め、CHECK やトリガで補う判断もある。

### NORM-006 テーブル間の属性重複

- **重要度**: medium
- **検出のヒント**: `orders.customer_email` と `customers.email`、`comments.author_name` と `users.name` のように、FK 先と同じ意味の属性を参照元にも持つ。
- **理由**: どちらが正(source of truth)か曖昧になり、片方だけ更新される。
- **推奨**: 参照元からは削除し、JOIN で取得する。意図的な複製なら、どちらが正かをコメントに書き、同期方法(NORM-016)を定める。
- **トレードオフ・例外**: 注文時点のメールアドレスなど「その時点の値」が業務上必要な場合はスナップショットであり正当(NORM-015)。

### NORM-007 導出値の保存

- **重要度**: medium
- **検出のヒント**: `orders.total`(明細合計)、`users.age`(生年月日から計算可能)、`full_name`(姓+名)、`item_count`、`is_overdue`(期限と現在時刻から導出)。
- **理由**: 元データと導出値が乖離する。特に時刻依存の値(`age`, `is_overdue`)は保存した瞬間から古くなる。
- **推奨**: クエリやビューで計算する。保存が必要なら DB 側で導出を保証する。
  ```sql
  -- PostgreSQL 12+ / MySQL 5.7+ / SQL Server(計算列) / SQLite 3.31+
  full_name text GENERATED ALWAYS AS (last_name || ' ' || first_name) STORED
  ```
- **方言別の注意**: 生成列の式は決定的(immutable)である必要があり、現在時刻には依存できない。MySQL の文字列連結は `CONCAT()`、SQL Server は `AS (...) PERSISTED` 構文。
- **トレードオフ・例外**: 集計値のキャッシュは読み取り性能のために正当化されうる(NORM-014)。請求額のように確定後に変えてはならない値はスナップショットとして保存する(NORM-015)。

### NORM-008 EAV(Entity-Attribute-Value)

- **重要度**: high
- **検出のヒント**: `(entity_id, attribute_name, value text)` 形式のテーブル。`attributes`, `properties`, `meta`, `custom_fields` という名前。`value` が汎用 `text`。
- **理由**: 型・NOT NULL・CHECK・FK・UNIQUE をすべて失う。1 エンティティの復元に多数の自己結合かピボットが必要で、件数増加とともに遅くなる。オプティマイザの統計も役に立たない。
- **推奨**: 既知の属性は通常のカラムにする。ユーザー定義属性が本当に必要なら、JSON カラム + 必要なキーへの式インデックス(NORM-010)のほうが扱いやすい場合が多い。
- **トレードオフ・例外**: 属性の種類が実行時にしか決まらず、検索・集計がほとんど不要な場合(製品のスペック表示など)は許容。その場合も `attribute_id` は定義テーブルへの FK にし、型ごとに `value_int`, `value_text` を分ける方法がある。

### NORM-009 ポリモーフィック関連

- **重要度**: high
- **検出のヒント**: `commentable_type varchar` + `commentable_id bigint`、`target_table` + `target_id`、`owner_type/owner_id`。digest では `*_id` に `>` が無く、対応する `*_type` 列が並ぶ。
- **理由**: 参照先が行ごとに変わるため FK を宣言できず、孤児行や存在しない型名を DB が防げない。JOIN は型ごとの UNION になる。
- **推奨**: (a) 参照先ごとに nullable FK を持ち、ちょうど 1 つだけ非 NULL を CHECK で保証する、または (b) 参照先ごとの中間テーブル(`post_comments`, `photo_comments`)に分ける、または (c) 共通の親テーブル(`commentables`)を作り各エンティティがそれを参照する。
  ```sql
  ALTER TABLE comments ADD CONSTRAINT comments_one_target CHECK (
    (post_id IS NOT NULL)::int + (photo_id IS NOT NULL)::int = 1);
  ```
- **方言別の注意**: 上記のブール→整数キャストは PostgreSQL の書き方。MySQL では比較式が 0/1 を返すので `(post_id IS NOT NULL) + (photo_id IS NOT NULL) = 1`、SQL Server では `CASE WHEN` を使う。
- **トレードオフ・例外**: 監査ログや通知のように参照先が多種で、孤児が業務上許容される場合はソフト参照として明示する(INT-014)。

### NORM-010 JSON-as-schema

- **重要度**: medium
- **検出のヒント**: 主要エンティティに `json` 型カラム(`data`, `attributes`, `payload`, `settings`)があり、そのキーで検索・結合・集計している、またはコメントに主要属性が JSON 内にあると書かれている。
- **理由**: JSON 内の値には型・NOT NULL・FK・UNIQUE を宣言しにくく、スキーマが暗黙化してアプリごとに解釈がずれる。部分更新も行全体の書き換えになりやすい。
- **推奨**: 検索・結合・制約が必要なキーは通常のカラムへ昇格する。残す場合は必要なキーに式インデックスや生成列を作り、可能なら CHECK で最低限の形を検証する。
- **方言別の注意**: PostgreSQL は `jsonb` + GIN、MySQL は生成列/関数インデックス、SQL Server は計算列インデックス、SQLite は `json_extract` の式インデックス(DIA ファイル参照)。
- **トレードオフ・例外**: 外部 API の生レスポンス保存、表示専用の設定、スキーマが頻繁に変わる補助情報には JSON が適する。

### NORM-011 多義カラム(1 カラムに複数の意味)

- **重要度**: medium
- **検出のヒント**: `value`, `data`, `ref`, `extra` のような汎用名で、別カラム(`type`, `kind`)の値によって意味や単位が変わる。例: `kind='weight'` なら kg、`kind='price'` なら円。
- **理由**: 型・単位・制約を固定できず、集計時に条件分岐が必須になる。誤った単位の合算が起きやすい。
- **推奨**: 意味ごとにカラムを分けるか、サブタイプテーブル(NORM-017)に分ける。単位はカラム名に含める(`weight_g`, `price_jpy`)。
- **トレードオフ・例外**: 計測値ログのように `(metric, value, unit)` が自然な時系列データでは許容。その場合 `metric` は lookup への FK にする。

### NORM-012 不必要な 1:1 分割と巨大テーブル

- **重要度**: low
- **検出のヒント**: 同じ PK を共有する 1:1 テーブルが多数ある(`users`, `user_profiles`, `user_settings` …)、または逆に 100 列を超え nullable 列が大半を占めるテーブル。
- **理由**: 理由なき 1:1 分割は JOIN と整合性管理を増やす。逆に巨大テーブルは無関係な更新同士がロックや行の書き換えを共有し、サブタイプ固有列の NULL が多くなる。
- **推奨**: 1:1 分割は「アクセス頻度が大きく違う」「大きい列を分離したい(SCALE-017)」「権限を分けたい」「サブタイプ」など理由がある場合に限る。分割時は子の PK を親への FK にする。
- **トレードオフ・例外**: ORM や権限設計上の理由で分けるのは正当。理由をテーブルコメントに書くとレビューが容易になる。

### NORM-013 多対多と中間テーブル

- **重要度**: high
- **検出のヒント**: 多対多を配列・区切り文字列で表現している。中間テーブルがあっても `(a_id, b_id)` に PK/UNIQUE が無い、または片方に FK が無い。
- **理由**: 一意制約が無いと同じ関連が重複登録され、件数集計が狂う。
- **推奨**:
  ```sql
  CREATE TABLE post_tags (
    post_id bigint NOT NULL REFERENCES posts(id) ON DELETE CASCADE,
    tag_id  bigint NOT NULL REFERENCES tags(id),
    PRIMARY KEY (post_id, tag_id)
  );
  CREATE INDEX post_tags_tag_id ON post_tags (tag_id);  -- 逆方向の検索用
  ```
- **トレードオフ・例外**: 関連自体に属性や履歴があり同じ組を複数回持つ(再加入の履歴など)場合は、サロゲート PK + 期間列にし、「有効な関連は 1 つ」を部分 UNIQUE で表す。

### NORM-014 読み取り集計のための非正規化

- **重要度**: low
- **検出のヒント**: `comments_count`, `total_sales`, `last_activity_at` のような集計キャッシュ列、または `daily_*_summary` テーブル。
- **理由**: 毎回の集計が重い読み取り中心のワークロードでは正当な最適化。ただし同期の仕組みが無ければ値がずれる。
- **推奨**: 正(元データ)を必ず残し、キャッシュは「再計算すれば復元できる」状態にする。同期方法(同一トランザクション、トリガ、非同期ジョブ+定期再計算)を決めて記録する。高頻度に増減するカウンタは SCALE-013 を参照。
- **方言別の注意**: PostgreSQL のマテリアライズドビュー、SQL Server のインデックス付きビュー、MySQL は(マテビューが無いため)集計テーブル+バッチが選択肢。
- **トレードオフ・例外**: 件数が少ない、または集計が十分速いなら不要。早すぎる最適化にしない。

### NORM-015 履歴スナップショット(購入時点の値)

- **重要度**: high
- **検出のヒント**: `order_items` に `unit_price` や `tax_rate` が無く、`products.price` を JOIN して金額を出している。請求・契約・配送先が現在のマスタ値を参照している。
- **理由**: マスタの価格や住所が変わると過去の注文金額・請求書が変わってしまう。会計・監査上の重大な不整合。
- **推奨**: 取引時点で確定した値を明細にコピーして保存する。これは重複ではなく「別の事実」(その時点の値)である。
  ```sql
  ALTER TABLE order_items
    ADD COLUMN unit_price numeric(12,2) NOT NULL,
    ADD COLUMN tax_rate   numeric(5,4)  NOT NULL;
  ```
- **トレードオフ・例外**: マスタ自体を履歴管理(有効期間付き、バージョン付き)して `product_version_id` を参照する方法もある。どちらでも「過去の取引が後から変わらない」ことが要件。

### NORM-016 非正規化を安全に行う手順

- **重要度**: medium
- **検出のヒント**: NORM-006/007/014 に該当する複製があるが、コメントや同期の仕組み(トリガ、生成列)が見当たらない。
- **理由**: 非正規化そのものより、同期されないまま放置されることが問題。
- **推奨**: (1) 正の場所を 1 つに決めて記録する、(2) 書き込み経路を 1 つに限定する、(3) 可能なら DB 機能(生成列、トリガ、マテビュー)で同期を保証する、(4) 非同期の場合は差分検出・再計算ジョブを用意する、(5) 複製列には「派生」であることをコメントで示す。
- **トレードオフ・例外**: トリガは書き込みコストと隠れたロジックを増やす。アプリ側同期にするなら、同一トランザクション内で更新する。

### NORM-017 サブタイプ設計(単一テーブル継承 vs クラステーブル継承)

- **重要度**: medium
- **検出のヒント**: `type` カラムを持ち、型ごとにしか使わない nullable 列が多数並ぶテーブル(単一テーブル継承)。または共通列が各テーブルに重複している(具象テーブル継承)。
- **理由**: 単一テーブル継承では「type=A なら col_x は必須」を NOT NULL で表現できず、無関係な列が NULL で埋まる。
- **推奨**: サブタイプ固有の必須列が多いなら、共通部分を親テーブル、固有部分を子テーブル(PK=親への FK)に分ける。単一テーブルのままなら型ごとの必須性を CHECK で表す。
  ```sql
  CHECK (type <> 'company' OR corporate_number IS NOT NULL)
  ```
- **トレードオフ・例外**: サブタイプ間の差が数列だけなら単一テーブル + CHECK が単純で速い。

### NORM-018 配列型による関連表現

- **重要度**: medium
- **検出のヒント**: digest の `array<int>`, `array<bigint>`, `array<uuid>` で名前が `*_ids`。
- **理由**: 配列要素に FK を宣言できず、参照先削除時に孤児 ID が残る。要素単位の更新は配列全体の書き換えになり、同時更新で失われやすい。
- **推奨**: 関連なら中間テーブル(NORM-013)にする。配列を残す場合は GIN インデックス(PostgreSQL)と、孤児検出のバッチを用意する。
- **方言別の注意**: 配列型は PostgreSQL 固有。他方言へ変換すると JSON か文字列になり、さらに制約を失う。
- **トレードオフ・例外**: 参照ではない値の集合(タグ文字列、順序付きの小さな数値リスト)で、要素単位の制約が不要なら配列は妥当。
