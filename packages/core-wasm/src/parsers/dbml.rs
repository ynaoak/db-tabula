//! DBML parser: [DBML](https://dbml.dbdiagram.io/docs) text → Schema IR.
//!
//! Hand-written tokenizer + recursive-descent parser. DBML's grammar is small
//! enough that a parser generator would add more dependency weight (and wasm
//! size) than it saves. Supports `Project`, `Table` (columns, inline settings,
//! `indexes { ... }`, `Note`), `Enum`, inline column `ref`, and top-level
//! `Ref:` declarations (short and block form, composite endpoints, referential
//! actions). `TableGroup` blocks are skipped.

use crate::ir::{
    CanonicalType, Column, EnumType, FloatPrecision, ForeignKey, Index, IntSize, PrimaryKey,
    ReferentialAction, Schema, SubjectArea, Table,
};

/// Parse a DBML document into a [`Schema`].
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
    /// Double-quoted identifier `"foo bar"`.
    Quoted(String),
    /// String literal: `'...'`, `'''...'''`, or backtick expression.
    Str(String),
    /// A numeric literal.
    Num(String),
    /// A single structural symbol: `{} [] () , : . > < -`.
    Sym(char),
}

fn tokenize(input: &str) -> Result<Vec<Tok>, String> {
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    let n = chars.len();
    let mut out: Vec<Tok> = Vec::new();

    while i < n {
        let c = chars[i];

        // Whitespace
        if c.is_whitespace() {
            i += 1;
            continue;
        }

        // Comments: // line, /* block */
        if c == '/' && i + 1 < n && chars[i + 1] == '/' {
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

        // Triple-quoted string '''...'''
        if c == '\'' && i + 2 < n && chars[i + 1] == '\'' && chars[i + 2] == '\'' {
            i += 3;
            let mut s = String::new();
            while i + 2 < n && !(chars[i] == '\'' && chars[i + 1] == '\'' && chars[i + 2] == '\'') {
                s.push(chars[i]);
                i += 1;
            }
            i += 3;
            out.push(Tok::Str(s.trim().to_string()));
            continue;
        }

        // Single-quoted string
        if c == '\'' {
            i += 1;
            let mut s = String::new();
            while i < n && chars[i] != '\'' {
                if chars[i] == '\\' && i + 1 < n {
                    i += 1;
                    s.push(chars[i]);
                } else {
                    s.push(chars[i]);
                }
                i += 1;
            }
            i += 1;
            out.push(Tok::Str(s));
            continue;
        }

        // Backtick expression
        if c == '`' {
            i += 1;
            let mut s = String::new();
            while i < n && chars[i] != '`' {
                s.push(chars[i]);
                i += 1;
            }
            i += 1;
            out.push(Tok::Str(s));
            continue;
        }

        // Double-quoted identifier
        if c == '"' {
            i += 1;
            let mut s = String::new();
            while i < n && chars[i] != '"' {
                if chars[i] == '\\' && i + 1 < n {
                    i += 1;
                    s.push(chars[i]);
                } else {
                    s.push(chars[i]);
                }
                i += 1;
            }
            i += 1;
            out.push(Tok::Quoted(s));
            continue;
        }

        // Number (leading digit). A leading '-' is handled by the value parser.
        if c.is_ascii_digit() {
            let mut s = String::new();
            while i < n && (chars[i].is_ascii_digit() || chars[i] == '.') {
                s.push(chars[i]);
                i += 1;
            }
            out.push(Tok::Num(s));
            continue;
        }

        // Bareword
        if c.is_ascii_alphabetic() || c == '_' {
            let mut s = String::new();
            while i < n && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                s.push(chars[i]);
                i += 1;
            }
            out.push(Tok::Word(s));
            continue;
        }

        // Structural symbols. `#` appears in settings colours (`[color: #1d4ed8]`)
        // which are skipped wholesale, so it only needs to lex as a symbol.
        if matches!(
            c,
            '{' | '}' | '[' | ']' | '(' | ')' | ',' | ':' | '.' | '>' | '<' | '-' | '#'
        ) {
            out.push(Tok::Sym(c));
            i += 1;
            continue;
        }

        return Err(format!("DBML: unexpected character '{c}'"));
    }

    Ok(out)
}

/// Collect enum names up front so column types referencing an enum declared
/// later in the document still resolve to `CanonicalType::Enum`.
fn prescan_enum_names(toks: &[Tok]) -> Vec<String> {
    let mut names = Vec::new();
    let mut i = 0;
    while i < toks.len() {
        if let Tok::Word(w) = &toks[i] {
            if w.eq_ignore_ascii_case("enum") {
                if let Some(name) = toks.get(i + 1).and_then(ident_value) {
                    // last component of a possibly-qualified name
                    names.push(name);
                }
            }
        }
        i += 1;
    }
    names
}

fn ident_value(t: &Tok) -> Option<String> {
    match t {
        Tok::Word(s) | Tok::Quoted(s) => Some(s.clone()),
        _ => None,
    }
}

// ─── Parser ─────────────────────────────────────────────────────────────────

struct Parser {
    toks: Vec<Tok>,
    pos: usize,
    enum_names: Vec<String>,
}

/// A reference collected during parsing, attached to its child table afterwards.
struct PendingRef {
    from_schema: Option<String>,
    from_table: String,
    from_columns: Vec<String>,
    to_schema: Option<String>,
    to_table: String,
    to_columns: Vec<String>,
    on_delete: Option<ReferentialAction>,
    on_update: Option<ReferentialAction>,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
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
            Err(format!("DBML: expected '{c}', found {:?}", self.peek()))
        }
    }

    fn next_word_ci(&mut self, kw: &str) -> bool {
        if matches!(self.peek(), Some(Tok::Word(w)) if w.eq_ignore_ascii_case(kw)) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn parse_ident(&mut self) -> Result<String, String> {
        match self.next() {
            Some(Tok::Word(s)) | Some(Tok::Quoted(s)) => Ok(s),
            other => Err(format!("DBML: expected identifier, found {other:?}")),
        }
    }

    /// Parse a possibly schema-qualified name: `a` or `a.b`. Returns
    /// `(schema, name)`.
    fn parse_qualified(&mut self) -> Result<(Option<String>, String), String> {
        let first = self.parse_ident()?;
        if self.at_sym('.') {
            // Only consume the dot if a plain identifier follows (not `.(`).
            if matches!(
                self.toks.get(self.pos + 1),
                Some(Tok::Word(_)) | Some(Tok::Quoted(_))
            ) {
                self.pos += 1;
                let second = self.parse_ident()?;
                return Ok((Some(first), second));
            }
        }
        Ok((None, first))
    }

    fn parse_document(&mut self) -> Result<Schema, String> {
        let mut schema = Schema::default();
        let mut pending: Vec<PendingRef> = Vec::new();

        while let Some(tok) = self.peek().cloned() {
            match tok {
                Tok::Word(w) if w.eq_ignore_ascii_case("project") => {
                    self.parse_project(&mut schema)?;
                }
                Tok::Word(w) if w.eq_ignore_ascii_case("table") => {
                    self.parse_table(&mut schema, &mut pending)?;
                }
                Tok::Word(w) if w.eq_ignore_ascii_case("enum") => {
                    self.parse_enum(&mut schema)?;
                }
                Tok::Word(w) if w.eq_ignore_ascii_case("ref") => {
                    self.parse_ref(&mut pending)?;
                }
                Tok::Word(w) if w.eq_ignore_ascii_case("tablegroup") => {
                    self.parse_table_group(&mut schema)?;
                }
                other => {
                    return Err(format!("DBML: unexpected top-level token {other:?}"));
                }
            }
        }

        attach_refs(&mut schema, pending);
        Ok(schema)
    }

    fn parse_project(&mut self, schema: &mut Schema) -> Result<(), String> {
        self.pos += 1; // 'Project'
                       // optional name
        if matches!(self.peek(), Some(Tok::Word(_)) | Some(Tok::Quoted(_))) {
            schema.name = self.parse_ident()?;
        }
        self.expect_sym('{')?;
        // We only need the name; consume the rest of the block.
        self.skip_to_block_end()?;
        Ok(())
    }

    fn parse_enum(&mut self, schema: &mut Schema) -> Result<(), String> {
        self.pos += 1; // 'Enum'
        let (schema_name, name) = self.parse_qualified()?;
        self.expect_sym('{')?;
        let mut values = Vec::new();
        while !self.at_sym('}') {
            if self.peek().is_none() {
                return Err("DBML: unterminated Enum block".into());
            }
            let value = match self.next() {
                Some(Tok::Word(s)) | Some(Tok::Quoted(s)) | Some(Tok::Str(s)) => s,
                other => return Err(format!("DBML: invalid enum value {other:?}")),
            };
            // optional per-value settings (e.g. [note: '...']) → ignore
            if self.at_sym('[') {
                self.skip_brackets()?;
            }
            values.push(value);
        }
        self.expect_sym('}')?;
        schema.enums.push(EnumType {
            name,
            schema: schema_name,
            values,
        });
        Ok(())
    }

    fn parse_table(
        &mut self,
        schema: &mut Schema,
        pending: &mut Vec<PendingRef>,
    ) -> Result<(), String> {
        self.pos += 1; // 'Table'
        let (schema_name, name) = self.parse_qualified()?;
        // optional alias: `as foo`
        if self.next_word_ci("as") {
            let _ = self.parse_ident()?;
        }
        self.expect_sym('{')?;

        let mut table = Table {
            name: name.clone(),
            schema: schema_name.clone(),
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
                return Err("DBML: unterminated Table block".into());
            }
            // `indexes { ... }`
            if matches!(self.peek(), Some(Tok::Word(w)) if w.eq_ignore_ascii_case("indexes")) {
                self.pos += 1;
                self.parse_indexes(&mut table)?;
                continue;
            }
            // `Note: '...'` or `Note { '''...''' }`
            if matches!(self.peek(), Some(Tok::Word(w)) if w.eq_ignore_ascii_case("note")) {
                self.pos += 1;
                table.comment = Some(self.parse_note_body()?);
                continue;
            }
            // Otherwise: a column definition.
            self.parse_column(&mut table, &mut pk_cols, &schema_name, &name, pending)?;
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

    fn parse_column(
        &mut self,
        table: &mut Table,
        pk_cols: &mut Vec<String>,
        schema_name: &Option<String>,
        table_name: &str,
        pending: &mut Vec<PendingRef>,
    ) -> Result<(), String> {
        let col_name = self.parse_ident()?;
        let type_name = self.parse_ident()?;
        let type_args = if self.at_sym('(') {
            self.parse_paren_args()?
        } else {
            Vec::new()
        };
        let (canonical_type, native_type) =
            dbml_type_to_canonical(&type_name, &type_args, &self.enum_names);

        let mut col = Column {
            name: col_name.clone(),
            canonical_type,
            native_type,
            nullable: true,
            default: None,
            is_auto_increment: false,
            generated: None,
            comment: None,
        };

        if self.at_sym('[') {
            self.parse_column_settings(&mut col, pk_cols, table, schema_name, table_name, pending)?;
        }
        table.columns.push(col);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn parse_column_settings(
        &mut self,
        col: &mut Column,
        pk_cols: &mut Vec<String>,
        table: &mut Table,
        schema_name: &Option<String>,
        table_name: &str,
        pending: &mut Vec<PendingRef>,
    ) -> Result<(), String> {
        self.expect_sym('[')?;
        loop {
            if self.at_sym(']') {
                break;
            }
            let key = match self.next() {
                Some(Tok::Word(w)) => w,
                Some(Tok::Sym(',')) => continue,
                other => return Err(format!("DBML: invalid column setting {other:?}")),
            };
            let lk = key.to_lowercase();
            match lk.as_str() {
                "pk" => {
                    if !pk_cols.contains(&col.name) {
                        pk_cols.push(col.name.clone());
                    }
                }
                "primary" => {
                    let _ = self.next_word_ci("key");
                    if !pk_cols.contains(&col.name) {
                        pk_cols.push(col.name.clone());
                    }
                }
                "increment" => col.is_auto_increment = true,
                "unique" => table.indexes.push(Index {
                    name: None,
                    columns: vec![col.name.clone()],
                    unique: true,
                    partial_predicate: None,
                }),
                "null" => col.nullable = true,
                "not" => {
                    let _ = self.next_word_ci("null");
                    col.nullable = false;
                }
                "default" => {
                    self.expect_sym(':')?;
                    col.default = Some(self.parse_default_value()?);
                }
                "note" => {
                    self.expect_sym(':')?;
                    col.comment = Some(self.parse_string_value()?);
                }
                "ref" => {
                    self.expect_sym(':')?;
                    let (op, to_schema, to_table, to_cols) = self.parse_inline_ref_target()?;
                    let pr = build_pending(
                        op,
                        schema_name.clone(),
                        table_name.to_string(),
                        vec![col.name.clone()],
                        to_schema,
                        to_table,
                        to_cols,
                        None,
                        None,
                    );
                    pending.push(pr);
                }
                _ => {
                    // Unknown setting: skip an optional `: value`.
                    if self.eat_sym(':') {
                        let _ = self.next();
                    }
                }
            }
            // settings are comma-separated
            let _ = self.eat_sym(',');
        }
        self.expect_sym(']')?;
        Ok(())
    }

    fn parse_indexes(&mut self, table: &mut Table) -> Result<(), String> {
        self.expect_sym('{')?;
        while !self.at_sym('}') {
            if self.peek().is_none() {
                return Err("DBML: unterminated indexes block".into());
            }
            // columns: a single ident or a parenthesised list
            let columns = if self.at_sym('(') {
                self.parse_paren_idents()?
            } else {
                vec![self.parse_ident()?]
            };
            let mut idx = Index {
                name: None,
                columns,
                unique: false,
                partial_predicate: None,
            };
            if self.at_sym('[') {
                self.parse_index_settings(&mut idx, table)?;
            } else {
                table.indexes.push(idx);
                continue;
            }
            // `[pk]` on an index promotes it to the table PK instead.
            table.indexes.push(idx);
        }
        self.expect_sym('}')?;
        Ok(())
    }

    fn parse_index_settings(&mut self, idx: &mut Index, table: &mut Table) -> Result<(), String> {
        self.expect_sym('[')?;
        let mut is_pk = false;
        loop {
            if self.at_sym(']') {
                break;
            }
            let key = match self.next() {
                Some(Tok::Word(w)) => w,
                Some(Tok::Sym(',')) => continue,
                other => return Err(format!("DBML: invalid index setting {other:?}")),
            };
            match key.to_lowercase().as_str() {
                "unique" => idx.unique = true,
                "pk" => is_pk = true,
                "name" => {
                    self.expect_sym(':')?;
                    idx.name = Some(self.parse_string_value()?);
                }
                "note" => {
                    self.expect_sym(':')?;
                    let note = self.parse_string_value()?;
                    if let Some(pred) = note.strip_prefix("WHERE ") {
                        idx.partial_predicate = Some(pred.to_string());
                    }
                }
                "type" => {
                    self.expect_sym(':')?;
                    let _ = self.next();
                }
                _ => {
                    if self.eat_sym(':') {
                        let _ = self.next();
                    }
                }
            }
            let _ = self.eat_sym(',');
        }
        self.expect_sym(']')?;
        if is_pk {
            table.primary_key = Some(PrimaryKey {
                columns: idx.columns.clone(),
                name: idx.name.clone(),
            });
            // Drop the index we were about to push; the caller pushes it, so
            // clear its columns marker by turning it into a no-op unique=false
            // index is undesirable. Instead, signal via emptying columns.
            idx.columns.clear();
        }
        Ok(())
    }

    fn parse_ref(&mut self, pending: &mut Vec<PendingRef>) -> Result<(), String> {
        self.pos += 1; // 'Ref'
                       // optional name before ':' or '{'
        if matches!(self.peek(), Some(Tok::Word(_)) | Some(Tok::Quoted(_))) {
            let _ = self.parse_ident()?;
        }
        if self.eat_sym(':') {
            let pr = self.parse_ref_body()?;
            pending.push(pr);
        } else if self.eat_sym('{') {
            while !self.at_sym('}') {
                if self.peek().is_none() {
                    return Err("DBML: unterminated Ref block".into());
                }
                let pr = self.parse_ref_body()?;
                pending.push(pr);
            }
            self.expect_sym('}')?;
        } else {
            return Err(format!(
                "DBML: expected ':' or '{{' after Ref, found {:?}",
                self.peek()
            ));
        }
        Ok(())
    }

    fn parse_ref_body(&mut self) -> Result<PendingRef, String> {
        let (ls, lt, lc) = self.parse_ref_endpoint()?;
        let op = self.parse_rel_op()?;
        let (rs, rt, rc) = self.parse_ref_endpoint()?;
        let (on_delete, on_update) = if self.at_sym('[') {
            self.parse_ref_action_settings()?
        } else {
            (None, None)
        };
        Ok(build_pending(
            op, ls, lt, lc, rs, rt, rc, on_delete, on_update,
        ))
    }

    /// Parse `schema.table.col` or `schema.table.(a, b)` or `table.col`.
    fn parse_ref_endpoint(&mut self) -> Result<(Option<String>, String, Vec<String>), String> {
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
            // last part is the (single) column
            let col = parts.pop().ok_or("DBML: malformed reference endpoint")?;
            columns.push(col);
        }
        let table = parts.pop().ok_or("DBML: reference missing table")?;
        let schema = parts.pop();
        Ok((schema, table, columns))
    }

    fn parse_inline_ref_target(
        &mut self,
    ) -> Result<(char, Option<String>, String, Vec<String>), String> {
        let op = self.parse_rel_op()?;
        let (s, t, c) = self.parse_ref_endpoint()?;
        Ok((op, s, t, c))
    }

    fn parse_rel_op(&mut self) -> Result<char, String> {
        match self.next() {
            Some(Tok::Sym(c)) if c == '>' || c == '<' || c == '-' => Ok(c),
            other => Err(format!(
                "DBML: expected relationship operator, found {other:?}"
            )),
        }
    }

    fn parse_ref_action_settings(
        &mut self,
    ) -> Result<(Option<ReferentialAction>, Option<ReferentialAction>), String> {
        self.expect_sym('[')?;
        let mut on_delete = None;
        let mut on_update = None;
        loop {
            if self.at_sym(']') {
                break;
            }
            let key = match self.next() {
                Some(Tok::Word(w)) => w,
                Some(Tok::Sym(',')) => continue,
                other => return Err(format!("DBML: invalid ref setting {other:?}")),
            };
            match key.to_lowercase().as_str() {
                "delete" => {
                    self.expect_sym(':')?;
                    on_delete = Some(self.parse_ref_action()?);
                }
                "update" => {
                    self.expect_sym(':')?;
                    on_update = Some(self.parse_ref_action()?);
                }
                _ => {
                    if self.eat_sym(':') {
                        let _ = self.next();
                    }
                }
            }
            let _ = self.eat_sym(',');
        }
        self.expect_sym(']')?;
        Ok((on_delete, on_update))
    }

    fn parse_ref_action(&mut self) -> Result<ReferentialAction, String> {
        let first = self.parse_ident()?.to_lowercase();
        let action = match first.as_str() {
            "cascade" => ReferentialAction::Cascade,
            "restrict" => ReferentialAction::Restrict,
            "set" => {
                let second = self.parse_ident()?.to_lowercase();
                match second.as_str() {
                    "null" => ReferentialAction::SetNull,
                    "default" => ReferentialAction::SetDefault,
                    other => return Err(format!("DBML: unknown referential action 'set {other}'")),
                }
            }
            "no" => {
                let _ = self.next_word_ci("action");
                ReferentialAction::NoAction
            }
            other => return Err(format!("DBML: unknown referential action '{other}'")),
        };
        Ok(action)
    }

    // ── small helpers ────────────────────────────────────────────────────────

    fn parse_default_value(&mut self) -> Result<String, String> {
        // Optional leading '-' for negative numbers.
        let neg = self.eat_sym('-');
        match self.next() {
            Some(Tok::Str(s)) => Ok(format!("'{}'", s.replace('\'', "''"))),
            Some(Tok::Num(s)) => Ok(if neg { format!("-{s}") } else { s }),
            Some(Tok::Word(w)) => Ok(w),
            other => Err(format!("DBML: invalid default value {other:?}")),
        }
    }

    fn parse_string_value(&mut self) -> Result<String, String> {
        match self.next() {
            Some(Tok::Str(s)) | Some(Tok::Word(s)) | Some(Tok::Quoted(s)) => Ok(s),
            other => Err(format!("DBML: expected string, found {other:?}")),
        }
    }

    fn parse_note_body(&mut self) -> Result<String, String> {
        if self.eat_sym(':') {
            self.parse_string_value()
        } else if self.eat_sym('{') {
            let s = self.parse_string_value()?;
            self.expect_sym('}')?;
            Ok(s)
        } else {
            Err(format!(
                "DBML: expected ':' or '{{' after Note, found {:?}",
                self.peek()
            ))
        }
    }

    fn parse_paren_args(&mut self) -> Result<Vec<String>, String> {
        self.expect_sym('(')?;
        let mut args = Vec::new();
        while !self.at_sym(')') {
            match self.next() {
                Some(Tok::Num(s)) | Some(Tok::Word(s)) | Some(Tok::Quoted(s))
                | Some(Tok::Str(s)) => args.push(s),
                Some(Tok::Sym(',')) => {}
                other => return Err(format!("DBML: invalid argument {other:?}")),
            }
        }
        self.expect_sym(')')?;
        Ok(args)
    }

    fn parse_paren_idents(&mut self) -> Result<Vec<String>, String> {
        self.expect_sym('(')?;
        let mut idents = Vec::new();
        while !self.at_sym(')') {
            match self.next() {
                Some(Tok::Word(s)) | Some(Tok::Quoted(s)) => idents.push(s),
                Some(Tok::Sym(',')) => {}
                other => return Err(format!("DBML: invalid identifier in list {other:?}")),
            }
        }
        self.expect_sym(')')?;
        Ok(idents)
    }

    /// Skip a `[ ... ]` group (balanced).
    fn skip_brackets(&mut self) -> Result<(), String> {
        self.expect_sym('[')?;
        let mut depth = 1;
        while depth > 0 {
            match self.next() {
                Some(Tok::Sym('[')) => depth += 1,
                Some(Tok::Sym(']')) => depth -= 1,
                None => return Err("DBML: unterminated '['".into()),
                _ => {}
            }
        }
        Ok(())
    }

    /// Consume the remainder of a `{ ... }` block; assumes `{` already eaten.
    fn skip_to_block_end(&mut self) -> Result<(), String> {
        let mut depth = 1;
        while depth > 0 {
            match self.next() {
                Some(Tok::Sym('{')) => depth += 1,
                Some(Tok::Sym('}')) => depth -= 1,
                None => return Err("DBML: unterminated block".into()),
                _ => {}
            }
        }
        Ok(())
    }

    /// Skip `Name { ... }`; name optional.
    #[allow(dead_code)]
    fn skip_named_block(&mut self) -> Result<(), String> {
        self.pos += 1; // keyword
        if matches!(self.peek(), Some(Tok::Word(_)) | Some(Tok::Quoted(_))) {
            let _ = self.parse_ident()?;
        }
        self.expect_sym('{')?;
        self.skip_to_block_end()
    }

    /// Parse `TableGroup name [settings] { table1 table2 … }` into a
    /// [`SubjectArea`]. Per-table settings and any group `[settings]` other
    /// than the table list are skipped (DBML table-group colour/notes are not
    /// represented in classic syntax).
    fn parse_table_group(&mut self, schema: &mut Schema) -> Result<(), String> {
        self.pos += 1; // 'TableGroup'
        let name = if matches!(self.peek(), Some(Tok::Word(_)) | Some(Tok::Quoted(_))) {
            self.parse_ident()?
        } else {
            String::new()
        };
        if self.at_sym('[') {
            self.skip_brackets()?;
        }
        self.expect_sym('{')?;
        let mut tables: Vec<String> = Vec::new();
        loop {
            match self.peek() {
                Some(Tok::Sym('}')) => {
                    self.pos += 1;
                    break;
                }
                Some(Tok::Sym(',')) => {
                    self.pos += 1;
                }
                Some(Tok::Word(_)) | Some(Tok::Quoted(_)) => {
                    let (_schema, table) = self.parse_qualified()?;
                    tables.push(table);
                    if self.at_sym('[') {
                        self.skip_brackets()?;
                    }
                }
                None => return Err("DBML: unterminated TableGroup".into()),
                other => {
                    return Err(format!("DBML: unexpected token in TableGroup: {other:?}"));
                }
            }
        }
        schema.subject_areas.push(SubjectArea {
            name,
            color: None,
            tables,
        });
        Ok(())
    }
}

// ─── Post-processing ──────────────────────────────────────────────────────────

#[allow(clippy::too_many_arguments)]
fn build_pending(
    op: char,
    ls: Option<String>,
    lt: String,
    lc: Vec<String>,
    rs: Option<String>,
    rt: String,
    rc: Vec<String>,
    on_delete: Option<ReferentialAction>,
    on_update: Option<ReferentialAction>,
) -> PendingRef {
    // `>` : left is the child (FK side). `<` : right is the child. `-` : left.
    if op == '<' {
        PendingRef {
            from_schema: rs,
            from_table: rt,
            from_columns: rc,
            to_schema: ls,
            to_table: lt,
            to_columns: lc,
            on_delete,
            on_update,
        }
    } else {
        PendingRef {
            from_schema: ls,
            from_table: lt,
            from_columns: lc,
            to_schema: rs,
            to_table: rt,
            to_columns: rc,
            on_delete,
            on_update,
        }
    }
}

fn attach_refs(schema: &mut Schema, pending: Vec<PendingRef>) {
    for pr in pending {
        let fk = ForeignKey {
            name: None,
            columns: pr.from_columns,
            ref_table: pr.to_table,
            ref_schema: pr.to_schema,
            ref_columns: pr.to_columns,
            on_delete: pr.on_delete,
            on_update: pr.on_update,
            enforced: true,
        };
        if let Some(t) = schema
            .tables
            .iter_mut()
            .find(|t| t.name == pr.from_table && t.schema == pr.from_schema)
        {
            t.foreign_keys.push(fk);
        } else if let Some(t) = schema.tables.iter_mut().find(|t| t.name == pr.from_table) {
            t.foreign_keys.push(fk);
        }
    }
    // Drop placeholder indexes that were promoted to a PK (columns cleared).
    for t in &mut schema.tables {
        t.indexes.retain(|i| !i.columns.is_empty());
    }
}

// ─── Type mapping ─────────────────────────────────────────────────────────────

fn dbml_type_to_canonical(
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
        "int" | "integer" | "int4" | "serial" | "mediumint" => CanonicalType::Int {
            size: IntSize::Regular,
            signed: true,
        },
        "smallint" | "int2" | "smallserial" | "tinyint" => CanonicalType::Int {
            size: IntSize::Small,
            signed: true,
        },
        "bigint" | "int8" | "bigserial" => CanonicalType::Int {
            size: IntSize::Big,
            signed: true,
        },
        "bool" | "boolean" | "bit" => CanonicalType::Bool,
        "float" | "float4" | "real" => CanonicalType::Float {
            precision: FloatPrecision::Single,
        },
        "double" | "float8" => CanonicalType::Float {
            precision: FloatPrecision::Double,
        },
        "decimal" | "numeric" | "money" => {
            let (p, s) = parse_precision_scale(args);
            CanonicalType::Decimal {
                precision: p,
                scale: s,
            }
        }
        "varchar" | "char" | "nvarchar" | "nchar" | "character" => {
            let max = args
                .first()
                .and_then(|a| a.parse::<u32>().ok())
                .or(Some(u32::MAX));
            CanonicalType::Text { max }
        }
        "text" | "longtext" | "mediumtext" | "tinytext" | "string" | "clob" | "ntext" => {
            CanonicalType::Text { max: None }
        }
        "timestamp" | "datetime" | "datetime2" | "smalldatetime" => CanonicalType::DateTime {
            with_tz: false,
            precision: 6,
        },
        "timestamptz" | "datetimeoffset" => CanonicalType::DateTime {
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
        "uuid" | "guid" | "uniqueidentifier" => CanonicalType::Uuid,
        "bytea" | "blob" | "binary" | "varbinary" | "longblob" | "bytes" => {
            CanonicalType::Binary { max: None }
        }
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

fn parse_precision_scale(args: &[String]) -> (u8, u8) {
    let p = args.first().and_then(|a| a.parse::<u8>().ok()).unwrap_or(0);
    let s = args.get(1).and_then(|a| a.parse::<u8>().ok()).unwrap_or(0);
    (p, s)
}

// ─── Tests ─────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_simple_table() {
        let dbml = "Table users {\n  id int [pk, increment]\n  name varchar(255) [not null]\n  email varchar [unique]\n}";
        let s = parse(dbml).expect("parse");
        assert_eq!(s.tables.len(), 1);
        let t = &s.tables[0];
        assert_eq!(t.name, "users");
        assert_eq!(t.columns.len(), 3);
        assert!(t.columns[0].is_auto_increment);
        assert_eq!(t.primary_key.as_ref().unwrap().columns, vec!["id"]);
        assert!(!t.columns[1].nullable);
        assert_eq!(t.indexes.len(), 1);
        assert!(t.indexes[0].unique);
    }

    #[test]
    fn parses_table_group_as_subject_area() {
        let dbml = "Table users { id int [pk] }\nTable posts { id int [pk] }\n\
            TableGroup core [color: #1d4ed8] {\n  users\n  posts\n}";
        let s = parse(dbml).expect("parse");
        assert_eq!(s.subject_areas.len(), 1);
        let area = &s.subject_areas[0];
        assert_eq!(area.name, "core");
        assert_eq!(area.tables, vec!["users", "posts"]);

        // Round-trip: emit → re-parse preserves the group.
        let emitted = crate::emitters::dbml::emit(&s);
        assert!(emitted.contains("TableGroup core {"));
        let s2 = parse(&emitted).expect("re-parse");
        assert_eq!(s2.subject_areas.len(), 1);
        assert_eq!(s2.subject_areas[0].tables, vec!["users", "posts"]);
    }

    #[test]
    fn parses_enum_and_enum_column() {
        let dbml = "Enum role { admin member guest }\nTable u { id int [pk]\n r role }";
        let s = parse(dbml).expect("parse");
        assert_eq!(s.enums.len(), 1);
        assert_eq!(s.enums[0].values.len(), 3);
        let col = &s.tables[0].columns[1];
        matches!(col.canonical_type, CanonicalType::Enum { .. });
    }

    #[test]
    fn parses_long_ref_with_action() {
        let dbml = "Table users { id int [pk] }\nTable orders { id int [pk]\n user_id int }\nRef: orders.user_id > users.id [delete: cascade]";
        let s = parse(dbml).expect("parse");
        let orders = s.tables.iter().find(|t| t.name == "orders").unwrap();
        assert_eq!(orders.foreign_keys.len(), 1);
        let fk = &orders.foreign_keys[0];
        assert_eq!(fk.ref_table, "users");
        assert_eq!(fk.columns, vec!["user_id"]);
        assert!(matches!(fk.on_delete, Some(ReferentialAction::Cascade)));
    }

    #[test]
    fn parses_inline_ref() {
        let dbml = "Table users { id int [pk] }\nTable orders { id int [pk]\n user_id int [ref: > users.id] }";
        let s = parse(dbml).expect("parse");
        let orders = s.tables.iter().find(|t| t.name == "orders").unwrap();
        assert_eq!(orders.foreign_keys.len(), 1);
        assert_eq!(orders.foreign_keys[0].ref_table, "users");
    }

    #[test]
    fn parses_composite_pk_and_indexes() {
        let dbml = "Table m {\n a int\n b int\n indexes {\n (a, b) [pk]\n (a) [unique, name: 'idx_a']\n }\n}";
        let s = parse(dbml).expect("parse");
        let t = &s.tables[0];
        assert_eq!(t.primary_key.as_ref().unwrap().columns, vec!["a", "b"]);
        assert_eq!(t.indexes.len(), 1);
        assert_eq!(t.indexes[0].name.as_deref(), Some("idx_a"));
    }

    #[test]
    fn skips_comments_and_project() {
        let dbml = "// a comment\nProject demo { database_type: 'PostgreSQL' }\n/* block */\nTable t { id int [pk] }";
        let s = parse(dbml).expect("parse");
        assert_eq!(s.name, "demo");
        assert_eq!(s.tables.len(), 1);
    }
}
