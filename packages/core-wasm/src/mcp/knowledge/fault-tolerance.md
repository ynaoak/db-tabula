---
title: 耐障害性・無停止変更レビュー指針
topic: fault-tolerance
summary: expand/contract による無停止スキーマ変更、方言別の DDL ロック挙動、参照アクションの影響範囲、ソフトデリート、冪等キー、楽観ロック、監査、レプリケーションに影響する設計、単一競合点の回避。
---

# 耐障害性・無停止変更レビュー指針

本番運用中のスキーマ変更は、ロック待ちの連鎖による全面停止、長時間のテーブル書き換え、旧バージョンのアプリとの非互換で事故になりやすい。レビューでは「この変更を稼働中のシステムに適用したら何が起きるか」と「障害時にデータを守れるか」を問う。方言のバージョンとエディションで挙動が変わる点に注意する。

### FT-001 expand/contract(並行変更)の原則

- **重要度**: high
- **検出のヒント**: 1 回のマイグレーションでリネーム、型変更、NOT NULL 化、列削除など後方互換性のない変更をしている。diff に `RenameColumn`, `AlterColumn`, `DropColumn` が含まれる。
- **理由**: デプロイ中は新旧のアプリが同時に動く。旧アプリが知らないスキーマ、または新アプリが前提とするスキーマが片方しか無いとエラーになる。ロールバックも不可能になる。
- **推奨**: (1) expand: 新しい列・テーブルを追加(旧アプリに無害な形)、(2) 新アプリで両方に書き込む、(3) 既存データをバックフィル(FT-002)、(4) 読み取りを新しい方へ切り替え、(5) contract: 旧い列への書き込みをやめ、最後に削除する。各段階を別デプロイにする。
- **トレードオフ・例外**: メンテナンス停止が許されるシステムや、データが小さい開発初期なら一括変更でもよい。

### FT-002 バックフィルはバッチで行う

- **重要度**: high
- **検出のヒント**: マイグレーション内の `UPDATE big_table SET new_col = ...` のような全件更新。
- **理由**: 1 つの巨大トランザクションは長時間の行ロック、WAL/binlog/トランザクションログの急増、レプリカ遅延、PostgreSQL の肥大化と VACUUM 阻害を引き起こし、失敗すると全部ロールバックされる。
- **推奨**: PK 範囲で数千行ずつ区切り、短いトランザクションで繰り返す。合間にスリープを挟み、レプリカ遅延を監視する。冪等にして中断・再開できるようにする。
  ```sql
  UPDATE orders SET status_v2 = status
  WHERE id > :last_id AND id <= :last_id + 5000 AND status_v2 IS NULL;
  ```
- **トレードオフ・例外**: 数万行程度なら一括で問題ない。

### FT-003 既存列に NOT NULL を追加する

- **重要度**: high
- **検出のヒント**: diff で既存の大きなテーブルの列が nullable から `NN` に変わる。
- **理由**: NOT NULL 化は既存行の検証(全件スキャン)を伴い、方言によっては強いロックやテーブル再構築を伴う。NULL 行が残っていると失敗する。
- **推奨**: 先にアプリが必ず値を書くようにし、NULL 行をバックフィルしてから制約を付ける。PostgreSQL は次の手順で長時間の排他ロックを避ける。
  ```sql
  ALTER TABLE t ADD CONSTRAINT t_c_nn CHECK (c IS NOT NULL) NOT VALID;
  ALTER TABLE t VALIDATE CONSTRAINT t_c_nn;   -- SHARE UPDATE EXCLUSIVE のみ
  ALTER TABLE t ALTER COLUMN c SET NOT NULL;  -- 有効な CHECK があればスキャン省略
  ALTER TABLE t DROP CONSTRAINT t_c_nn;
  ```
- **方言別の注意**: PostgreSQL 12+ は有効な CHECK があれば SET NOT NULL のスキャンを省略する。PostgreSQL 18 では NOT NULL 制約自体を `NOT VALID` で追加できる。MySQL の NOT NULL 化は INPLACE だがテーブル再構築を伴う(同時 DML は可、strict モード前提)。SQL Server は `ALTER COLUMN ... NOT NULL` で全件検証する(Enterprise では `WITH (ONLINE = ON)` 可、2016+)。SQLite は 3.53.0 で `ALTER COLUMN ... SET NOT NULL` が追加されたが、それ以前はテーブル再作成(FT-012)が必要。
- **トレードオフ・例外**: 小さなテーブルでは単純な `SET NOT NULL` で十分。

### FT-004 デフォルト値付きの列追加

- **重要度**: high
- **検出のヒント**: 大きなテーブルへの `ADD COLUMN ... NOT NULL DEFAULT ...`。既定値が `random()`、`gen_random_uuid()`、`clock_timestamp()` のような揮発性関数。
- **理由**: 方言とバージョンによっては、全行に値を書き込むテーブル書き換えが発生し、その間ロックが続く。
- **推奨**: 定数(または非揮発性)の既定値で追加し、揮発性の値が必要なら列を NULL 許容で追加してからバッチでバックフィルし、FT-003 で NOT NULL 化する。
- **方言別の注意**: PostgreSQL 11+ は非揮発性の既定値ならメタデータのみで追加できる(`now()` は文実行時に 1 回評価されるので可)。揮発性の既定値はテーブルとインデックスを書き換える。MySQL 8.0.12+ は ADD COLUMN の既定アルゴリズムが INSTANT(8.0.29 未満は末尾追加のみ)。ただし INSTANT な列追加・削除は 1 テーブル 64 回(行バージョン数)までで、上限に達したら再構築が必要。SQL Server 2012+ の Enterprise では、ランタイム定数の既定値を持つ NOT NULL 列の追加はメタデータ操作。SQLite の ADD COLUMN は NOT NULL なら非 NULL の既定値が必須で、`CURRENT_TIMESTAMP` や括弧付きの式は既定値にできない。
- **トレードオフ・例外**: なし。既定値の性質を確認してから適用する。

### FT-005 列・テーブルのリネーム

- **重要度**: medium
- **検出のヒント**: diff に `RenameColumn` やテーブル名変更がある。
- **理由**: リネーム自体はほとんどの方言でメタデータ操作だが、旧名を使う稼働中のアプリ、ビュー、レポート、ETL が即座に壊れる。
- **推奨**: expand/contract(FT-001)で行う。新しい列を追加して二重書き込み・バックフィルし、読み取りを移してから旧列を削除する。テーブル名なら旧名の互換ビューを一時的に置く方法もある。
- **方言別の注意**: MySQL は 8.0.28 から列のリネームを INSTANT で実行できる。SQLite は 3.25.0 で `RENAME COLUMN` が追加された。PostgreSQL は `ALTER TABLE ... RENAME` で瞬時に終わるが ACCESS EXCLUSIVE ロックを短時間取る(FT-008 のロック待ちに注意)。
- **トレードオフ・例外**: アプリとスキーマを同時に停止して切り替えられるなら単純なリネームでよい。

### FT-006 列の削除

- **重要度**: medium
- **検出のヒント**: diff に `DropColumn` / `DropTable`。
- **理由**: データは戻らない。旧アプリや ORM のキャッシュ(列一覧を起動時に読むもの、`SELECT *` に依存するもの)がエラーになる。
- **推奨**: 先にアプリから参照を外してデプロイし、一定期間後に削除する。削除前にバックアップまたは退避テーブルへのコピーを取る。
- **方言別の注意**: PostgreSQL の `DROP COLUMN` はメタデータ操作(領域は後の書き換えで回収)。MySQL 8.0.29+ は INSTANT で削除可能。SQLite 3.35.0+ の `DROP COLUMN` は、その列が PK、UNIQUE、インデックス、FK、CHECK、生成列、トリガ、ビュー等から参照されていると失敗する。
- **トレードオフ・例外**: なし。destructive change として必ず明示する。

### FT-007 列の型変更

- **重要度**: high
- **検出のヒント**: diff の `AlterColumn` で型が変わる(`int`→`bigint`、`text(50)`→`text(20)`、`text`→`int`)。
- **理由**: 多くの型変更はテーブル全体の書き換えとインデックス再構築を伴い、その間ロックが続く。縮小方向の変更はデータ切り捨てや失敗の危険がある。
- **推奨**: 大きなテーブルでは新しい型の列を追加し、バックフィル・切り替え(FT-001)を行う。`int` PK の枯渇対策(INT-016)は早めに計画する。
- **方言別の注意**: PostgreSQL は二進互換な変更(`varchar(n)` の拡大、`varchar`→`text`)なら書き換え不要だが、それ以外は書き換え。MySQL の型変更は COPY(同時 DML 不可)。`VARCHAR` の拡大は長さバイトが変わらない範囲(0〜255 バイト内、または 256 バイト以上同士)なら INPLACE。SQL Server 2016+ の Enterprise は `ALTER COLUMN ... WITH (ONLINE = ON)` が使える。
- **トレードオフ・例外**: 小さなテーブルなら直接変更でよい。

### FT-008 PostgreSQL: インデックス作成とロック待ちの連鎖

- **重要度**: high
- **検出のヒント**: 本番適用するマイグレーションに `CREATE INDEX`(CONCURRENTLY なし)や ACCESS EXCLUSIVE を取る `ALTER TABLE` があり、`lock_timeout` の設定が無い。
- **理由**: 通常の `CREATE INDEX` は構築中ずっと書き込みをブロックする。また ALTER TABLE がロック待ちになると、その後ろに並んだ通常の SELECT まで待たされ、短時間で全面停止に至る。
- **推奨**:
  ```sql
  SET lock_timeout = '3s';
  CREATE INDEX CONCURRENTLY orders_user_id ON orders (user_id);
  ```
  失敗したら INVALID なインデックスが残るので `DROP INDEX CONCURRENTLY` して再実行する。ロック取得はタイムアウト付きでリトライする。
- **方言別の注意**: `CREATE INDEX CONCURRENTLY` はトランザクションブロック内で実行できず、テーブルを 2 回走査し既存トランザクションの終了を待つため時間がかかる。パーティション化された親テーブルには直接使えないので、各パーティションで CONCURRENTLY に作成してから親に作成する。`REINDEX CONCURRENTLY` は 12+。
- **トレードオフ・例外**: マイグレーションツールが自動でトランザクションを張る場合は、そのマイグレーションだけ無効化する必要がある。

### FT-009 PostgreSQL: 制約の追加(NOT VALID / VALIDATE、USING INDEX)

- **重要度**: high
- **検出のヒント**: 既存の大きなテーブルへの `ADD FOREIGN KEY`、`ADD CHECK`、`ADD PRIMARY KEY/UNIQUE`。
- **理由**: 通常の制約追加は既存行を検証する間、書き込みをブロックする。FK の追加は参照元と参照先の両方に SHARE ROW EXCLUSIVE ロックを取る。
- **推奨**: FK と CHECK は `NOT VALID` で追加(既存行の検証を省略し、新しい行には即時適用)してから、別トランザクションで `VALIDATE CONSTRAINT` する。検証中のロックは SHARE UPDATE EXCLUSIVE(FK なら参照先に ROW SHARE も)で、通常の読み書きを妨げない。PK/UNIQUE は先に一意インデックスを CONCURRENTLY で作ってから付け替える。
  ```sql
  ALTER TABLE orders ADD CONSTRAINT orders_user_fk
    FOREIGN KEY (user_id) REFERENCES users(id) NOT VALID;
  ALTER TABLE orders VALIDATE CONSTRAINT orders_user_fk;
  CREATE UNIQUE INDEX CONCURRENTLY users_email_uq ON users (email);
  ALTER TABLE users ADD CONSTRAINT users_email_key UNIQUE USING INDEX users_email_uq;
  ```
- **トレードオフ・例外**: `NOT VALID` のまま放置すると、オプティマイザは制約を前提にできず、既存の違反行も残る。必ず VALIDATE まで行う。

### FT-010 MySQL: Online DDL(ALGORITHM / LOCK)とメタデータロック

- **重要度**: high
- **検出のヒント**: MySQL 向けのマイグレーションで `ALGORITHM`/`LOCK` 句が無い、または COPY になる操作(型変更、FK 追加など)を大きなテーブルに行っている。
- **理由**: 操作によって INSTANT(メタデータのみ)、INPLACE(多くは同時 DML 可)、COPY(テーブルコピー、同時 DML 不可)が自動選択される。どの操作でも開始と終了時に排他的なメタデータロックが必要で、長時間トランザクションがあると DDL が待ち、その後ろの全クエリが詰まる。
- **推奨**: `ALGORITHM=INSTANT` または `ALGORITHM=INPLACE, LOCK=NONE` を明示し、満たせない場合はエラーで止まるようにする。`lock_wait_timeout` を短く設定する。COPY になる大規模変更は gh-ost や pt-online-schema-change を検討する。
  ```sql
  ALTER TABLE orders ADD INDEX orders_user_id (user_id), ALGORITHM=INPLACE, LOCK=NONE;
  ```
- **方言別の注意**: セカンダリインデックスの追加は INPLACE で同時 DML 可(FULLTEXT は不可)。FK の追加は `foreign_key_checks=0` のときだけ INPLACE、それ以外は COPY。DDL は暗黙コミットされトランザクションに含められない(DIA-MY-007)。レプリカでは DDL が単一スレッドで再実行されるため、同じ時間だけ遅延しうる。
- **トレードオフ・例外**: INPLACE でもテーブル再構築を伴う操作は I/O 負荷が大きい。

### FT-011 SQL Server: ONLINE = ON とエディション要件

- **重要度**: high
- **検出のヒント**: SQL Server 向けの `CREATE INDEX`/`ALTER INDEX REBUILD`/`ALTER COLUMN` に `WITH (ONLINE = ON)` が無い。Standard エディションで無停止を前提にしている。
- **理由**: オフラインのインデックス操作は構築中テーブルをロックする。オンライン操作は SQL Server 2019/2022 では Enterprise エディション(と、機能が同等の Developer エディション)でのみ使え、Standard では使えない。Azure SQL Database / Managed Instance では使える。
- **推奨**: Enterprise では `ONLINE = ON` を指定し、長時間の操作は `RESUMABLE = ON`(オンラインのインデックス再構築は 2017+、作成は 2019+)で中断・再開可能にする。`WAIT_AT_LOW_PRIORITY` でロック待ちの影響を抑える。
  ```sql
  CREATE INDEX IX_orders_user ON dbo.orders (user_id)
    WITH (ONLINE = ON, RESUMABLE = ON, MAX_DURATION = 60 MINUTES);
  ```
- **方言別の注意**: オンライン操作でも開始時と終了時に短いスキーマロック(終了時は Sch-M)が必要。制約を `WITH NOCHECK` で追加すると既存行を検証せず速いが、制約は「信頼されない」状態になりオプティマイザに使われない。後で `ALTER TABLE ... WITH CHECK CHECK CONSTRAINT` で検証する。
- **トレードオフ・例外**: Standard では、低負荷時間帯のメンテナンスウィンドウで実行するか、新テーブルへの移行方式をとる。

### FT-012 SQLite: 限定的な ALTER とテーブル再作成パターン

- **重要度**: medium
- **検出のヒント**: SQLite 向けの diff で、型変更、制約(CHECK/FK/UNIQUE/PK)の追加・変更、列の並べ替えが必要になっている。
- **理由**: SQLite の ALTER TABLE が直接サポートするのは RENAME TABLE、RENAME COLUMN、ADD COLUMN、DROP COLUMN(と 3.53.0+ の NOT NULL の付け外し)のみ。それ以外はテーブルの再作成が必要。
- **推奨**: 公式の手順に従う: FK を無効化 → トランザクション開始 → 新定義で `new_t` を作成 → データをコピー → 旧テーブルを削除 → `new_t` をリネーム → インデックス・トリガ・ビューを再作成 → `PRAGMA foreign_key_check` → コミット → FK を再有効化。
- **方言別の注意**: `PRAGMA foreign_keys` はトランザクション内で実行してもエラーにならず単に無視されるので、必ずトランザクションの外で切り替える。SQLite の DDL はトランザクショナルなので、途中で失敗してもロールバックできる。
- **トレードオフ・例外**: 再作成中はデータベース全体の書き込みがブロックされる(SQLite は単一ライター)。大きな DB では時間を見積もる。

### FT-013 参照アクションと CASCADE の影響範囲

- **重要度**: high
- **検出のヒント**: digest の FK に `ON DELETE CASCADE` が連鎖している(親 → 子 → 孫)。ユーザーやテナントなどの根幹テーブルからの CASCADE。逆に、参照アクションが全く指定されていない。
- **理由**: 1 行の削除が多数のテーブル・大量の行に波及し、長時間のロックや意図しない大量削除を起こす。操作ミスの被害が拡大する。
- **推奨**: CASCADE は「親と運命を共にする従属データ」(注文 → 注文明細)に限定する。重要な関連は `RESTRICT`/`NO ACTION` にし、削除はアプリで明示的にバッチ処理する。任意の関連には `SET NULL` を検討する。
- **方言別の注意**: SQL Server は、複数の CASCADE 経路や循環が生じる FK 定義を拒否する。MySQL では CASCADE による変更はトリガを起動せず、連鎖の深さは 15 段まで。SQLite は FK 自体が既定で無効(DIA-SQ-002)。
- **トレードオフ・例外**: テナント削除のような一括削除は、CASCADE ではなくパーティションやバッチ削除で計画的に行う。

### FT-014 ソフトデリートとハードデリート

- **重要度**: medium
- **検出のヒント**: `deleted_at`/`is_deleted` 列があるのに UNIQUE やインデックスがそれを考慮していない。または復元や監査の要件があるのに物理削除している。
- **理由**: ソフトデリートは復元と監査に強いが、全クエリに `deleted_at IS NULL` が必要になり、UNIQUE(削除済みの行と同じ値で再登録できない)、FK(削除済みの親を参照し続ける)、データ量の増加、個人情報削除の要件と衝突する。
- **推奨**: ソフトデリートを採用するなら、一意性は部分一意インデックス(`WHERE deleted_at IS NULL`)、主要インデックスも部分インデックスにする。長期的には削除済みの行をアーカイブテーブルに移す。復元が不要なら、ハードデリート + 監査テーブル(FT-017)のほうが単純。
- **方言別の注意**: MySQL には部分インデックスが無いため、「有効な行の中で一意」の表現には、生成列(有効なら値、削除済みなら NULL)に UNIQUE を張るなどの工夫が必要。
- **トレードオフ・例外**: 法令による削除義務(個人情報)がある場合は、ソフトデリート後に物理削除または匿名化する仕組みが要る。

### FT-015 冪等キー

- **重要度**: medium
- **検出のヒント**: 決済、注文作成、Webhook 受信、メッセージ消費など、リトライで二重実行されると困る処理のテーブルに、一意な外部リクエスト ID が無い。
- **理由**: ネットワーク障害時のクライアントリトライやメッセージの再配信(at-least-once)で、同じ操作が二重に記録される。
- **推奨**: クライアントが生成した冪等キーまたは外部イベント ID を保存し、UNIQUE 制約で重複を拒否する。INSERT の一意制約違反を「処理済み」とみなす。
  ```sql
  ALTER TABLE payments ADD COLUMN idempotency_key varchar(64) NOT NULL;
  CREATE UNIQUE INDEX payments_idem ON payments (merchant_id, idempotency_key);
  ```
- **トレードオフ・例外**: 冪等キーの保持期間を決め、古いキーは削除してよい。キーのスコープ(テナント、API クライアント)を含めて一意にする。

### FT-016 楽観ロック(バージョン列)

- **重要度**: medium
- **検出のヒント**: 複数ユーザーが同じ行を編集する(管理画面、ドキュメント、設定)のに、`version` や `updated_at` による競合検出の仕組みが無い。
- **理由**: 読んでから書くまでの間に他者の更新があると、後勝ちで黙って上書きされる(lost update)。
- **推奨**: 整数の `version` 列を持ち、更新時に一致を条件にしてインクリメントする。更新件数 0 なら競合として扱う。
  ```sql
  UPDATE documents SET body = ?, version = version + 1
  WHERE id = ? AND version = ?;
  ```
- **方言別の注意**: 時刻列での代用は精度や時計のずれで衝突を見逃すことがあるので、整数を推奨する。SQL Server には自動更新される `rowversion` 型がある。
- **トレードオフ・例外**: 競合が頻発する箇所(カウンタなど)は悲観ロックやアトミック更新のほうが適する。

### FT-017 監査ログと履歴テーブル

- **重要度**: medium
- **検出のヒント**: 金額、権限、個人情報、契約状態など変更履歴が必要なテーブルに、履歴や監査の仕組みが無い。または監査テーブルが UPDATE/DELETE 可能な通常テーブルになっている。
- **理由**: 「いつ誰が何を変えたか」が残らないと、障害調査・不正調査・誤操作からの復旧ができない。
- **推奨**: 追記専用の履歴テーブル(`entity_id`, `changed_at`, `actor_id`, `operation`, 変更前後の値)を用意し、アプリ用のロールには INSERT 権限だけを与える。有効期間(`valid_from`, `valid_to`)付きの履歴設計も選択肢。
- **方言別の注意**: SQL Server 2016+ はシステムバージョン管理テンポラルテーブルで履歴を自動保持できる。PostgreSQL と MySQL には同等の組み込み機能は無く、トリガかアプリで実装する(PostgreSQL では拡張機能もある)。
- **トレードオフ・例外**: 監査テーブルは急速に大きくなるので、パーティショニングと保持期間(SCALE-012)を併せて設計する。

### FT-018 作成・更新時刻と時刻の基準

- **重要度**: medium
- **検出のヒント**: 主要テーブルに `created_at`/`updated_at` が無い、`NN` でない、DB 側の既定値が無い。時刻型がタイムゾーン無し(`ts`)で基準が不明。linter の `L required-columns`。
- **理由**: 作成・更新時刻は障害調査、差分同期、データ修復、レプリカの鮮度判定の基礎になる。アプリサーバごとの時計やタイムゾーンの違いで順序が狂うことがある。
- **推奨**: `created_at tstz NOT NULL DEFAULT CURRENT_TIMESTAMP` を DB 側で付与する。`updated_at` は更新時に必ず更新されるようにする(トリガ、ORM、MySQL の `ON UPDATE CURRENT_TIMESTAMP`)。保存は UTC かタイムゾーン付きの型にする(型の選択は INT-003)。
- **トレードオフ・例外**: 追記専用のイベントテーブルには `updated_at` は不要。

### FT-019 バックアップ・PITR・レプリケーションに影響するスキーマ

- **重要度**: high
- **検出のヒント**: PK の無いテーブル(linter の `L table-no-primary-key`)。PostgreSQL の UNLOGGED テーブル。巨大な単一テーブル。
- **理由**: 論理レプリケーションや CDC(変更データキャプチャ)は行を一意に特定する手段を必要とする。PK が無いと、レプリカ側の適用が極端に遅くなったり、更新・削除の複製自体ができなかったりする。
- **推奨**: 全テーブルに PK を持たせる。巨大テーブルはパーティショニングでリストアやメンテナンスの単位を小さくする。UNLOGGED テーブルには再生成可能なデータだけを置く。
- **方言別の注意**: PostgreSQL の論理レプリケーションでは、UPDATE/DELETE を発行するテーブルに replica identity(既定は PK)が必要で、無いと発行元で UPDATE/DELETE がエラーになる。UNLOGGED テーブルは WAL を書かないため、クラッシュ後に空になり、物理レプリカにも複製されない。MySQL の行ベースレプリケーションでは PK の無いテーブルの更新がレプリカで非常に遅くなりうる。Group Replication は PK(または同等の一意キー)を必須とする。MySQL 8.0.30+ には PK を持たないテーブルに不可視の PK を自動生成するオプション(`sql_generate_invisible_primary_key`)がある。
- **トレードオフ・例外**: 一時的な集計用テーブルなどはこの限りではないが、その場合も復旧手順を明確にする。

### FT-020 制約は DB で強制する

- **重要度**: high
- **検出のヒント**: FK、UNIQUE、CHECK、NOT NULL がほとんど無く、整合性をアプリのバリデーションに任せている。`~>t.c`(ソフト参照)が多い。
- **理由**: アプリのチェックは並行実行(チェックと書き込みの間の競合)、別経路(バッチ、管理ツール、手作業の SQL、別サービス)、バグで簡単にすり抜ける。DB 制約だけが全経路に対して常に有効。
- **推奨**: 不変条件(一意性、参照整合性、値域、必須)は DB 制約で宣言し、アプリのバリデーションはユーザー向けのエラーメッセージのために併用する。
- **トレードオフ・例外**: シャード間・サービス間の参照、極端な書き込み負荷、意図的に孤児を許すログ系では、ソフト参照と定期的な整合性チェックで代替する(INT-014)。

### FT-021 単一競合点(グローバルカウンタ、シングルトン行)の回避

- **重要度**: medium
- **検出のヒント**: 1 行だけのテーブル(`settings`, `sequences`, `counters`)を多数のトランザクションが更新する。採番テーブルで連番(請求書番号など)を手動発行している。
- **理由**: 同じ行への更新は直列化され、スループットの上限になり、デッドロックやロック待ちのタイムアウトの温床になる。長いトランザクション内で採番すると、その間すべての採番が止まる。
- **推奨**: 採番は DB のシーケンス/identity を使う(トランザクション外で進み、競合しない)。欠番が許されない番号(法定の請求書番号など)は、採番をトランザクションの最後に行う、または確定時のバッチで付番するなど、ロックの保持時間を最小化する。設定行は読み取り専用にし、更新はまれにする。カウンタは SCALE-013。
- **トレードオフ・例外**: シーケンスはロールバックで欠番が生じる。欠番を許容できるかを業務側に確認する。
