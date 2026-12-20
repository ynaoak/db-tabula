# Type Mapping Reference

Cross-dialect canonical type mappings used by the WASM core.
Lossy conversions are marked with ⚠ and produce `Warning` entries in the IR.

## CanonicalType → Native Type

| Canonical | MySQL | PostgreSQL | SQLite | SQL Server |
|---|---|---|---|---|
| `Bool` | `TINYINT(1)` | `BOOLEAN` | `INTEGER` ⚠ | `BIT` |
| `Int{Small,signed}` | `SMALLINT` | `SMALLINT` | `INTEGER` | `SMALLINT` |
| `Int{Small,unsigned}` | `SMALLINT UNSIGNED` | `SMALLINT` | `INTEGER` | `SMALLINT` |
| `Int{Regular,signed}` | `INT` | `INTEGER` | `INTEGER` | `INT` |
| `Int{Regular,unsigned}` | `INT UNSIGNED` | `INTEGER` | `INTEGER` | `INT` |
| `Int{Big,signed}` | `BIGINT` | `BIGINT` | `INTEGER` | `BIGINT` |
| `Int{Big,unsigned}` | `BIGINT UNSIGNED` | `BIGINT` | `INTEGER` | `BIGINT` |
| `Float{Single}` | `FLOAT` | `REAL` | `REAL` | `REAL` |
| `Float{Double}` | `DOUBLE` | `DOUBLE PRECISION` | `REAL` | `FLOAT` |
| `Decimal{p,s}` | `DECIMAL(p, s)` | `NUMERIC(p, s)` | `NUMERIC(p, s)` | `DECIMAL(p, s)` |
| `Text{None}` | `LONGTEXT` | `TEXT` | `TEXT` | `NVARCHAR(MAX)` |
| `Text{Some(n)}` | `VARCHAR(n)` | `VARCHAR(n)` | `TEXT` | `NVARCHAR(n)` |
| `Text{Some(MAX)}` | `TEXT` | `VARCHAR` | `TEXT` | `NVARCHAR(MAX)` |
| `DateTime{tz:false, p:0}` | `DATETIME` | `TIMESTAMP(0)` | `TEXT` ⚠ | `DATETIME2(0)` |
| `DateTime{tz:false, p:6}` | `DATETIME(6)` | `TIMESTAMP` | `TEXT` ⚠ | `DATETIME2(6)` |
| `DateTime{tz:true, p:6}` | `DATETIME` ⚠ | `TIMESTAMPTZ` | `TEXT` ⚠ | `DATETIMEOFFSET(6)` |
| `DateTime{tz:true, p:7}` | `DATETIME` ⚠ | `TIMESTAMPTZ(7)` | `TEXT` ⚠ | `DATETIMEOFFSET` |
| `Date` | `DATE` | `DATE` | `TEXT` ⚠ | `DATE` |
| `Time{p:0}` | `TIME` | `TIME(0)` | `TEXT` ⚠ | `TIME(0)` |
| `Json` | `JSON` | `JSONB` | `TEXT` ⚠ | `NVARCHAR(MAX)` ⚠ |
| `Uuid` | `CHAR(36)` ⚠ | `UUID` | `TEXT` ⚠ | `UNIQUEIDENTIFIER` |
| `Binary{None}` | `LONGBLOB` | `BYTEA` | `BLOB` | `VARBINARY(MAX)` |
| `Binary{Some(n)}` | `BLOB` (≤64KiB) / `LONGBLOB` | `BYTEA` | `BLOB` | `VARBINARY(n)` |
| `Enum{name}` | `VARCHAR(255)` ⚠ | `{name}` (type ref) | `TEXT` ⚠ | `NVARCHAR(100)` ⚠ |
| `Array{element}` | `JSON` ⚠ | `{element}[]` | `TEXT` ⚠ | `NVARCHAR(MAX)` ⚠ |
| `Custom{raw}` | `{raw}` | `{raw}` | `{raw}` | `{raw}` |

### CanonicalType → DBML / Atlas HCL / Tabula DSL

Cross-format targets. DBML and Tabula DSL round-trip (parser + emitter); Atlas
HCL is emit-only.

| Canonical | DBML | Atlas HCL (`type = …`) | Tabula DSL |
|---|---|---|---|
| `Bool` | `boolean` | `boolean` | `bool` |
| `Int{Small}` | `smallint` | `smallint` | `smallint` |
| `Int{Regular}` | `int` | `int` | `int` |
| `Int{Big}` | `bigint` | `bigint` | `bigint` |
| `Float{Single}` | `float` | `float` | `float` |
| `Float{Double}` | `double` | `double` | `double` |
| `Decimal{p,s}` | `decimal(p,s)` | `decimal(p,s)` | `decimal(p,s)` |
| `Text{None}` | `text` | `text` | `text` |
| `Text{Some(n)}` | `varchar(n)` | `varchar(n)` | `varchar(n)` |
| `Text{Some(MAX)}` | `varchar` | `varchar` | `varchar` |
| `DateTime{tz:false}` | `timestamp` | `timestamp` | `timestamp` |
| `DateTime{tz:true}` | `timestamptz` | `timestamptz` | `timestamptz` |
| `Date` | `date` | `date` | `date` |
| `Time{tz:false}` | `time` | `time` | `time` |
| `Time{tz:true}` | `timetz` | `timetz` | `timetz` |
| `Json` | `json` | `json` | `json` |
| `Uuid` | `uuid` | `uuid` | `uuid` |
| `Binary{…}` | `blob` | `binary` | `bytes` |
| `Enum{name}` | `{name}` | `enum.{name}` (ref) | `{name}` |
| `Array{element}` | `{element}[]` | `sql("{element}[]")` | `{element}[]` |
| `Custom{raw}` | `{raw}` | `sql("{raw}")` | `{raw}` |

Tabula DSL columns are **NOT NULL by default**; a nullable column carries a
trailing `?` on its type (`bio text?`). Flags are `@`-prefixed
(`@pk @auto @unique`), defaults use `= value`, and foreign keys use
`-> table.col @cascade`. A **soft reference** — a logical link shown in the ER
diagram (dashed) and code relations but **not** emitted as a SQL `FOREIGN KEY`
— uses `~> table.col` or `-> table.col @soft`. **Stored functions** and **triggers**
live in top-level `functions { … }` and `triggers { … }` blocks, one entry per line
by name. A function entry is `NAME [@params "…"] [@returns TYPE] [@lang LANG] @do "body"`
(emitted as `CREATE FUNCTION`, before triggers). A trigger entry is
`NAME @on TABLE @(before|after|insteadof) EVENTS [@statement] [@when "…"]
(@func NAME | @do "…")` — `@on` names the target table, `@statement` switches from the
default row-level to statement-level, `@func NAME` is shorthand for
`EXECUTE FUNCTION NAME()`, and `@do "…"` emits a raw action verbatim — rendered as
`CREATE TRIGGER` per dialect.

### CanonicalType → AI / interchange formats

The IR can also be emitted as machine-/AI-friendly formats for cross-language
codegen. All are emit-only.

| Canonical | JSON Schema (`type` / `format`) | YAML / Markdown type token |
|---|---|---|
| `Int{Small/Regular/Big}` | `integer` / `int16`·`int32`·`int64` | `smallint`/`int`/`bigint` |
| `Float{Single/Double}` | `number` / `float`·`double` | `float`/`double` |
| `Decimal{p,s}` | `string` / `decimal` | `decimal(p,s)` |
| `Text{…}` | `string` (+ `maxLength`) | `text`/`varchar(n)` |
| `Bool` | `boolean` | `bool` |
| `DateTime` | `string` / `date-time` | `timestamp`/`timestamptz` |
| `Date` / `Time` | `string` / `date` · `time` | `date`/`time` |
| `Json` | `{}` (any) | `json` |
| `Uuid` | `string` / `uuid` | `uuid` |
| `Binary{…}` | `string` / `contentEncoding: base64` | `bytes` |
| `Enum{name}` | `$ref: #/$defs/{name}` | `{name}` |
| nullable | `type: ["…","null"]` (or `anyOf`) | `nullable: true` (YAML) / `YES` (MD) |

JSON Schema emits one `$defs` entry per table (object with `properties` +
`required`) and per enum. YAML and Markdown render a per-table view; Markdown is
a data dictionary (one table section with a columns table).

### CanonicalType → language types (codegen)

The IR can be emitted as model classes/structs for application code, each with a
table descriptor (table name + primary key + columns) usable by migration /
deployment tooling. All are emit-only.

| Canonical | TypeScript | Go | Python | Rust |
|---|---|---|---|---|
| `Int{Small/Regular/Big}` | `number` | `int16`/`int32`/`int64` | `int` | `i16`/`i32`/`i64` |
| `Float{Single/Double}` | `number` | `float32`/`float64` | `float` | `f32`/`f64` |
| `Decimal` | `string` | `string` | `Decimal` | `String` |
| `Text` | `string` | `string` | `str` | `String` |
| `Bool` | `boolean` | `bool` | `bool` | `bool` |
| `DateTime`/`Date`/`Time` | `string` | `time.Time` | `datetime`/`date`/`time` | `String` |
| `Json` | `unknown` | `json.RawMessage` | `Any` | `serde_json::Value` |
| `Uuid` | `string` | `string` | `UUID` | `String` |
| `Binary` | `string` | `[]byte` | `bytes` | `Vec<u8>` |
| `Enum{name}` | union type | `type X string` | `str, Enum` | `enum` |
| `Array{el}` | `el[]` | `[]el` | `list[el]` | `Vec<el>` |
| nullable | `T \| null` | `*T` | `Optional[T]` | `Option<T>` |

| Canonical | PHP | Ruby (COLUMNS type) | MoonBit | C# |
|---|---|---|---|---|
| `Int{Small/Regular/Big}` | `int` | `smallint`/`int`/`bigint` | `Int`/`Int`/`Int64` | `short`/`int`/`long` |
| `Float{Single/Double}` | `float` | `float`/`double` | `Float`/`Double` | `float`/`double` |
| `Decimal` | `string` | `decimal(p,s)` | `String` | `decimal` |
| `Text` | `string` | `text`/`varchar(n)` | `String` | `string` |
| `Bool` | `bool` | `bool` | `Bool` | `bool` |
| `DateTime`/`Date`/`Time` | `string` | `timestamp`/`date`/`time` | `String` | `DateTime`/`DateOnly`/`TimeOnly` |
| `Json` | `array` | `json` | `String` | `string` |
| `Uuid` | `string` | `uuid` | `String` | `Guid` |
| `Binary` | `string` | `bytes` | `Bytes` | `byte[]` |
| `Enum{name}` | backed `enum` | module of consts | `enum` (+`to_string`) | `enum` |
| `Array{el}` | `array` | — | `Array[el]` | `List<el>` |
| nullable | `?T` | — | `T?` | `T?` |

PHP emits PHP 8.1 backed `enum`s + classes with `TABLE`/`PRIMARY_KEY` consts.
Ruby (dynamically typed) emits enum modules + classes with `attr_accessor`,
`TABLE`/`PRIMARY_KEY`, and a typed `COLUMNS` map. MoonBit emits `enum`
(+`to_string`) / `struct` with `<table>_table` / `<table>_primary_key` bindings.
C# emits `enum`s + classes with `[Column]` attributes (EF-friendly) and
`Table`/`PrimaryKey` members.

### More codegen targets

| Target | Form | Key representations |
|---|---|---|
| **Java** | JPA `@Entity` class | boxed types, `@Column`/`@Id`, `@ManyToOne`/`@OneToMany`, `TABLE`/`PRIMARY_KEY` |
| **Kotlin** | `data class` | `T?` nullable, `companion object` `TABLE`/`PRIMARY_KEY` |
| **Swift** | `Codable struct` | `T?` nullable, `Date`/`UUID`/`Data`, static `table`/`primaryKey` |
| **Dart** | class + ctor | `T?` nullable, `required` params, static `table`/`primaryKey` |
| **Elixir** | `Ecto.Schema` | `field`, `belongs_to`/`has_many`, `Ecto.Enum` |
| **Scala** | Scala 3 `case class` | `Option[T]`, companion `table`/`primaryKey` |
| **C++** | `struct` | `std::optional<T>`, `std::shared_ptr` relations, `TABLE` |
| **Protocol Buffers** | proto3 `message` | `optional`/`repeated`, enum `*_UNSPECIFIED=0` |
| **GraphQL** | SDL `type` | `!` for non-null, object/list relation fields |
| **Prisma** | `model` | `@id`/`@@id`/`@unique`/`@default`, `@relation`, `@@map` |
| **OpenAPI** | 3.1 `components.schemas` | JSON Schema per table/enum, `$ref` for enums |

### Relations (navigation fields)

Foreign keys are turned into navigation relations on the generated models:
**belongs-to** (to-one, from a table's own FKs; field derived from a `*_id`
column or the target table name) and **has-many** (to-one's reverse, from FKs in
other tables). They are rendered idiomatically per target — Prisma `@relation` +
back-relation lists, Ecto `belongs_to`/`has_many`, JPA `@ManyToOne`/`@OneToMany`,
EF Core navigation properties, GraphQL object/list fields, and plain optional
object / collection fields elsewhere. To-one relations are optional and, where a
language needs it (Rust, C++), boxed/shared so self-referential tables work.
Flat data-shape outputs (JSON Schema, YAML, Markdown, Protocol Buffers, OpenAPI)
do **not** embed relations.

Type/class names are `PascalCase`d from the table name. The emitted descriptor is
`const <T>Table` (TS), `TableName()` + `<T>PrimaryKey` (Go), `__tablename__` /
`__primary_key__` / `__columns__` (Python), and `impl <T> { TABLE, PRIMARY_KEY }`
(Rust). Reserved-word and non-identifier column names are escaped (e.g. Rust
`r#type`, with `#[serde(rename)]` when the field name changes).

Notes (DBML signedness is not represented, so unsigned ints round-trip as
signed; auto-increment maps to the `increment` setting; single-column unique
becomes a `[unique]` index; partial-index predicates are preserved as an index
`note`). Atlas HCL emits `schema`/`enum`/`table` blocks with `primary_key`,
`index`, `foreign_key`, and `check`; referential actions use Atlas tokens
(`CASCADE`, `SET_NULL`, `SET_DEFAULT`, `RESTRICT`, `NO_ACTION`).

## Native → CanonicalType

### MySQL

| Native | Canonical | Notes |
|---|---|---|
| `TINYINT(1)` | `Bool` | MySQL convention for BOOLEAN |
| `TINYINT(1) UNSIGNED` | `Bool` | |
| `TINYINT` | `Int{Small,signed}` | |
| `TINYINT UNSIGNED` | `Int{Small,unsigned}` | |
| `SMALLINT` | `Int{Small,signed}` | |
| `SMALLINT UNSIGNED` | `Int{Small,unsigned}` | |
| `MEDIUMINT` | `Int{Regular,signed}` | ⚠ no exact canonical match |
| `INT` / `INTEGER` | `Int{Regular,signed}` | |
| `INT UNSIGNED` | `Int{Regular,unsigned}` | |
| `BIGINT` | `Int{Big,signed}` | |
| `BIGINT UNSIGNED` | `Int{Big,unsigned}` | |
| `FLOAT` | `Float{Single}` | |
| `FLOAT(p)` p≤24 | `Float{Single}` | |
| `FLOAT(p)` p>24 | `Float{Double}` | |
| `DOUBLE` | `Float{Double}` | |
| `DECIMAL(p,s)` | `Decimal{p,s}` | |
| `BOOLEAN` / `BOOL` | `Bool` | Alias for TINYINT(1) |
| `VARCHAR(n)` | `Text{Some(n)}` | |
| `CHAR(n)` | `Text{Some(n)}` | |
| `TEXT` | `Text{None}` | |
| `TINYTEXT` | `Text{Some(255)}` | |
| `MEDIUMTEXT` / `LONGTEXT` | `Text{None}` | |
| `DATETIME` | `DateTime{tz:false,p:0}` | |
| `TIMESTAMP` | `DateTime{tz:false,p:0}` | Not TZ-aware like PG |
| `DATE` | `Date` | |
| `TIME` | `Time{tz:false,p:0}` | |
| `JSON` | `Json` | |
| `ENUM(...)` | `Custom{raw}` | Inline enum; no canonical equivalent |
| `TINYBLOB` / `BLOB` | `Binary{...}` | |
| `UUID` | `Uuid` | Rare in MySQL DDL |

### PostgreSQL

| Native | Canonical | Notes |
|---|---|---|
| `SMALLINT` / `INT2` | `Int{Small,signed}` | |
| `INTEGER` / `INT` / `INT4` | `Int{Regular,signed}` | |
| `BIGINT` / `INT8` | `Int{Big,signed}` | |
| `SERIAL` | `Int{Regular,signed}` + `is_auto_increment` | |
| `BIGSERIAL` | `Int{Big,signed}` + `is_auto_increment` | |
| `REAL` / `FLOAT4` | `Float{Single}` | |
| `DOUBLE PRECISION` / `FLOAT8` | `Float{Double}` | |
| `NUMERIC(p,s)` / `DECIMAL(p,s)` | `Decimal{p,s}` | |
| `VARCHAR(n)` | `Text{Some(n)}` | |
| `TEXT` | `Text{None}` | |
| `BOOLEAN` | `Bool` | |
| `TIMESTAMPTZ` | `DateTime{tz:true,p:6}` | |
| `TIMESTAMP` | `DateTime{tz:false,p:6}` | |
| `DATE` | `Date` | |
| `TIMETZ` | `Time{tz:true,p:6}` | |
| `TIME` | `Time{tz:false,p:6}` | |
| `JSONB` | `Json` | |
| `JSON` | `Json` | |
| `UUID` | `Uuid` | |
| `BYTEA` | `Binary{None}` | |
| `type_name[]` | `Array{element}` | PG-specific |
| `CREATE TYPE ... AS ENUM` | `Enum{name}` | |

### SQLite

SQLite uses [type affinity](https://www.sqlite.org/datatype3.html). All types map to affinity classes:

| Native | Canonical | Notes |
|---|---|---|
| `INTEGER` / `INT` / `BIGINT` etc. | `Int{...}` | All map to single INTEGER affinity |
| `REAL` / `FLOAT` / `DOUBLE` | `Float{...}` | |
| `NUMERIC(p,s)` | `Decimal{p,s}` | |
| `TEXT` / `VARCHAR(n)` / `CHAR(n)` | `Text{...}` | All map to TEXT affinity |
| `BLOB` / `TINYBLOB` etc. | `Binary{None}` | |
| `INTEGER PRIMARY KEY AUTOINCREMENT` | `Int{Regular}` + `is_auto_increment` | SQLite rowid alias |

### SQL Server

| Native | Canonical | Notes |
|---|---|---|
| `TINYINT` | `Int{Small,unsigned}` | MSSQL TINYINT = 0..255 (unsigned byte) |
| `SMALLINT` | `Int{Small,signed}` | |
| `INT` | `Int{Regular,signed}` | |
| `BIGINT` | `Int{Big,signed}` | |
| `INT IDENTITY(1,1)` | `Int{Regular}` + `is_auto_increment` | |
| `REAL` | `Float{Single}` | |
| `FLOAT` / `FLOAT(53)` | `Float{Double}` | |
| `DECIMAL(p,s)` / `NUMERIC(p,s)` | `Decimal{p,s}` | |
| `NVARCHAR(n)` | `Text{Some(n)}` | |
| `NVARCHAR(MAX)` | `Text{None}` | |
| `BIT` | `Bool` | |
| `DATETIME2(p)` | `DateTime{tz:false,p}` | |
| `DATETIMEOFFSET(p)` | `DateTime{tz:true,p}` | |
| `DATE` | `Date` | |
| `TIME(p)` | `Time{tz:false,p}` | |
| `UNIQUEIDENTIFIER` | `Uuid` | |
| `VARBINARY(n)` / `VARBINARY(MAX)` | `Binary{...}` | |

### DBML

DBML types are conventional, lowercase, and free-form. The parser is
case-insensitive on type names.

| Native | Canonical | Notes |
|---|---|---|
| `int` / `integer` / `int4` / `serial` | `Int{Regular,signed}` | `serial`/`increment` sets auto-increment |
| `smallint` / `int2` / `tinyint` | `Int{Small,signed}` | |
| `bigint` / `int8` / `bigserial` | `Int{Big,signed}` | |
| `bool` / `boolean` / `bit` | `Bool` | |
| `float` / `real` / `float4` | `Float{Single}` | |
| `double` / `float8` | `Float{Double}` | |
| `decimal(p,s)` / `numeric` / `money` | `Decimal{p,s}` | |
| `varchar(n)` / `char(n)` | `Text{Some(n)}` | bare `varchar` → `Text{Some(MAX)}` |
| `text` / `longtext` / `string` / `clob` | `Text{None}` | |
| `timestamp` / `datetime` | `DateTime{tz:false,p:6}` | |
| `timestamptz` / `datetimeoffset` | `DateTime{tz:true,p:6}` | |
| `date` | `Date` | |
| `time` / `timetz` | `Time{…,p:6}` | |
| `json` / `jsonb` | `Json` | |
| `uuid` / `guid` | `Uuid` | |
| `blob` / `bytea` / `binary` / `bytes` | `Binary{None}` | |
| name of a declared `Enum` | `Enum{name}` | resolved via a pre-scan pass |
| anything else | `Custom{raw}` | |

Atlas HCL has no parser, so it has no Native → Canonical table.

## DEFAULT Expression Mapping

A column default is stored in the IR as the raw source expression
(`Column::default`), so the originating dialect round-trips unchanged. Emitting
that string verbatim into another dialect produces DDL the target rejects —
`gen_random_uuid()` is not a MySQL function, `TRUE` is not a SQL Server `BIT`
literal. `ir/default_convert.rs` therefore recovers the *intent* behind the
expression and re-spells it per target.

| Intent | Recognised spellings | PostgreSQL | MySQL | SQLite | SQL Server |
|---|---|---|---|---|---|
| Current timestamp | `now()`, `CURRENT_TIMESTAMP[(n)]`, `LOCALTIMESTAMP[(n)]`, `GETDATE()`, `GETUTCDATE()`, `SYSDATETIME()`, `SYSUTCDATETIME()`, `SYSDATETIMEOFFSET()`, `UTC_TIMESTAMP()`, `transaction_timestamp()`, `statement_timestamp()`, `clock_timestamp()`, `datetime('now')` | `now()` | `CURRENT_TIMESTAMP[(fsp)]` ※ | `CURRENT_TIMESTAMP` | `SYSDATETIME()` / `SYSDATETIMEOFFSET()` |
| Current date | `CURRENT_DATE`, `CURDATE()`, `date('now')`, `CAST(GETDATE() AS DATE)` | `CURRENT_DATE` | `(CURDATE())` | `CURRENT_DATE` | `CAST(SYSDATETIME() AS DATE)` |
| Current time | `CURRENT_TIME`, `CURTIME()`, `time('now')` | `CURRENT_TIME` | `(CURTIME())` | `CURRENT_TIME` | `CAST(SYSDATETIME() AS TIME)` |
| Random UUID | `gen_random_uuid()`, `uuid_generate_v4()`, `uuid_generate_v1()`, `random_uuid()`, `UUID()`, `NEWID()`, `NEWSEQUENTIALID()` | `gen_random_uuid()` | `(UUID())` ⚠ | *dropped* ⚠ | `NEWID()` |
| Sequence | `nextval(...)` | verbatim | *dropped* ⚠ | *dropped* ⚠ | *dropped* ⚠ |
| Boolean (on a `Bool` column) | `TRUE` / `FALSE` / `1` / `0` / `'1'` / `'0'` / `b'1'` / `b'0'` | `TRUE` / `FALSE` | `1` / `0` | `1` / `0` | `1` / `0` |
| Literal | quoted string, number, `NULL` | verbatim | PG `::type` cast stripped | cast stripped | cast stripped |
| Anything else | — | verbatim | verbatim ℹ | verbatim ℹ | verbatim ℹ |

※ MySQL requires the `CURRENT_TIMESTAMP(fsp)` precision to match the column's
own; the emitted `fsp` is taken from the emitted `DATETIME(p)` type, which is
`0` for a `TIMESTAMPTZ` source (the TZ conversion already drops precision).

Notes on the lossy cases:

- **MySQL UUID** (`Info`) — `DEFAULT (UUID())` needs MySQL 8.0.13+ (expression
  defaults) and yields a v1 time-ordered UUID, not a random v4.
- **SQLite UUID** (`Warning`) — SQLite has no UUID generator, so the default is
  dropped and the value must be supplied by the application.
- **Sequence outside PostgreSQL** (`Warning`) — dropped; use an auto-increment /
  `IDENTITY` column instead.
- **Unrecognised expressions** (`Info`) — emitted verbatim rather than guessed
  at, with a note to verify them against the target dialect.
- **`::type` casts** are stripped for non-PostgreSQL targets (`'draft'::post_status`
  → `'draft'`), since `::` is a syntax error everywhere else.

## Warning Categories

| Category | When triggered |
|---|---|
| `LossyConversion` | Type conversion loses information (e.g. TIMESTAMPTZ → DATETIME) |
| `UnsupportedFeature` | Target dialect has no equivalent (e.g. Array → JSON in MySQL) |
| `AmbiguousType` | Input type is ambiguous (e.g. MEDIUMINT has no canonical match) |
| `ParseError` | Statement could not be parsed at all |
