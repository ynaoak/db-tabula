//! Tabula DSL (`.tbl`) parser: concise schema text → Schema IR.
//!
//! Line-oriented, NOT NULL by default (nullable types carry a trailing `?`),
//! `@`-prefixed flags. Hand-written tokenizer + recursive-descent parser, like
//! the DBML parser. Supports `schema`, `enum`, `table` with columns (type,
//! `?` nullability, `@pk`/`@auto`/`@unique`, `= default`, inline `-> fk`,
//! `@gen(...)`, `@note`) and table-level `pk`/`unique`/`index`/`fk`/`check`.

use crate::ir::{
    CanonicalType, CheckConstraint, Column, EnumType, FloatPrecision, ForeignKey, Function,
    GeneratedColumn, Index, IntSize, PrimaryKey, ReferentialAction, Schema, Table, Trigger,
    TriggerEvent, TriggerForEach, TriggerTiming,
};

/// Parse a Tabula DSL document into a [`Schema`].
pub fn parse(input: &str) -> Result<Schema, String> {
    let tokens = tokenize(input)?;
    let enum_names = prescan_enum_names(&tokens);
    let mut p = Parser {
        toks: tokens,
        pos: 0,
        enum_names,
    };
    p.parse_document()
}

// ─── Tokenizer ──────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    /// Bareword identifier or keyword.
    Word(String),
    /// Backtick-quoted identifier `` `foo bar` `` (or an expression in a value).
    Tick(String),
    /// String literal: `'...'` or `"..."`.
    Str(String),
    /// Numeric literal.
    Num(String),
    /// Structural symbol: `{ } ( ) , . > < - @ = ? :`.
    Sym(char),
}

fn tokenize(input: &str) -> Result<Vec<Tok>, String> {
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    let n = chars.len();
    let mut out: Vec<Tok> = Vec::new();

    while i < n {
        let c = chars[i];

        if c.is_whitespace() {
            i += 1;
            continue;
        }
        // Comments: `#` line, `//` line, `/* ... */` block.
        if c == '#' || (c == '/' && i + 1 < n && chars[i + 1] == '/') {
            while i < n && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if c == '/' && i + 1 < n && chars[i + 1] == '*' {
            i += 2;
            while i + 1 < n && !(chars[i] == '*' && chars[i + 1] == '/') {
                i += 1;
            }
            i += 2;
            continue;
        }

        // String literals: '...' or "..."
        if c == '\'' || c == '"' {
            let quote = c;
            i += 1;
            let mut s = String::new();
            while i < n && chars[i] != quote {
                if chars[i] == '\\' && i + 1 < n {
                    i += 1;
                }
                s.push(chars[i]);
                i += 1;
            }
            i += 1;
            out.push(Tok::Str(s));
            continue;
        }

        // Backtick identifier / expression.
        if c == '`' {
            i += 1;
            let mut s = String::new();
            while i < n && chars[i] != '`' {
                if chars[i] == '\\' && i + 1 < n {
                    i += 1;
                }
                s.push(chars[i]);
                i += 1;
            }
            i += 1;
            out.push(Tok::Tick(s));
            continue;
        }

        if c.is_ascii_digit() {
            let mut s = String::new();
            while i < n && (chars[i].is_ascii_digit() || chars[i] == '.') {
                s.push(chars[i]);
                i += 1;
            }
            out.push(Tok::Num(s));
            continue;
        }

        if c.is_ascii_alphabetic() || c == '_' {
            let mut s = String::new();
            while i < n && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                s.push(chars[i]);
                i += 1;
            }
            out.push(Tok::Word(s));
            continue;
        }

        if matches!(
            c,
            '{' | '}' | '(' | ')' | ',' | '.' | '>' | '<' | '-' | '@' | '=' | '?' | ':' | '~'
        ) {
            out.push(Tok::Sym(c));
            i += 1;
            continue;
        }

        return Err(format!("Tabula: unexpected character '{c}'"));
    }

    Ok(out)
}

fn prescan_enum_names(toks: &[Tok]) -> Vec<String> {
    let mut names = Vec::new();
    for (i, t) in toks.iter().enumerate() {
        if let Tok::Word(w) = t {
            if w.eq_ignore_ascii_case("enum") {
                if let Some(name) = toks.get(i + 1).and_then(ident_value) {
                    names.push(name);
                }
            }
        }
    }
    names
}

fn ident_value(t: &Tok) -> Option<String> {
    match t {
        Tok::Word(s) | Tok::Tick(s) => Some(s.clone()),
        _ => None,
    }
}

// ─── Parser ─────────────────────────────────────────────────────────────────

struct Parser {
    toks: Vec<Tok>,
    pos: usize,
    enum_names: Vec<String>,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }

    fn peek2(&self) -> Option<&Tok> {
        self.toks.get(self.pos + 1)
    }

    fn next(&mut self) -> Option<Tok> {
        let t = self.toks.get(self.pos).cloned();
        if t.is_some() {
            self.pos += 1;
        }
        t
    }

    fn at_sym(&self, c: char) -> bool {
        matches!(self.peek(), Some(Tok::Sym(s)) if *s == c)
    }

    fn eat_sym(&mut self, c: char) -> bool {
        if self.at_sym(c) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn expect_sym(&mut self, c: char) -> Result<(), String> {
        if self.eat_sym(c) {
            Ok(())
        } else {
            Err(format!("Tabula: expected '{c}', found {:?}", self.peek()))
        }
    }

    fn parse_ident(&mut self) -> Result<String, String> {
        match self.next() {
            Some(Tok::Word(s)) | Some(Tok::Tick(s)) => Ok(s),
            other => Err(format!("Tabula: expected identifier, found {other:?}")),
        }
    }

    fn word_is(&self, kw: &str) -> bool {
        matches!(self.peek(), Some(Tok::Word(w)) if w.eq_ignore_ascii_case(kw))
    }

    fn parse_document(&mut self) -> Result<Schema, String> {
        let mut schema = Schema::default();
        while let Some(tok) = self.peek().cloned() {
            match tok {
                Tok::Word(w) if w.eq_ignore_ascii_case("schema") => {
                    self.parse_schema(&mut schema)?
                }
                Tok::Word(w) if w.eq_ignore_ascii_case("enum") => {
                    self.parse_enum(&mut schema, None)?
                }
                Tok::Word(w) if w.eq_ignore_ascii_case("table") => {
                    self.parse_table(&mut schema, None)?
                }
                Tok::Word(w) if w.eq_ignore_ascii_case("functions") => {
                    self.parse_functions_block(&mut schema)?
                }
                Tok::Word(w) if w.eq_ignore_ascii_case("triggers") => {
                    self.parse_triggers_block(&mut schema)?
                }
                other => return Err(format!("Tabula: unexpected top-level token {other:?}")),
            }
        }
        Ok(schema)
    }

    fn parse_schema(&mut self, schema: &mut Schema) -> Result<(), String> {
        self.pos += 1; // 'schema'
        let name = self.parse_ident()?;
        if self.eat_sym('{') {
            // Namespaced block: tables/enums inside take this schema name.
            while !self.at_sym('}') {
                if self.peek().is_none() {
                    return Err("Tabula: unterminated schema block".into());
                }
                if self.word_is("enum") {
                    self.parse_enum(schema, Some(name.clone()))?;
                } else if self.word_is("table") {
                    self.parse_table(schema, Some(name.clone()))?;
                } else {
                    return Err(format!(
                        "Tabula: unexpected token in schema block {:?}",
                        self.peek()
                    ));
                }
            }
            self.expect_sym('}')?;
        } else {
            // Top-level project name.
            schema.name = name;
        }
        Ok(())
    }

    fn parse_enum(&mut self, schema: &mut Schema, ns: Option<String>) -> Result<(), String> {
        self.pos += 1; // 'enum'
        let (schema_name, name) = self.parse_qualified(ns)?;
        self.expect_sym('{')?;
        let mut values = Vec::new();
        while !self.at_sym('}') {
            match self.next() {
                Some(Tok::Word(s)) | Some(Tok::Tick(s)) | Some(Tok::Str(s)) => values.push(s),
                Some(Tok::Sym(',')) => {}
                other => return Err(format!("Tabula: invalid enum value {other:?}")),
            }
        }
        self.expect_sym('}')?;
        schema.enums.push(EnumType {
            name,
            schema: schema_name,
            values,
        });
        Ok(())
    }

    fn parse_qualified(&mut self, ns: Option<String>) -> Result<(Option<String>, String), String> {
        let first = self.parse_ident()?;
        if self.at_sym('.') && matches!(self.peek2(), Some(Tok::Word(_)) | Some(Tok::Tick(_))) {
            self.pos += 1;
            let second = self.parse_ident()?;
            return Ok((Some(first), second));
        }
        Ok((ns, first))
    }

    fn parse_table(&mut self, schema: &mut Schema, ns: Option<String>) -> Result<(), String> {
        self.pos += 1; // 'table'
        let (schema_name, name) = self.parse_qualified(ns)?;
        self.expect_sym('{')?;

        let mut table = Table {
            name: name.clone(),
            schema: schema_name,
            columns: Vec::new(),
            primary_key: None,
            indexes: Vec::new(),
            foreign_keys: Vec::new(),
            checks: Vec::new(),
            comment: None,
        };
        let mut pk_cols: Vec<String> = Vec::new();

        while !self.at_sym('}') {
            if self.peek().is_none() {
                return Err("Tabula: unterminated table block".into());
            }
            // Table-level annotation: `@note "..."`
            if self.at_sym('@') {
                self.pos += 1;
                let kw = self.parse_ident()?.to_lowercase();
                match kw.as_str() {
                    "note" => table.comment = Some(self.parse_string_value()?),
                    other => return Err(format!("Tabula: unexpected table annotation @{other}")),
                }
                continue;
            }
            // Constraints: keyword + '(' (or string for check).
            if self.is_constraint_start() {
                self.parse_constraint(&mut table)?;
                continue;
            }
            // Otherwise a column.
            self.parse_column(&mut table, &mut pk_cols)?;
        }
        self.expect_sym('}')?;

        if table.primary_key.is_none() && !pk_cols.is_empty() {
            table.primary_key = Some(PrimaryKey {
                columns: pk_cols,
                name: None,
            });
        }
        schema.tables.push(table);
        Ok(())
    }

    fn is_constraint_start(&self) -> bool {
        let kw = match self.peek() {
            Some(Tok::Word(w)) => w.to_lowercase(),
            _ => return false,
        };
        let next_is_paren = matches!(self.peek2(), Some(Tok::Sym('(')));
        let next_is_str = matches!(self.peek2(), Some(Tok::Str(_)));
        match kw.as_str() {
            "pk" | "unique" | "index" | "fk" => next_is_paren,
            "check" => next_is_str,
            _ => false,
        }
    }

    fn parse_constraint(&mut self, table: &mut Table) -> Result<(), String> {
        let kw = self.parse_ident()?.to_lowercase();
        match kw.as_str() {
            "pk" => {
                let cols = self.parse_paren_idents()?;
                table.primary_key = Some(PrimaryKey {
                    columns: cols,
                    name: None,
                });
            }
            "unique" => {
                let cols = self.parse_paren_idents()?;
                table.indexes.push(Index {
                    name: None,
                    columns: cols,
                    unique: true,
                    partial_predicate: None,
                });
            }
            "index" => {
                let cols = self.parse_paren_idents()?;
                let predicate = if self.word_is("where") {
                    self.pos += 1;
                    Some(self.parse_string_value()?)
                } else {
                    None
                };
                table.indexes.push(Index {
                    name: None,
                    columns: cols,
                    unique: false,
                    partial_predicate: predicate,
                });
            }
            "fk" => {
                let cols = self.parse_paren_idents()?;
                // `->` = enforced FK constraint; `~>` = soft reference.
                if !self.at_fk_arrow() {
                    return Err(format!(
                        "Tabula: expected '->' or '~>', found {:?}",
                        self.peek()
                    ));
                }
                let arrow_enforced = self.at_sym('-');
                self.pos += 2;
                let (rs, rt, rc) = self.parse_endpoint()?;
                let (on_delete, on_update, soft) = self.parse_ref_actions()?;
                table.foreign_keys.push(ForeignKey {
                    name: None,
                    columns: cols,
                    ref_table: rt,
                    ref_schema: rs,
                    ref_columns: rc,
                    on_delete,
                    on_update,
                    enforced: arrow_enforced && !soft,
                });
            }
            "check" => {
                let expr = self.parse_string_value()?;
                table.checks.push(CheckConstraint {
                    name: None,
                    expression: expr,
                });
            }
            other => return Err(format!("Tabula: unknown constraint '{other}'")),
        }
        Ok(())
    }

    /// `triggers { <entry>* }` — each entry: `NAME @on TABLE
    /// @(before|after|insteadof) EVENTS [@row|@statement] [@when STRING]
    /// (@func NAME | @do STRING)`.
    fn parse_triggers_block(&mut self, schema: &mut Schema) -> Result<(), String> {
        self.pos += 1; // 'triggers'
        self.expect_sym('{')?;
        while !self.at_sym('}') {
            if self.peek().is_none() {
                return Err("Tabula: unterminated triggers block".into());
            }
            let trig = self.parse_trigger_entry()?;
            schema.triggers.push(trig);
        }
        self.expect_sym('}')?;
        Ok(())
    }

    fn parse_trigger_entry(&mut self) -> Result<Trigger, String> {
        let name = self.parse_ident()?;
        let mut table: Option<String> = None;
        let mut timing: Option<TriggerTiming> = None;
        let mut events: Vec<TriggerEvent> = Vec::new();
        let mut for_each = TriggerForEach::Row;
        let mut when: Option<String> = None;
        let mut action: Option<String> = None;

        while self.at_sym('@') {
            self.pos += 1;
            let flag = self.parse_ident()?.to_lowercase();
            match flag.as_str() {
                "on" => table = Some(self.parse_ident()?),
                "before" => {
                    timing = Some(TriggerTiming::Before);
                    events = self.parse_trigger_events()?;
                }
                "after" => {
                    timing = Some(TriggerTiming::After);
                    events = self.parse_trigger_events()?;
                }
                "insteadof" => {
                    timing = Some(TriggerTiming::InsteadOf);
                    events = self.parse_trigger_events()?;
                }
                "row" => for_each = TriggerForEach::Row,
                "statement" => for_each = TriggerForEach::Statement,
                "when" => when = Some(self.parse_string_value()?),
                "func" => {
                    let f = self.parse_ident()?;
                    action = Some(format!("EXECUTE FUNCTION {f}()"));
                }
                "do" => action = Some(self.parse_string_value()?),
                other => return Err(format!("Tabula: unknown trigger flag @{other}")),
            }
        }

        let table = table.ok_or("Tabula: trigger needs @on TABLE")?;
        let timing = timing.ok_or("Tabula: trigger needs @before / @after / @insteadof")?;
        let action = action.ok_or("Tabula: trigger needs @func NAME or @do \"...\"")?;

        Ok(Trigger {
            name,
            table,
            timing,
            events,
            for_each,
            when,
            action,
        })
    }

    /// `functions { <entry>* }` — each entry: `NAME [@params STRING]
    /// [@returns TYPE] [@lang LANG] @do STRING`.
    fn parse_functions_block(&mut self, schema: &mut Schema) -> Result<(), String> {
        self.pos += 1; // 'functions'
        self.expect_sym('{')?;
        while !self.at_sym('}') {
            if self.peek().is_none() {
                return Err("Tabula: unterminated functions block".into());
            }
            let func = self.parse_function_entry()?;
            schema.functions.push(func);
        }
        self.expect_sym('}')?;
        Ok(())
    }

    fn parse_function_entry(&mut self) -> Result<Function, String> {
        let name = self.parse_ident()?;
        let mut params: Option<String> = None;
        let mut returns: Option<String> = None;
        let mut language: Option<String> = None;
        let mut body: Option<String> = None;

        while self.at_sym('@') {
            self.pos += 1;
            let flag = self.parse_ident()?.to_lowercase();
            match flag.as_str() {
                "params" => params = Some(self.parse_string_value()?),
                "returns" => returns = Some(self.parse_ident()?),
                "lang" => language = Some(self.parse_ident()?),
                "do" => body = Some(self.parse_string_value()?),
                other => return Err(format!("Tabula: unknown function flag @{other}")),
            }
        }

        let body = body.ok_or("Tabula: function needs @do \"...\"")?;
        Ok(Function {
            name,
            params,
            returns,
            language,
            body,
        })
    }

    /// Bareword events after the timing flag: `insert`, `delete`, `truncate`,
    /// `update`, `update(col, …)`, separated by `,` or `or`.
    fn parse_trigger_events(&mut self) -> Result<Vec<TriggerEvent>, String> {
        let mut events: Vec<TriggerEvent> = Vec::new();
        loop {
            let ev = self.parse_ident()?.to_lowercase();
            match ev.as_str() {
                "insert" => events.push(TriggerEvent::Insert),
                "delete" => events.push(TriggerEvent::Delete),
                "truncate" => events.push(TriggerEvent::Truncate),
                "update" => {
                    let columns = if self.at_sym('(') {
                        self.parse_paren_idents()?
                    } else {
                        Vec::new()
                    };
                    events.push(TriggerEvent::Update { columns });
                }
                other => return Err(format!("Tabula: unknown trigger event '{other}'")),
            }
            if self.eat_sym(',') || self.consume_word("or") {
                continue;
            }
            break;
        }
        Ok(events)
    }

    fn parse_column(&mut self, table: &mut Table, pk_cols: &mut Vec<String>) -> Result<(), String> {
        let name = self.parse_ident()?;
        let type_name = self.parse_ident()?;
        let args = if self.at_sym('(') {
            self.parse_paren_args()?
        } else {
            Vec::new()
        };
        let nullable = self.eat_sym('?');
        let (canonical_type, native_type) = type_to_canonical(&type_name, &args, &self.enum_names);

        let mut col = Column {
            name: name.clone(),
            canonical_type,
            native_type,
            nullable,
            default: None,
            is_auto_increment: false,
            generated: None,
            comment: None,
        };

        // Flags: @flag, = default, -> fk
        let mut fk: Option<ForeignKey> = None;
        loop {
            if self.at_sym('@') {
                self.pos += 1;
                self.parse_flag(&mut col, pk_cols, table, &mut fk)?;
            } else if self.eat_sym('=') {
                col.default = Some(self.parse_default_value()?);
            } else if self.at_fk_arrow() {
                // `-> t.c` = enforced FK constraint; `~> t.c` = soft reference.
                let enforced = self.at_sym('-');
                self.pos += 2;
                let (rs, rt, rc) = self.parse_endpoint()?;
                fk = Some(ForeignKey {
                    name: None,
                    columns: vec![name.clone()],
                    ref_table: rt,
                    ref_schema: rs,
                    ref_columns: rc,
                    on_delete: None,
                    on_update: None,
                    enforced,
                });
            } else {
                break;
            }
        }

        if let Some(fk) = fk {
            table.foreign_keys.push(fk);
        }
        table.columns.push(col);
        Ok(())
    }

    fn parse_flag(
        &mut self,
        col: &mut Column,
        pk_cols: &mut Vec<String>,
        table: &mut Table,
        fk: &mut Option<ForeignKey>,
    ) -> Result<(), String> {
        let kw = self.parse_ident()?.to_lowercase();
        match kw.as_str() {
            "pk" => {
                if !pk_cols.contains(&col.name) {
                    pk_cols.push(col.name.clone());
                }
            }
            "auto" => col.is_auto_increment = true,
            "unique" => table.indexes.push(Index {
                name: None,
                columns: vec![col.name.clone()],
                unique: true,
                partial_predicate: None,
            }),
            "note" => col.comment = Some(self.parse_string_value()?),
            "gen" => {
                let expr = self.parse_paren_string()?;
                let stored = !self.consume_word("virtual");
                col.generated = Some(GeneratedColumn {
                    expression: expr,
                    stored,
                });
            }
            "cascade" => set_on_delete(fk, ReferentialAction::Cascade),
            "soft" => {
                // `@soft` demotes the FK to a logical reference (no DB constraint).
                if let Some(f) = fk.as_mut() {
                    f.enforced = false;
                }
            }
            "on_delete" => {
                let a = self.parse_paren_action()?;
                set_on_delete(fk, a);
            }
            "on_update" => {
                let a = self.parse_paren_action()?;
                if let Some(f) = fk.as_mut() {
                    f.on_update = Some(a);
                }
            }
            other => return Err(format!("Tabula: unknown flag @{other}")),
        }
        Ok(())
    }

    fn parse_endpoint(&mut self) -> Result<(Option<String>, String, Vec<String>), String> {
        let mut parts: Vec<String> = vec![self.parse_ident()?];
        let mut columns: Vec<String> = Vec::new();
        while self.eat_sym('.') {
            if self.at_sym('(') {
                columns = self.parse_paren_idents()?;
                break;
            }
            parts.push(self.parse_ident()?);
        }
        if columns.is_empty() {
            let col = parts.pop().ok_or("Tabula: malformed reference endpoint")?;
            columns.push(col);
        }
        let table = parts.pop().ok_or("Tabula: reference missing table")?;
        let schema = parts.pop();
        Ok((schema, table, columns))
    }

    /// Parse trailing `@`-flags on a table-level fk. Returns
    /// `(on_delete, on_update, soft)` where `soft` is set by `@soft`.
    #[allow(clippy::type_complexity)]
    fn parse_ref_actions(
        &mut self,
    ) -> Result<(Option<ReferentialAction>, Option<ReferentialAction>, bool), String> {
        let mut on_delete = None;
        let mut on_update = None;
        let mut soft = false;
        while self.at_sym('@') {
            self.pos += 1;
            let kw = self.parse_ident()?.to_lowercase();
            match kw.as_str() {
                "cascade" => on_delete = Some(ReferentialAction::Cascade),
                "soft" => soft = true,
                "on_delete" => on_delete = Some(self.parse_paren_action()?),
                "on_update" => on_update = Some(self.parse_paren_action()?),
                other => return Err(format!("Tabula: unknown fk action @{other}")),
            }
        }
        Ok((on_delete, on_update, soft))
    }

    /// True when the next two tokens form a relationship arrow: `->` or `~>`.
    fn at_fk_arrow(&self) -> bool {
        (self.at_sym('-') || self.at_sym('~')) && matches!(self.peek2(), Some(Tok::Sym('>')))
    }

    fn parse_paren_action(&mut self) -> Result<ReferentialAction, String> {
        self.expect_sym('(')?;
        let w = self.parse_ident()?.to_lowercase();
        self.expect_sym(')')?;
        match w.as_str() {
            "cascade" => Ok(ReferentialAction::Cascade),
            "set_null" => Ok(ReferentialAction::SetNull),
            "set_default" => Ok(ReferentialAction::SetDefault),
            "restrict" => Ok(ReferentialAction::Restrict),
            "no_action" => Ok(ReferentialAction::NoAction),
            other => Err(format!("Tabula: unknown referential action '{other}'")),
        }
    }

    fn parse_default_value(&mut self) -> Result<String, String> {
        let neg = self.eat_sym('-');
        match self.next() {
            Some(Tok::Str(s)) => Ok(format!("'{}'", s.replace('\'', "''"))),
            Some(Tok::Num(s)) => Ok(if neg { format!("-{s}") } else { s }),
            Some(Tok::Tick(s)) => Ok(s),
            Some(Tok::Word(w)) => Ok(w),
            other => Err(format!("Tabula: invalid default value {other:?}")),
        }
    }

    fn parse_string_value(&mut self) -> Result<String, String> {
        match self.next() {
            Some(Tok::Str(s)) | Some(Tok::Word(s)) | Some(Tok::Tick(s)) => Ok(s),
            other => Err(format!("Tabula: expected string, found {other:?}")),
        }
    }

    fn parse_paren_string(&mut self) -> Result<String, String> {
        self.expect_sym('(')?;
        let s = self.parse_string_value()?;
        self.expect_sym(')')?;
        Ok(s)
    }

    fn parse_paren_idents(&mut self) -> Result<Vec<String>, String> {
        self.expect_sym('(')?;
        let mut idents = Vec::new();
        while !self.at_sym(')') {
            match self.next() {
                Some(Tok::Word(s)) | Some(Tok::Tick(s)) => idents.push(s),
                Some(Tok::Sym(',')) => {}
                other => return Err(format!("Tabula: invalid identifier list {other:?}")),
            }
        }
        self.expect_sym(')')?;
        Ok(idents)
    }

    fn parse_paren_args(&mut self) -> Result<Vec<String>, String> {
        self.expect_sym('(')?;
        let mut args = Vec::new();
        while !self.at_sym(')') {
            match self.next() {
                Some(Tok::Num(s)) | Some(Tok::Word(s)) | Some(Tok::Tick(s)) => args.push(s),
                Some(Tok::Sym(',')) => {}
                other => return Err(format!("Tabula: invalid type argument {other:?}")),
            }
        }
        self.expect_sym(')')?;
        Ok(args)
    }

    fn consume_word(&mut self, kw: &str) -> bool {
        if self.word_is(kw) {
            self.pos += 1;
            true
        } else {
            false
        }
    }
}

fn set_on_delete(fk: &mut Option<ForeignKey>, action: ReferentialAction) {
    if let Some(f) = fk.as_mut() {
        f.on_delete = Some(action);
    }
}

// ─── Type mapping ─────────────────────────────────────────────────────────────

fn type_to_canonical(
    name: &str,
    args: &[String],
    enum_names: &[String],
) -> (CanonicalType, String) {
    let native = if args.is_empty() {
        name.to_string()
    } else {
        format!("{}({})", name, args.join(","))
    };
    let lower = name.to_lowercase();
    let ct = match lower.as_str() {
        "int" | "integer" | "int4" | "serial" => CanonicalType::Int {
            size: IntSize::Regular,
            signed: true,
        },
        "smallint" | "int2" | "tinyint" => CanonicalType::Int {
            size: IntSize::Small,
            signed: true,
        },
        "bigint" | "int8" => CanonicalType::Int {
            size: IntSize::Big,
            signed: true,
        },
        "bool" | "boolean" => CanonicalType::Bool,
        "float" | "float4" | "real" => CanonicalType::Float {
            precision: FloatPrecision::Single,
        },
        "double" | "float8" => CanonicalType::Float {
            precision: FloatPrecision::Double,
        },
        "decimal" | "numeric" => {
            let p = args.first().and_then(|a| a.parse().ok()).unwrap_or(0);
            let s = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(0);
            CanonicalType::Decimal {
                precision: p,
                scale: s,
            }
        }
        "varchar" | "char" | "nvarchar" => {
            let max = args
                .first()
                .and_then(|a| a.parse::<u32>().ok())
                .or(Some(u32::MAX));
            CanonicalType::Text { max }
        }
        "text" | "string" | "clob" => CanonicalType::Text { max: None },
        "timestamp" | "datetime" => CanonicalType::DateTime {
            with_tz: false,
            precision: 6,
        },
        "timestamptz" => CanonicalType::DateTime {
            with_tz: true,
            precision: 6,
        },
        "date" => CanonicalType::Date,
        "time" => CanonicalType::Time {
            with_tz: false,
            precision: 6,
        },
        "timetz" => CanonicalType::Time {
            with_tz: true,
            precision: 6,
        },
        "json" | "jsonb" => CanonicalType::Json,
        "uuid" => CanonicalType::Uuid,
        "bytes" | "blob" | "binary" | "bytea" => CanonicalType::Binary { max: None },
        other => {
            if enum_names.iter().any(|e| e.eq_ignore_ascii_case(other)) {
                CanonicalType::Enum {
                    name: name.to_string(),
                }
            } else {
                CanonicalType::Custom {
                    raw: native.clone(),
                }
            }
        }
    };
    (ct, native)
}

// ─── Tests ─────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_columns_and_flags() {
        let src = "table users {\n  id bigint @pk @auto\n  email varchar(255) @unique\n  bio text?\n  role text = 'viewer'\n}";
        let s = parse(src).expect("parse");
        let t = &s.tables[0];
        assert_eq!(t.columns.len(), 4);
        assert!(t.columns[0].is_auto_increment);
        assert!(!t.columns[0].nullable); // NOT NULL by default
        assert!(t.columns[2].nullable); // bio text?
        assert_eq!(t.primary_key.as_ref().unwrap().columns, vec!["id"]);
        assert_eq!(t.indexes.len(), 1);
        assert!(t.indexes[0].unique);
        assert_eq!(t.columns[3].default.as_deref(), Some("'viewer'"));
    }

    #[test]
    fn parses_inline_and_composite_fk() {
        let src = "table users { id int @pk }\ntable posts {\n  id int @pk\n  author_id int -> users.id @cascade\n}\ntable t {\n  a int\n  b int\n  pk (a, b)\n  fk (a, b) -> users.(id, id) @on_delete(restrict)\n}";
        let s = parse(src).expect("parse");
        let posts = s.tables.iter().find(|t| t.name == "posts").unwrap();
        assert_eq!(posts.foreign_keys.len(), 1);
        assert!(matches!(
            posts.foreign_keys[0].on_delete,
            Some(ReferentialAction::Cascade)
        ));
        let t = s.tables.iter().find(|t| t.name == "t").unwrap();
        assert_eq!(t.primary_key.as_ref().unwrap().columns, vec!["a", "b"]);
        assert_eq!(t.foreign_keys[0].columns, vec!["a", "b"]);
        assert!(matches!(
            t.foreign_keys[0].on_delete,
            Some(ReferentialAction::Restrict)
        ));
    }

    #[test]
    fn parses_enum_and_schema() {
        let src = "schema shop\nenum role { admin, member }\ntable u { id int @pk\n r role }";
        let s = parse(src).expect("parse");
        assert_eq!(s.name, "shop");
        assert_eq!(s.enums.len(), 1);
        assert!(matches!(
            s.tables[0].columns[1].canonical_type,
            CanonicalType::Enum { .. }
        ));
    }

    #[test]
    fn parses_index_and_check() {
        let src = "table t {\n  a int\n  b int\n  index (a)\n  index (b) where \"b > 0\"\n  check \"a <> b\"\n}";
        let s = parse(src).expect("parse");
        let t = &s.tables[0];
        assert_eq!(t.indexes.len(), 2);
        assert_eq!(t.indexes[1].partial_predicate.as_deref(), Some("b > 0"));
        assert_eq!(t.checks.len(), 1);
    }

    #[test]
    fn soft_references_via_tilde_and_at_soft() {
        let src = "table users { id int @pk }
table posts {
  id        int @pk
  author_id int ~> users.id
  editor_id int -> users.id @soft
  owner_id  int -> users.id
  a int
  b int
  fk (a) ~> users.id
  fk (b) -> users.id @soft
}";
        let s = parse(src).expect("parse");
        let posts = s.tables.iter().find(|t| t.name == "posts").unwrap();
        let by_col = |c: &str| {
            posts
                .foreign_keys
                .iter()
                .find(|fk| fk.columns == vec![c.to_string()])
                .unwrap_or_else(|| panic!("no fk for {c}"))
        };
        assert!(!by_col("author_id").enforced, "~> is soft");
        assert!(!by_col("editor_id").enforced, "-> @soft is soft");
        assert!(by_col("owner_id").enforced, "-> is enforced");
        assert!(!by_col("a").enforced, "table-level ~> is soft");
        assert!(!by_col("b").enforced, "table-level -> @soft is soft");
    }

    #[test]
    fn soft_reference_omits_sql_fk_but_keeps_relation() {
        let src =
            "table users { id int @pk }\ntable posts { id int @pk\n author_id int ~> users.id }";
        let s = parse(src).expect("parse");

        let pg = crate::emitters::dispatch(&s, "postgres").expect("pg");
        assert!(
            !pg.contains("FOREIGN KEY"),
            "soft reference must not emit a FK constraint:\n{pg}"
        );

        let tbl = crate::emitters::dispatch(&s, "tabula").expect("tabula");
        assert!(
            tbl.contains("~> users.id"),
            "tabula re-emits the soft arrow:\n{tbl}"
        );

        let prisma = crate::emitters::dispatch(&s, "prisma").expect("prisma");
        assert!(
            prisma.contains("@relation"),
            "soft ref is still a relation:\n{prisma}"
        );
    }

    #[test]
    fn parses_and_emits_functions_and_triggers() {
        let src = "table users {
  id         bigint @pk @auto
  updated_at timestamptz
}

functions {
  set_updated_at @returns trigger @lang plpgsql @do \"BEGIN NEW.updated_at = now(); RETURN NEW; END\"
}

triggers {
  set_updated @on users @before update(updated_at), insert @when \"NEW.id > 0\" @func set_updated_at
  audit @on users @after delete @statement @do \"INSERT INTO log VALUES (1)\"
}";
        let s = parse(src).expect("parse");

        assert_eq!(s.functions.len(), 1);
        let f = &s.functions[0];
        assert_eq!(f.name, "set_updated_at");
        assert_eq!(f.returns.as_deref(), Some("trigger"));
        assert_eq!(f.language.as_deref(), Some("plpgsql"));
        assert!(f.body.contains("RETURN NEW"));

        assert_eq!(s.triggers.len(), 2);
        let tr = s.triggers.iter().find(|t| t.name == "set_updated").unwrap();
        assert_eq!(tr.table, "users");
        assert!(matches!(tr.timing, TriggerTiming::Before));
        assert_eq!(tr.events.len(), 2);
        assert!(
            matches!(&tr.events[0], TriggerEvent::Update { columns } if columns == &["updated_at"])
        );
        assert_eq!(tr.when.as_deref(), Some("NEW.id > 0"));
        assert_eq!(tr.action, "EXECUTE FUNCTION set_updated_at()"); // @func shorthand
        let audit = s.triggers.iter().find(|t| t.name == "audit").unwrap();
        assert!(matches!(audit.for_each, TriggerForEach::Statement));
        assert_eq!(audit.action, "INSERT INTO log VALUES (1)");

        // SQL emit: function before trigger; trigger references the table.
        let pg = crate::emitters::dispatch(&s, "postgres").expect("pg");
        assert!(
            pg.contains("CREATE FUNCTION set_updated_at() RETURNS trigger LANGUAGE plpgsql AS $$")
        );
        assert!(pg
            .contains("CREATE TRIGGER set_updated BEFORE UPDATE OF updated_at OR INSERT ON users"));
        assert!(pg.find("CREATE FUNCTION").unwrap() < pg.find("CREATE TRIGGER").unwrap());

        // Round-trips through the Tabula emitter as `functions { }` / `triggers { }`.
        let tbl = crate::emitters::dispatch(&s, "tabula").expect("tabula");
        assert!(tbl.contains("functions {"), "got:\n{tbl}");
        assert!(tbl.contains("triggers {"), "got:\n{tbl}");
        assert!(tbl.contains("set_updated @on users @before"), "got:\n{tbl}");
        assert!(tbl.contains("@func set_updated_at"), "got:\n{tbl}");
        let s2 = parse(&tbl).expect("reparse");
        assert_eq!(s2.functions.len(), 1);
        assert_eq!(s2.triggers.len(), 2);
    }

    /// The web app accepts a relationship candidate into Tabula source by
    /// adding `fk (col) ~> table.key` as the last line of the table's block
    /// (`apps/web/src/lib/tabula-insert.ts`). Each shape it can produce must
    /// parse as an unenforced reference.
    #[test]
    fn the_lines_the_web_app_inserts_parse_as_soft_references() {
        let shapes = [
            // Appended as the last line of an ordinary block.
            "table customers {\n  id int @pk\n}\ntable orders {\n  id int @pk\n  customer_id int\n  fk (customer_id) ~> customers.id\n}",
            // A one-line block, opened up.
            "table customers { id int @pk }\ntable orders { id int @pk customer_id int\n  fk (customer_id) ~> customers.id\n}",
            // Backticked names.
            "table `My Customers` {\n  id int @pk\n}\ntable orders {\n  id int @pk\n  `cust id` int\n  fk (`cust id`) ~> `My Customers`.id\n}",
        ];
        for src in shapes {
            let schema = parse(src).unwrap_or_else(|e| panic!("{e}\n{src}"));
            let orders = schema.tables.iter().find(|t| t.name == "orders").unwrap();
            assert_eq!(orders.foreign_keys.len(), 1, "{src}");
            assert!(!orders.foreign_keys[0].enforced, "{src}");
        }
    }
}
