/**
 * UI message catalogue. `en` is the source of truth; `ja` must structurally
 * match it (`typeof en`), so a missing or mistyped key is a compile error.
 * Parameterised strings are functions.
 */

const plural = (n: number, s: string) => `${n} ${s}${n !== 1 ? "s" : ""}`;

export const en = {
  lang: { en: "English", ja: "日本語", toggle: "Language" },

  /** Generic labels reused across dialogs (ConfirmDialog / PromptDialog defaults). */
  common: {
    confirm: "Confirm",
    cancel: "Cancel",
    copied: "Copied ✓",
    copyFailed: "Couldn't copy to clipboard.",
    editorLoading: "Starting editor…",
  },

  share: {
    linkTooLarge: "This share link's payload is too large to open safely and was rejected.",
  },

  site: {
    nav: { home: "Home", docs: "Docs", github: "GitHub", openEditor: "Open editor", menu: "Menu" },
    footer: {
      license: "db-tabula — PolyForm Noncommercial 1.0.0",
      docs: "Docs",
      editor: "Editor",
      github: "GitHub",
    },
  },

  landing: {
    badge: "SQL · DBML · Atlas HCL · 19 codegen targets",
    heroTitle: "Schema-as-code and visual ER design,",
    heroTitleAccent: " in one browser tab.",
    heroBody:
      "db-tabula parses your DDL — or a DrawDB export — into a canonical schema model, lets you edit it on a WebGL ER diagram, diffs schemas into migrations, and emits dialect-correct SQL, DBML, Atlas HCL, and typed models for 19 languages. Losslessly, with every risky conversion flagged. Powered by Rust + WebAssembly. The same Rust core also ships as a native desktop app and a scriptable CLI.",
    openEditor: "Open the editor →",
    readDocs: "Read the docs",
    whyKicker: "Why db-tabula",
    whyTitle: "One intermediate representation, every dialect",
    whyBody:
      "Direct dialect-to-dialect conversion loses information in subtle ways. db-tabula routes everything through a single typed IR, so conversions are predictable and their trade-offs are visible.",
    features: {
      wasm: {
        title: "WASM core",
        body: "Parsing, IR conversion, diffing, layout, and DDL emission run in a Rust → WebAssembly core inside a Web Worker — the UI thread never blocks.",
      },
      lossless: {
        title: "Lossless conversion",
        body: "Every dialect round-trips through one canonical Schema IR. Information that can't survive a conversion is surfaced as an explicit warning.",
      },
      webgl: {
        title: "WebGL ER diagram",
        body: "A PixiJS canvas renders hundreds of tables smoothly — pan, zoom, drag, vertical/horizontal auto-layout, subject-area colour-coding, and click-to-edit tables inline.",
      },
      convert: {
        title: "Convert anything",
        body: "Import SQL (4 dialects), DBML, the Tabula DSL, or a DrawDB JSON export; emit SQL, DBML, Atlas HCL, JSON Schema/YAML/Markdown, and typed models for 19 languages.",
      },
      diff: {
        title: "Diff & export",
        body: "Compare two schemas into a migration SQL script with destructive changes flagged, and export the ER diagram as SVG, PNG, or PDF.",
      },
      local: {
        title: "Local-first",
        body: "Runs entirely in the browser — your schemas never leave the page. The session auto-saves to IndexedDB and you can keep named snapshots, fully offline.",
      },
    },
    pipelineKicker: "How it works",
    pipelineTitle: "Parse → IR → emit",
    pipeline: {
      inputKicker: "Input",
      inputTitle: "DDL, DBML, DSL, DrawDB",
      inputBody:
        "Paste SQL DDL (4 dialects), DBML, or the Tabula DSL, import a DrawDB JSON export — or edit tables on the diagram.",
      coreKicker: "Core",
      coreTitle: "Schema IR",
      coreBody:
        "A canonical model with both a portable type and the original native type, plus warnings.",
      outputKicker: "Output",
      outputTitle: "Dialect-correct SQL",
      outputBody: "Emit clean DDL for any supported dialect, or diff two schemas into a migration.",
    },
    surfacesKicker: "One core, three surfaces",
    surfacesTitle: "The same Rust schema engine, wherever you work",
    surfacesBody:
      "Parsing, IR conversion, diffing, and dialect emission live in one Rust engine. The browser reaches it through WebAssembly; the desktop app and CLI link it in directly — same behavior, same warnings, three ways to drive it.",
    surfaces: {
      web: {
        title: "Web editor",
        body: "Runs entirely in the browser via WebAssembly. Visual ER editing, schema diff, and every export format — local-first, nothing to install.",
        code: "open the editor",
      },
      desktop: {
        title: "Desktop app",
        body: "A native, pure-Rust GUI (no browser, no WASM). A schema studio for parsing and converting, plus a database client for query / introspect / check / diff / migrate / sync against BigQuery, Spanner, PostgreSQL, MySQL, and SQL Server — with destructive runs gated behind a confirmation.",
        code: "cargo run --release  # apps/desktop/",
      },
      cli: {
        title: "CLI",
        body: "18 subcommands for scripting and CI. convert, format, lint, schemadiff, and analyze work fully offline; sync, migrate, diff, query, csv, and export are config-driven against the same five backends.",
        code: "db-tabula sync --dry-run",
      },
    },
    mcp: {
      kicker: "MCP",
      title: "Use db-tabula from Claude and ChatGPT",
      body: "The same schema engine is exposed as an MCP server, so your AI assistant can parse, convert, lint, diff and review schemas for you — no copy-pasting between tools.",
      endpointLabel: "Remote MCP endpoint",
      transport: "Streamable HTTP · no sign-in",
      copy: "Copy",
      copied: "Copied",
      tabsLabel: "MCP client",
      hedge: "Menu names and availability vary by plan and change over time.",
      remoteLabel: "Remote (nothing to install)",
      localLabel: "Local (stdio)",
      localNote: "Needs the db-tabula CLI on your PATH (pnpm build:cli).",
      claudeCode: {
        steps: [
          "Run one of the commands below in your terminal.",
          "Start Claude Code and check /mcp — db-tabula should be listed.",
        ],
      },
      claudeDesktop: {
        steps: [
          "Open Settings → Developer → Edit Config.",
          "Add the db-tabula entry below (replace the command path with your db-tabula binary).",
          "Restart Claude Desktop.",
        ],
      },
      claudeAi: {
        steps: [
          "Open Settings → Connectors.",
          "Choose Add custom connector.",
          "Paste the endpoint URL above. No authentication is needed.",
        ],
      },
      chatgpt: {
        steps: [
          "Open Settings → Connectors (Apps) and enable developer mode.",
          "Add a new connector as an MCP server and paste the endpoint URL above.",
          "Set authentication to none.",
        ],
      },
      canDoTitle: "What your AI can do",
      tools: {
        title: "10 tools",
        body: "Parse, convert (SQL / DBML / Atlas HCL …), lint, diff into migration SQL with destructive-change warnings, review digest, relation inference and SQL formatting.",
      },
      knowledge: {
        title: "Design-review knowledge",
        body: "8 topics, 162 rules with IDs: normalization, indexing, scaling, fault tolerance, data integrity, dialect notes, anti-patterns and a checklist.",
      },
      prompt: {
        title: "review_schema_design prompt",
        body: "A ready-made prompt that walks your assistant through a structured schema design review.",
      },
      exampleLabel: "Try asking",
      examplePrompt: "Use review_schema_design to review this DDL for scaling and fault tolerance.",
      footnote: "Read-only and stateless: no database connections are made and nothing is stored.",
    },
    ctaTitle: "Convert a schema in the next minute",
    ctaBody:
      "No sign-up, no install — it runs in your browser. Drop in some DDL and watch it round-trip.",
    mock: {
      file: "db-tabula — schema.sql",
      pgIn: "# PostgreSQL in",
      mysqlOut: "MySQL out",
      warnings: "2 warnings — uuid → char(36), timestamptz loses time zone",
    },
  },

  header: {
    studio: "schema studio",
    menu: "Menu",
    tables: (n: number) => plural(n, "table"),
    enums: (n: number) => plural(n, "enum"),
    warnings: (n: number) => plural(n, "warning"),
    save: "Save",
    saveTitle: "Save the current input as a named snapshot",
    snapshots: (n: number) => `Snapshots (${n})`,
    noSnapshots: "No snapshots",
    load: "Load",
    delete: "Delete",
    snapshotSelectTitle: "Load or delete a saved snapshot",
    savePrompt: "Save snapshot as:",
    lastSaved: (time: string) => `✓ saved ${time}`,
    deleteConfirmTitle: "Delete snapshot?",
    deleteConfirm: (name: string) => `Delete snapshot "${name}"?`,
    open: "Open",
    import: "Import",
    importTitle: "Import a DrawDB or Prisma schema",
    connect: "Connect",
    connectTitle: "Connect to a database or fetch schema from a URL",
    templates: "Templates",
    templatesTitle: "Browse starter schema templates",
    share: "Share",
    shareTitle: "Copy a shareable link to this schema",
    shareCopied: "Copied ✓",
    shareCopyManual: "Copy this share link:",
    parse: "Parse",
    parsing: "Parsing…",
  },

  dbConnect: {
    title: "Connect to database",
    close: "Close",
    tabUrl: "Remote URL",
    tabIntrospect: "Introspection queries",
    urlHint:
      "Point at any HTTP endpoint that returns DDL SQL — e.g. a local pg_dump proxy or a schema API. The response is loaded directly into the editor. The endpoint must allow this origin (CORS) or the browser will block the request.",
    urlLabel: "Endpoint URL",
    dialectLabel: "Dialect",
    authLabel: "Authorization header",
    fetchButton: "Fetch & load",
    fetching: "Fetching…",
    cancel: "Cancel",
    proxyNote:
      "No endpoint handy? Dump the schema to a file and serve it locally, e.g.: pg_dump --schema-only mydb > schema.sql && npx serve --cors .",
    parseError: (msg: string) => `Fetched OK, but parsing failed: ${msg}`,
    introspectHint:
      "Pick your database and copy the introspection command — run it in your terminal and paste the output into the editor.",
    copyQuery: "Copy command",
    queryCopied: "Copied ✓",
  },

  templates: {
    title: "Template Library",
    hint: "Pick a starter schema and load it into the editor.",
    close: "Close",
    all: "All",
    use: "Use this template",
    selectHint: "Select a template to preview its SQL.",
    noResults: "No templates in this category.",
  },

  importDialog: {
    title: "Import schema",
    close: "Close",
    hint: "Paste a DrawDB JSON export, a Prisma schema, or Atlas HCL — or choose a file (.json, .ddb, .prisma, .hcl). Format is auto-detected.",
    auto: "Auto-detect",
    chooseFile: "Choose file…",
    placeholder: "Paste DrawDB JSON, Prisma schema, or Atlas HCL here…",
    cancel: "Cancel",
    import: "Import",
  },

  editor: {
    erDiagram: "ER Diagram",
    list: "List",
    diff: "Diff",
    review: "Review",
    ai: "AI",
    core: "Rust · WASM Core",
  },

  sqlEditor: {
    input: "SQL Input",
    hint: "⌘↵ to parse",
    modeSql: "SQL",
    modeDbml: "DBML",
    format: "Format",
    formatTitle: "Pretty-print the SQL (⇧⌥F)",
    formatUnavailable: "Formatting is only available for SQL dialects",
  },

  dbmlEditor: {
    title: "DBML",
    hint: "Edit DBML — changes sync back to SQL",
    syncing: "Syncing…",
    parseFirst: "Parse a schema to view its DBML",
  },

  exportPanel: {
    convertTo: "Convert to",
    export: "Export",
    warnings: (n: number) => `⚠ ${plural(n, "warning")}`,
    diagram: "Diagram",
    diagramTitle: (kind: string) => `Export ER diagram as ${kind}`,
    copy: "Copy",
    copyTitle: "Copy to clipboard",
    parseFirst: "Parse a schema first",
    clickExport: "Click Export to convert",
  },

  diffPanel: {
    title: "Diff → migration",
    compare: "Compare",
    destructive: (n: number) => `⚠ ${n} destructive`,
    destructiveLabel: "destructive",
    copySql: "Copy SQL",
    copySqlTitle: "Copy migration SQL",
    downloadSql: "↓ Download .sql",
    downloadSqlTitle: "Download migration as a .sql file",
    loadSnapshot: "Load from snapshot…",
    loadFile: "Load .sql file…",
    targetLabel: "Target schema (SQL to migrate toward)",
    targetPlaceholder: "Paste the desired-state SQL here, then click Compare…",
    empty: "Paste target SQL and click Compare",
    identical: "✓ Schemas are identical",
    history: "History",
    historyTitle: "Toggle migration history",
    historyEmpty: "No migrations saved yet.",
    historySave: "Save to history",
    historySaveTitle: "Save this migration SQL to history",
    historySaveConfirm: "Save",
    historyNamePlaceholder: "Migration name…",
    historySaved: "✓ Saved",
    historyDelete: "Delete this migration",
    historyDeleteConfirmTitle: "Delete migration?",
    historyDeleteConfirmBody: (name: string) =>
      `Delete "${name}" from migration history? This can't be undone.`,
    historyOps: (n: number) => plural(n, "op"),
    historyDestructive: (n: number) => `${n} destructive`,
    historyCopy: "copy",
    historyCopied: "✓ Copied",
  },

  reviewPanel: {
    title: "Review",
    errors: (n: number) => `${n} ✕`,
    warnings: (n: number) => `${n} ⚠`,
    infos: (n: number) => `${n} ℹ`,
    rules: "Rules",
    rulesIntro:
      "Toggle rules, set severities, and tune options. Changes are saved and re-run automatically.",
    reset: "Reset to defaults",
    parseFirst: "Parse a schema to review it",
    running: "Reviewing…",
    clean: "✓ No issues found",
    severity: { error: "Error", warning: "Warning", info: "Info" },
  },

  relations: {
    title: "Undeclared relationships",
    intro:
      "References the column names and types imply but no foreign key declares. Adding one records it as an unenforced reference — drawn and documented, never emitted as a constraint.",
    none: "No undeclared relationships found",
    running: "Looking for undeclared relationships…",
    confidence: { high: "High", medium: "Medium", low: "Low" },
    add: "Add",
    addTitle: "Add this reference to the schema and re-parse",
    copy: "Copy",
    copied: "Copied",
    copyTitle: "Copy the line to place it yourself",
    evidence: {
      namesTable: (stem: string) => `name says "${stem}"`,
      namesTableWithRole: (role: string, stem: string) => `name says "${stem}" (as ${role})`,
      sameNameAsKey: "same name as the target key",
      parentOfSameTable: "parent in the same table",
      namesTablePrefix: (stem: string) => `"${stem}" starts the table name`,
      matchesConvention: (n: number) => `named like ${n} declared reference(s)`,
      breaksConvention: (n: number) => `unlike the ${n} declared reference(s)`,
      sameType: "same type",
      compatibleType: "compatible type",
      targetIsPrimaryKey: "target is the primary key",
      targetIsUnique: "target is unique",
      indexed: "indexed",
      ambiguous: (n: number) => `ambiguous: ${n} tables match`,
      valuesContained: (n: number) => `all ${n} distinct value(s) exist in the target`,
      referenceLikeName: "named like a reference",
      fewValues: (n: number) => `only ${n} distinct value(s)`,
    },
  },
  declareRefs: {
    title: "Declare as foreign keys",
    intro: (n: number) =>
      `${n} unenforced reference(s). This migration makes them real constraints — check the data holds first (the CLI's \`relations --verify\` does).`,
    dialect: "Database",
    generate: "Write migration",
    copy: "Copy SQL",
    copied: "Copied",
    sqlite:
      "SQLite cannot add a constraint to an existing table: each table needs rebuilding with the REFERENCES clause.",
  },

  aiPanel: {
    title: "AI",
    generate: "Generate",
    review: "Review",
    settings: "Settings",
    settingsIntro:
      "Pick a backend. The Claude key never leaves your browser; local models keep everything offline.",
    provider: "Provider",
    apiKey: "Anthropic API key",
    model: "Model",
    baseUrl: "Base URL",
    keyNote: "Stored locally; sent only to api.anthropic.com.",
    localNote: "OpenAI-compatible endpoint (Ollama, LM Studio…). Must allow this origin (CORS).",
    browserModel: "In-browser model",
    browserNoWebGpu:
      "WebGPU is not available in this browser. Use a WebGPU-capable browser such as a recent Chrome or Edge.",
    browserChecking: "Checking WebGPU support…",
    browserWebGpuOk: "WebGPU available",
    browserSize: (mb: number) =>
      `One-time download: about ${mb} MB (cached by your browser). GPUs without shader-f16 download the larger q4 variant (roughly 10-15% more).`,
    localPresetsLabel: "Suggested Ollama models",
    localPullHint: (id: string) => `Run \`ollama pull ${id}\` first.`,
    browserDownload: "Download & load model",
    browserReload: "Load model",
    browserDownloading: "Downloading…",
    browserReady: "Model loaded and ready.",
    browserError: (msg: string) => `Failed to load the model: ${msg}`,
    browserPrivacy:
      "Runs locally on your GPU. Your schema never leaves the browser. Nothing is downloaded until you click the button.",
    clearKey: "Clear key",
    clearKeyTitle: "Remove the stored Anthropic API key from this browser",
    promptPlaceholder: (dialect: string) =>
      `Describe the schema to generate as ${dialect} DDL — e.g. "users, posts, and comments for a blog"`,
    chat: "Chat",
    running: "Working…",
    progressPrefill: (tokens: number, sec: string) =>
      `Processing prompt… ${tokens} tokens · ${sec}s`,
    progressGenerating: (tokens: number, tps: string, sec: string) =>
      `Generating · ${tokens} tokens · ${tps} tok/s · ${sec}s`,
    progressChunk: (index: number, total: number) => `Chunk ${index}/${total}`,
    progressThinking: "thinking…",
    resultEditableHint: "Editable — Apply/Copy use your edits",
    cancel: "Cancel",
    apply: "Apply to editor",
    copy: "Copy",
    send: "Send",
    clear: "Clear",
    generateHint: "Describe a schema above, then Generate.",
    reviewHint: "Parse a schema, then Review for AI design feedback.",
    chatHint: "Ask anything about the current schema — normalization, indexing, naming…",
    chatPlaceholder: "Ask about the schema… (Enter to send)",
    reviewCategories: {
      naming: "Naming",
      normalization: "Normalization",
      relationship: "Relationship",
      type: "Type",
      index: "Index",
      constraint: "Constraint",
      other: "Other",
    },
    reviewEmpty: "The model found nothing beyond what the rule checks already report.",
    reviewRawNote:
      "The model's answer could not be read as structured findings, so the raw text is shown.",
  },

  schemaViewer: {
    schema: "Schema",
    searchPlaceholder: "Filter tables & enums…",
    searchCount: (n: number) => `${n} match${n !== 1 ? "es" : ""}`,
    noResults: "No matching tables or enums",
    relations: (n: number) => plural(n, "relation"),
    enums: "Enums",
    tables: "Tables",
    emptyTitle: "Parse a DDL to see the schema",
    emptyHint: "⌘↵ in the editor to parse",
    warnings: (n: number) => `Warnings (${n})`,
  },

  tableCard: {
    table: "TABLE",
    cols: (n: number) => `${n} cols`,
    fk: (n: number) => `${n} FK`,
    pkTitle: "Primary key",
    fkTitle: "Foreign key",
    notNull: "NOT NULL",
    autoIncrement: "Auto increment",
    unique: (n: number) => `${n} unique`,
    index: (n: number) => `${n} index`,
    pii: "PII",
    togglePii: "Toggle PII flag",
  },

  erDiagram: {
    fit: "Fit",
    fitTitle: "Fit diagram to view",
    layoutVertical: "V",
    layoutHorizontal: "H",
    layoutTitle: "Toggle layout orientation",
    layoutV: "V",
    layoutH: "H",
    layoutVerticalTitle: "Arrange tables top-to-bottom",
    layoutHorizontalTitle: "Arrange tables left-to-right",
    rearrange: "Re-arrange",
    rearrangeTitle: "Re-run auto-layout with the current direction",
    notationTitle: "Relationship notation drawn at the connector ends",
    notation: { crowsfoot: "Crow", uml: "UML", none: "Plain" },
    comments: "Comments",
    commentsTitle: "Show table and column comments inside the tables",
    groupByArea: "Areas",
    groupByAreaTitle: "Lay each subject area out as its own block",
    groupByAreaNone: "Define subject areas to lay them out as blocks",
    colorClear: "Default",
    connect: "Connect",
    connectOn: "Connecting…",
    connectTitle: "Draw a connection: drag from one table to another",
    connectHint: "drag from a table's edge to another table to connect · click ✕ to remove",
    edit: "Edit",
    editTitle: "Edit this table",
    empty: "Parse a schema to see the ER diagram",
    controls:
      "scroll to zoom · drag to pan · drag a table to move · click to select · drag an endpoint to re-anchor",
    fkFrom: "From",
    fkTo: "To",
    fkOnDelete: "On delete",
    fkOnUpdate: "On update",
    fkClose: "×",
  },

  subjectArea: {
    title: "Subject Areas",
    add: "Add area",
    namePlaceholder: "Area name",
    delete: "Delete",
    deleteConfirmTitle: "Delete area?",
    deleteConfirmBody: (name: string) =>
      `Delete area "${name}"? Tables stay in the schema — only the grouping is removed.`,
    addTable: "Add table…",
    removeTable: "×",
    empty: "No areas — add one to group tables by color.",
    unassigned: "Not in any area",
  },

  tableEditor: {
    title: "Edit table",
    close: "Close",
    tableName: "Table name",
    tableComment: "Table comment",
    tableCommentPlaceholder: "Optional description…",
    name: "Name",
    type: "Type",
    nullable: "N",
    nullableTitle: "Nullable",
    pk: "PK",
    pkTitle: "Primary key",
    removeColumn: "Remove column",
    addColumn: "+ Add column",
    columnCommentPlaceholder: "Column comment…",
    apply: "Apply",
    cancel: "Cancel",
    note: "writes back to the SQL editor",
  },

  error: {
    title: "Something went wrong",
    body: "The app hit an unexpected error and stopped rendering. The details are below and in the browser console.",
    reload: "Reload",
    tryAgain: "Try again",
  },

  toaster: {
    notifications: "Notifications",
    dismiss: "Dismiss notification",
  },

  offline: {
    banner: "You're offline — local editing works, but share and AI features require a connection.",
  },

  docs: {
    eyebrow: "Documentation",
    title: "db-tabula — web ER design tool",
    intro:
      "A browser-based, schema-as-code and visual ER designer. Import DDL, edit the schema, and export dialect-correct SQL — all through one canonical intermediate representation, with a Rust + WebAssembly core.",
    toc: {
      overview: "Overview",
      quickStart: "Quick start",
      architecture: "Architecture",
      dialects: "Supported dialects",
      desktop: "Desktop app",
      cli: "CLI",
      typeMapping: "Type mapping",
      roadmap: "Roadmap",
    },
    overview: {
      title: "Overview",
      p1: "db-tabula treats your database schema as a single typed model — the Schema IR — and routes every import and export through it. Rather than translating one dialect directly into another, it parses the source into the IR and emits the target from the IR.",
      p2: "Each column keeps both a canonical type (used for conversion) and the original native type (used to restore the source dialect exactly). When a conversion can't be lossless — say, UUID on a backend without a native UUID type — the IR records a warning instead of silently dropping information.",
    },
    quickStart: {
      title: "Quick start",
      browser: "In the browser",
      step1Pre: "Open the ",
      step1Link: "editor",
      step1Post: " and paste DDL into the left pane.",
      step2: "The schema, relationships, and any warnings render on the right.",
      step3: "Pick a target dialect to emit converted SQL from the export panel.",
      local: "Run it locally",
    },
    architecture: {
      title: "Architecture",
      p1: "The UI never calls the core directly. React state (Zustand) talks to a Web Worker over Comlink, and the worker hosts the WASM module — so parsing a large schema never blocks rendering.",
      b1: "The IR is the single source of truth — no direct dialect-to-dialect paths.",
      b2: "WASM calls are coarse-grained: one parse_sql(text), not one call per column.",
      b3: "Lossy conversions always attach a warning rather than failing silently.",
    },
    dialects: {
      title: "Supported dialects",
      colDialect: "Dialect",
      colStatus: "Status",
      colNotes: "Notes",
      available: "Available",
      planned: "Planned",
      notes: {
        postgres: "Reference dialect — full round-trip",
        mysql: "AUTO_INCREMENT, ENGINE options, unsigned ints",
        sqlite: "Type affinity preserved in the native type",
        mssql: "IDENTITY, NVARCHAR, DATETIMEOFFSET",
        dbml: "Bidirectional, with TableGroups ↔ subject areas",
        atlas: "Schema-as-code output (tables, FKs, checks)",
        tabula: "Concise authoring DSL — round-trips with SQL",
      },
    },
    desktop: {
      title: "Desktop app",
      p1: "db-tabula-gui is a native, pure-Rust desktop application built with iced — no browser, no WebAssembly. It links the same Rust crates that power the web app and the CLI directly into one binary, and unifies two areas in a single window: a schema Studio and a Database client.",
      p2: "It's for anyone who wants db-tabula as a standalone app rather than a browser tab, or who wants the CLI's config-driven database operations wrapped in a visual UI — including a confirmation step before anything destructive runs.",
      studioTitle: "Studio",
      studioB1:
        "Parse SQL, DBML, or the Tabula DSL, and convert losslessly between dialects — the same schema engine (core-wasm) the web app drives through WebAssembly.",
      studioB2: "Browse the parsed schema: tables, columns, keys, and relationships.",
      studioB3:
        "Convert and export across dialects, including SQL Server/MySQL/PostgreSQL/SQLite, DBML, and Atlas HCL.",
      studioB4:
        "Conversion warnings are surfaced inline, each flagged by severity (error / warning / info).",
      studioB5:
        "Format the SQL input in place (the CLI's format command, built in), and open/save schemas through native file dialogs.",
      ergonomics:
        "Ctrl+Enter (Cmd+Enter on macOS) runs the primary action — Parse in Studio, Run in Database — and Escape dismisses confirmation dialogs. Editing the input after a parse marks the results as stale until you re-parse.",
      dbTitle: "Database",
      dbB1: "The same config-driven operations as the CLI: query, schema introspection, check, diff, migrate, and sync — against BigQuery, Spanner, PostgreSQL, MySQL, and SQL Server.",
      dbB2: "Point at a db-tabula.toml config, or run ad hoc against a saved connection.",
      dbB3: "Results render as a table (or CSV/JSON for queries), matching the CLI's output formats.",
      confirmTitle: "Destructive runs are confirmed",
      confirmBody:
        "Applying a migration or writing during a sync are gated behind an explicit confirmation step — the run doesn't execute until you confirm it, mirroring the CLI's dry-run-by-default posture.",
      buildTitle: "Build & run",
    },
    cli: {
      title: "CLI",
      intro:
        "db-tabula is also a scriptable command-line tool (the db-tabula binary), built with clap. Most subcommands read a TOML config (default db-tabula.toml); convert, format, lint, and schemadiff work fully offline, with no database or config required.",
      colCommand: "Command",
      colPurpose: "Purpose",
      subcommands: {
        schema:
          "Introspect the sink table's design (columns, types, key); optionally print it as CREATE TABLE DDL.",
        migrate:
          "Plan — and optionally apply — DDL to bring the sink table up to the [schema] design in config.",
        sync: "Run a sync defined by a config file, from source to sink.",
        check:
          "Preflight: verify source/sink connectivity and that the sink table is ready for a sync.",
        diff: "Report schema drift between the declared [schema] design and the live sink table.",
        query:
          "Run a SQL query and print the result set as a table, CSV, or JSON (--limit caps the rows shown).",
        tables: "List the tables visible to a backend, one per line.",
        explain: "Show the database's execution plan for a single SQL statement.",
        lint: "Review a schema file against the core design rules, offline; non-zero exit on error findings (--strict for warnings too) for CI.",
        schemadiff:
          "Diff two schema files (old → new), offline, and print the migration SQL — with destructive-change warnings and a --fail-on-destructive CI gate.",
        sqlgen:
          "Generate SELECT/INSERT/UPDATE/DELETE/COUNT SQL templates from a live table's introspected design.",
        history:
          "Show or clear the recorded query history — the same file the desktop app's History panel reads.",
        analyze:
          "Digest a SQL query log into query classes ranked by total time, offline; with --schema, suggest missing indexes and flag unused ones. --format json for tooling.",
        csv: "Generate INSERT/UPSERT SQL from a CSV file, typed by the table design.",
        export: "Export a query or table from the source to CSV, streamed.",
        conn: "Manage saved connection profiles you can target with -C/--connection.",
        convert:
          "Convert a schema between dialects — SQL, DBML, Atlas HCL, docs, or source code — fully offline.",
        format: "Pretty-print SQL read from a file or stdin.",
      },
      configTitle: "Configuration: db-tabula.toml",
      configIntro:
        "Most subcommands load a TOML config with up to four sections. [source] and [sink] are each a tagged union selected by type (bigquery, spanner, postgres, mysql, sqlserver — BigQuery is source-only, since it has no UPSERT target); [sync] and [schema] are optional.",
      configSourceNote:
        "[source] selects the backend to read from via type (bigquery, spanner, postgres, mysql, or sqlserver) plus the query whose result set becomes the input rows.",
      configSinkNote:
        "[sink] is the same tagged shape — spanner, postgres, mysql, or sqlserver (BigQuery has no UPSERT target, so it can't be a sink) — plus the table to UPSERT into.",
      configSyncNote:
        "[sync] is optional: batch_size (rows per commit/batch; default 500) and prune (delete target rows absent from the source result set; default false).",
      configSchemaNote:
        "[schema] is optional too — a desired table design used by migrate and diff. Column types are written in Spanner syntax (INT64, STRING(MAX), …) and rendered into whichever dialect the sink actually is; table defaults to the sink's table.",
      connTitle: "Saved connections",
      connIntro:
        "conn add/list/show/remove manage named backends you can target ad hoc with -C/--connection (on schema, query, and export), without writing a full config file. A connection holds only what's needed to connect — the query or table is supplied per command.",
      connStorage:
        "Saved connections are stored as TOML at $DB_TABULA_CONNECTIONS, or else $XDG_CONFIG_HOME/db-tabula/connections.toml (default ~/.config/db-tabula/connections.toml). Passwords in it are encrypted: for the signed-in user on Windows, with a key in the OS keychain on macOS and Linux, or with the key in $DB_TABULA_SECRET_KEY on servers and in containers. Secrets are redacted in conn list / conn show output.",
      examplesTitle: "Examples",
      flagsTitle: "Global flags",
      flagsBody:
        "-v/--verbose (repeatable: -v info, -vv debug, -vvv trace), -q/--quiet (errors only, conflicts with --verbose), and --no-color (disable colored output) apply to every subcommand.",
    },
    typeMapping: {
      title: "Type mapping",
      bodyPre: "A few representative rows from the canonical ⇄ native map. A ",
      bodyMid: " marks a lossy conversion that raises a warning. The full table lives in ",
      bodyPost: ".",
    },
    roadmap: {
      title: "Roadmap",
      done: "Done",
      next: "Next",
      planned: "Planned",
      phase1: "WASM core — PostgreSQL round-trip",
      phase2: "MySQL / SQLite / SQL Server + warnings",
      phase3: "DBML bidirectional + Tabula DSL",
      phase4: "Diff engine + migration SQL",
      phase5: "WebGL renderer (hundreds of tables)",
      phase6: "Atlas HCL + diagram SVG/PNG/PDF export",
      beyond: "Subject areas, DrawDB import, inline editing, IndexedDB",
    },
    openEditor: "Open the editor →",
    viewGithub: "View on GitHub",
  },
};

export type Messages = typeof en;

export const ja: Messages = {
  lang: { en: "English", ja: "日本語", toggle: "言語" },

  common: {
    confirm: "確認",
    cancel: "キャンセル",
    copied: "コピーしました ✓",
    copyFailed: "クリップボードへのコピーに失敗しました。",
    editorLoading: "エディタを起動中…",
  },

  share: {
    linkTooLarge: "この共有リンクのデータは大きすぎるため、安全のため読み込みを拒否しました。",
  },

  site: {
    nav: {
      home: "ホーム",
      docs: "ドキュメント",
      github: "GitHub",
      openEditor: "エディタを開く",
      menu: "メニュー",
    },
    footer: {
      license: "db-tabula — PolyForm Noncommercial 1.0.0",
      docs: "ドキュメント",
      editor: "エディタ",
      github: "GitHub",
    },
  },

  landing: {
    badge: "SQL · DBML · Atlas HCL · 19 のコード生成ターゲット",
    heroTitle: "スキーマ・アズ・コードとビジュアル ER 設計を、",
    heroTitleAccent: "ブラウザのタブひとつで。",
    heroBody:
      "db-tabula は DDL や DrawDB のエクスポートを正規スキーマモデルへパースし、WebGL の ER 図上で編集でき、スキーマ差分からマイグレーションを生成し、方言ごとに正しい SQL・DBML・Atlas HCL・19 言語の型付きモデルを出力します。情報を失わず、リスクのある変換はすべて警告として表示。Rust + WebAssembly で動作します。同じ Rust コアはネイティブのデスクトップアプリと、スクリプト向けの CLI としても提供されています。",
    openEditor: "エディタを開く →",
    readDocs: "ドキュメントを読む",
    whyKicker: "db-tabula を選ぶ理由",
    whyTitle: "ひとつの中間表現で、あらゆる方言に対応",
    whyBody:
      "方言から方言への直接変換は、気づきにくい形で情報を失います。db-tabula はすべてを単一の型付き IR を経由させるため、変換は予測可能で、そのトレードオフも可視化されます。",
    features: {
      wasm: {
        title: "WASM コア",
        body: "パース・IR 変換・差分・レイアウト・DDL 出力はすべて Web Worker 内の Rust → WebAssembly コアで実行され、UI スレッドをブロックしません。",
      },
      lossless: {
        title: "ロスレス変換",
        body: "すべての方言はひとつの正規 Schema IR を往復します。変換で失われる情報は、明示的な警告として表示されます。",
      },
      webgl: {
        title: "WebGL ER 図",
        body: "PixiJS のキャンバスが数百のテーブルを滑らかに描画。パン・ズーム・ドラッグ、縦/横の自動レイアウト、サブジェクトエリアの色分け、クリックでのインライン編集に対応します。",
      },
      convert: {
        title: "なんでも変換",
        body: "SQL（4 方言）・DBML・Tabula DSL・DrawDB JSON エクスポートをインポートし、SQL・DBML・Atlas HCL・JSON Schema/YAML/Markdown、19 言語の型付きモデルを出力します。",
      },
      diff: {
        title: "差分とエクスポート",
        body: "2 つのスキーマを比較してマイグレーション SQL を生成し、破壊的変更を強調表示。ER 図は SVG・PNG・PDF でエクスポートできます。",
      },
      local: {
        title: "ローカルファースト",
        body: "すべてブラウザ内で動作し、スキーマがページの外に出ることはありません。セッションは IndexedDB に自動保存され、名前付きスナップショットも完全オフラインで保持できます。",
      },
    },
    pipelineKicker: "仕組み",
    pipelineTitle: "パース → IR → 出力",
    pipeline: {
      inputKicker: "入力",
      inputTitle: "DDL・DBML・DSL・DrawDB",
      inputBody:
        "SQL DDL（4 方言）・DBML・Tabula DSL を貼り付けたり、DrawDB JSON エクスポートをインポート、あるいは図上で直接テーブルを編集します。",
      coreKicker: "コア",
      coreTitle: "Schema IR",
      coreBody: "ポータブルな型と元のネイティブ型の両方、さらに警告を備えた正規モデル。",
      outputKicker: "出力",
      outputTitle: "方言に正しい SQL",
      outputBody:
        "対応するどの方言でもクリーンな DDL を出力でき、2 つのスキーマを差分してマイグレーションを生成します。",
    },
    surfacesKicker: "ひとつのコア、3 つのサーフェス",
    surfacesTitle: "同じ Rust スキーマエンジンを、どこでも",
    surfacesBody:
      "パース・IR 変換・差分・方言出力はすべてひとつの Rust エンジンに集約されています。ブラウザは WebAssembly 経由でそこにアクセスし、デスクトップアプリと CLI は直接リンクします — 挙動も警告も同じで、使い方が 3 通りあるだけです。",
    surfaces: {
      web: {
        title: "Web エディタ",
        body: "WebAssembly でブラウザ内に完結して動作します。ビジュアルな ER 編集、スキーマ差分、あらゆるエクスポート形式に対応 — ローカルファーストで、インストール不要です。",
        code: "open the editor",
      },
      desktop: {
        title: "デスクトップアプリ",
        body: "ブラウザも WASM も使わない、ネイティブな純 Rust GUI。パース・変換を行うスキーマスタジオと、BigQuery・Spanner・PostgreSQL・MySQL・SQL Server に対するクエリ/イントロスペクト/check/diff/migrate/sync を行うデータベースクライアントを兼ね備え、破壊的な実行は確認ステップの背後に置かれています。",
        code: "cargo run --release  # apps/desktop/",
      },
      cli: {
        title: "CLI",
        body: "スクリプトや CI 向けの 18 個のサブコマンド。convert・format・lint・schemadiff・analyze は完全オフラインで動作し、sync・migrate・diff・query・csv・export は同じ 5 バックエンドに対して設定ファイル駆動で動作します。",
        code: "db-tabula sync --dry-run",
      },
    },
    mcp: {
      kicker: "MCP",
      title: "Claude / ChatGPT から db-tabula を使う",
      body: "同じスキーマエンジンを MCP サーバとして公開しています。AI アシスタントがスキーマのパース・変換・lint・差分・レビューを代行できます。",
      endpointLabel: "リモート MCP エンドポイント",
      transport: "Streamable HTTP · サインイン不要",
      copy: "コピー",
      copied: "コピーしました",
      tabsLabel: "MCP クライアント",
      hedge: "メニュー名や提供状況はプランによって異なり、今後変わることがあります。",
      remoteLabel: "リモート(インストール不要)",
      localLabel: "ローカル(stdio)",
      localNote: "db-tabula CLI を PATH に置く必要があります(pnpm build:cli)。",
      claudeCode: {
        steps: [
          "ターミナルで下のいずれかのコマンドを実行します。",
          "Claude Code を起動し、/mcp に db-tabula が表示されることを確認します。",
        ],
      },
      claudeDesktop: {
        steps: [
          "設定 → 開発者 → 構成を編集 を開きます。",
          "下の db-tabula の項目を追加します(command のパスは db-tabula バイナリの場所に置き換えてください)。",
          "Claude Desktop を再起動します。",
        ],
      },
      claudeAi: {
        steps: [
          "設定 → コネクタ を開きます。",
          "「カスタムコネクタを追加」を選びます。",
          "上のエンドポイント URL を貼り付けます。認証は不要です。",
        ],
      },
      chatgpt: {
        steps: [
          "設定 → コネクタ(Apps)で開発者モードを有効にします。",
          "新しいコネクタとして MCP サーバを追加し、上のエンドポイント URL を貼り付けます。",
          "認証は「なし」にします。",
        ],
      },
      canDoTitle: "AI にできること",
      tools: {
        title: "10 個のツール",
        body: "パース、変換(SQL / DBML / Atlas HCL など)、lint、破壊的変更の警告つきでマイグレーション SQL を出す差分、レビュー要約、リレーション推定、SQL 整形。",
      },
      knowledge: {
        title: "設計レビューの知識ストア",
        body: "8 トピック・ID つき 162 ルール: 正規化、インデックス、スケーリング、耐障害性、データ整合性、方言ノート、アンチパターン、チェックリスト。",
      },
      prompt: {
        title: "review_schema_design プロンプト",
        body: "スキーマ設計の構造的なレビューを AI アシスタントに進めさせる、用意済みのプロンプトです。",
      },
      exampleLabel: "こう頼んでみてください",
      examplePrompt: "review_schema_design でこの DDL をスケーリングと耐障害性の観点でレビューして",
      footnote: "読み取り専用でステートレス。データベースへの接続は行わず、何も保存しません。",
    },
    ctaTitle: "次の 1 分でスキーマを変換",
    ctaBody:
      "サインアップもインストールも不要。ブラウザで動作します。DDL を貼り付けて、往復変換を体験してください。",
    mock: {
      file: "db-tabula — schema.sql",
      pgIn: "# PostgreSQL 入力",
      mysqlOut: "MySQL 出力",
      warnings: "警告 2 件 — uuid → char(36)、timestamptz はタイムゾーンを失います",
    },
  },

  header: {
    studio: "スキーマスタジオ",
    menu: "メニュー",
    tables: (n: number) => `テーブル ${n} 件`,
    enums: (n: number) => `enum ${n} 件`,
    warnings: (n: number) => `警告 ${n} 件`,
    save: "保存",
    saveTitle: "現在の入力を名前付きスナップショットとして保存",
    snapshots: (n: number) => `スナップショット (${n})`,
    noSnapshots: "スナップショットなし",
    load: "読み込み",
    delete: "削除",
    snapshotSelectTitle: "保存したスナップショットを読み込み/削除",
    savePrompt: "スナップショット名:",
    lastSaved: (time: string) => `✓ ${time} 保存`,
    deleteConfirmTitle: "スナップショットを削除しますか?",
    deleteConfirm: (name: string) => `スナップショット「${name}」を削除しますか?`,
    open: "開く",
    import: "インポート",
    importTitle: "DrawDB / Prisma スキーマをインポート",
    connect: "接続",
    connectTitle: "データベースに接続 / URL からスキーマを取得",
    templates: "テンプレート",
    templatesTitle: "スターター スキーマ テンプレートを閲覧",
    share: "共有",
    shareTitle: "このスキーマの共有リンクをコピー",
    shareCopied: "コピー済 ✓",
    shareCopyManual: "この共有リンクをコピー:",
    parse: "パース",
    parsing: "パース中…",
  },

  dbConnect: {
    title: "データベースに接続",
    close: "閉じる",
    tabUrl: "リモート URL",
    tabIntrospect: "イントロスペクションクエリ",
    urlHint:
      "DDL SQL を返す任意の HTTP エンドポイントを指定してください。ローカルの pg_dump プロキシやスキーマ API など。レスポンスはエディタに直接読み込まれます。このオリジンを許可(CORS)していないエンドポイントは、ブラウザにリクエストをブロックされます。",
    urlLabel: "エンドポイント URL",
    dialectLabel: "方言",
    authLabel: "Authorization ヘッダー",
    fetchButton: "取得して読み込む",
    fetching: "取得中…",
    cancel: "キャンセル",
    proxyNote:
      "手頃なエンドポイントがない場合は、スキーマをファイルにダンプしてローカルで配信してください。例: pg_dump --schema-only mydb > schema.sql && npx serve --cors .",
    parseError: (msg: string) => `取得には成功しましたが、パースに失敗しました: ${msg}`,
    introspectHint:
      "データベースを選択してイントロスペクションコマンドをコピーし、ターミナルで実行して出力をエディタに貼り付けてください。",
    copyQuery: "コマンドをコピー",
    queryCopied: "コピー済 ✓",
  },

  templates: {
    title: "テンプレート ライブラリ",
    hint: "スターター スキーマを選んでエディタに読み込みます。",
    close: "閉じる",
    all: "すべて",
    use: "このテンプレートを使用",
    selectHint: "テンプレートを選択するとSQLをプレビューできます。",
    noResults: "このカテゴリにテンプレートはありません。",
  },

  importDialog: {
    title: "スキーマをインポート",
    close: "閉じる",
    hint: "DrawDB JSON・Prisma スキーマ・Atlas HCL を貼り付けるか、ファイル(.json/.ddb/.prisma/.hcl)を選択してください。形式は自動判定されます。",
    auto: "自動判定",
    chooseFile: "ファイルを選択…",
    placeholder: "DrawDB JSON・Prisma スキーマ・Atlas HCL をここに貼り付け…",
    cancel: "キャンセル",
    import: "インポート",
  },

  editor: {
    erDiagram: "ER 図",
    list: "リスト",
    diff: "差分",
    review: "レビュー",
    ai: "AI",
    core: "Rust · WASM コア",
  },

  sqlEditor: {
    input: "SQL 入力",
    hint: "⌘↵ でパース",
    modeSql: "SQL",
    modeDbml: "DBML",
    format: "整形",
    formatTitle: "SQL を整形 (⇧⌥F)",
    formatUnavailable: "整形は SQL 方言でのみ利用できます",
  },

  dbmlEditor: {
    title: "DBML",
    hint: "DBML を編集すると SQL に自動反映",
    syncing: "同期中…",
    parseFirst: "スキーマをパースして DBML を表示",
  },

  exportPanel: {
    convertTo: "変換先",
    export: "エクスポート",
    warnings: (n: number) => `⚠ 警告 ${n} 件`,
    diagram: "図",
    diagramTitle: (kind: string) => `ER 図を ${kind} でエクスポート`,
    copy: "コピー",
    copyTitle: "クリップボードにコピー",
    parseFirst: "まずスキーマをパースしてください",
    clickExport: "エクスポートを押して変換",
  },

  diffPanel: {
    title: "差分 → マイグレーション",
    compare: "比較",
    destructive: (n: number) => `⚠ 破壊的 ${n} 件`,
    destructiveLabel: "破壊的",
    copySql: "SQL をコピー",
    copySqlTitle: "マイグレーション SQL をコピー",
    downloadSql: "↓ .sql をダウンロード",
    downloadSqlTitle: "マイグレーション SQL をファイルとしてダウンロード",
    loadSnapshot: "スナップショットから読み込む…",
    loadFile: ".sql ファイルを読み込む…",
    targetLabel: "ターゲットスキーマ（移行先の SQL）",
    targetPlaceholder: "目標状態の SQL をここに貼り付けて「比較」を押してください…",
    empty: "ターゲット SQL を貼り付けて「比較」を押してください",
    identical: "✓ スキーマは同一です",
    history: "履歴",
    historyTitle: "マイグレーション履歴を表示/非表示",
    historyEmpty: "保存したマイグレーションはありません。",
    historySave: "履歴に保存",
    historySaveTitle: "このマイグレーション SQL を履歴に保存",
    historySaveConfirm: "保存",
    historyNamePlaceholder: "マイグレーション名…",
    historySaved: "✓ 保存しました",
    historyDelete: "このマイグレーションを削除",
    historyDeleteConfirmTitle: "マイグレーションを削除しますか?",
    historyDeleteConfirmBody: (name: string) =>
      `マイグレーション履歴から「${name}」を削除しますか? この操作は取り消せません。`,
    historyOps: (n: number) => `${n} 操作`,
    historyDestructive: (n: number) => `破壊的 ${n} 件`,
    historyCopy: "コピー",
    historyCopied: "✓ コピー済",
  },

  reviewPanel: {
    title: "レビュー",
    errors: (n: number) => `${n} ✕`,
    warnings: (n: number) => `${n} ⚠`,
    infos: (n: number) => `${n} ℹ`,
    rules: "ルール",
    rulesIntro:
      "ルールの有効化・重大度・オプションを設定できます。変更は自動保存され、即座に再レビューされます。",
    reset: "デフォルトに戻す",
    parseFirst: "レビューするにはスキーマをパースしてください",
    running: "レビュー中…",
    clean: "✓ 問題は見つかりませんでした",
    severity: { error: "エラー", warning: "警告", info: "情報" },
  },

  relations: {
    title: "未宣言のリレーション",
    intro:
      "カラム名と型からは参照に見えるのに、外部キーとして宣言されていないものです。追加すると強制しない参照として記録されます(図とドキュメントには反映、制約としては出力しません)。",
    none: "未宣言のリレーションは見つかりませんでした",
    running: "未宣言のリレーションを探しています…",
    confidence: { high: "高", medium: "中", low: "低" },
    add: "追加",
    addTitle: "この参照をスキーマに追加して再パース",
    copy: "コピー",
    copied: "コピー済み",
    copyTitle: "この行をコピー(手動で配置してください)",
    evidence: {
      namesTable: (stem: string) => `名前が「${stem}」を指す`,
      namesTableWithRole: (role: string, stem: string) => `名前が「${stem}」を指す(${role} として)`,
      sameNameAsKey: "参照先キーと同名",
      parentOfSameTable: "同じテーブルの親",
      namesTablePrefix: (stem: string) => `テーブル名が「${stem}」で始まる`,
      matchesConvention: (n: number) => `既存の参照 ${n} 件と同じ命名`,
      breaksConvention: (n: number) => `既存の参照 ${n} 件と異なる命名`,
      sameType: "型が一致",
      compatibleType: "互換な型",
      targetIsPrimaryKey: "参照先は主キー",
      targetIsUnique: "参照先は一意",
      indexed: "インデックスあり",
      ambiguous: (n: number) => `曖昧: ${n} テーブルが該当`,
      valuesContained: (n: number) => `${n} 種類の値がすべて参照先に存在`,
      referenceLikeName: "参照らしい名前",
      fewValues: (n: number) => `値が ${n} 種類しかない`,
    },
  },
  declareRefs: {
    title: "外部キーとして宣言",
    intro: (n: number) =>
      `強制していない参照が ${n} 件あります。このマイグレーションで実際の制約にします。先にデータが満たしているか確認してください(CLI の \`relations --verify\` で確認できます)。`,
    dialect: "データベース",
    generate: "マイグレーションを作成",
    copy: "SQL をコピー",
    copied: "コピー済み",
    sqlite:
      "SQLite は既存テーブルに制約を追加できません。REFERENCES 句付きでテーブルを作り直す必要があります。",
  },

  aiPanel: {
    title: "AI",
    generate: "生成",
    review: "レビュー",
    settings: "設定",
    settingsIntro:
      "バックエンドを選択します。Claude キーはブラウザ外に出ず、ローカルモデルは完全オフラインで動作します。",
    provider: "プロバイダ",
    apiKey: "Anthropic API キー",
    model: "モデル",
    baseUrl: "ベース URL",
    keyNote: "ローカル保存され、api.anthropic.com にのみ送信されます。",
    localNote:
      "OpenAI 互換エンドポイント(Ollama、LM Studio 等)。このオリジンを許可(CORS)する必要があります。",
    browserModel: "ブラウザ内モデル",
    browserNoWebGpu:
      "このブラウザでは WebGPU を利用できません。最新の Chrome や Edge など WebGPU 対応ブラウザをお使いください。",
    browserChecking: "WebGPU 対応を確認中…",
    browserWebGpuOk: "WebGPU 利用可能",
    browserSize: (mb: number) =>
      `初回のみ約 ${mb} MB をダウンロードします(ブラウザにキャッシュされます)。shader-f16 非対応の GPU ではより大きな q4 版(約 10〜15% 増)をダウンロードします。`,
    localPresetsLabel: "おすすめの Ollama モデル",
    localPullHint: (id: string) => `事前に \`ollama pull ${id}\` を実行してください。`,
    browserDownload: "モデルをダウンロードして読み込む",
    browserReload: "モデルを読み込む",
    browserDownloading: "ダウンロード中…",
    browserReady: "モデルを読み込み済みです。",
    browserError: (msg: string) => `モデルの読み込みに失敗しました: ${msg}`,
    browserPrivacy:
      "お使いの GPU 上でローカル実行されます。スキーマがブラウザの外に出ることはありません。ボタンを押すまで何もダウンロードされません。",
    clearKey: "キーを削除",
    clearKeyTitle: "このブラウザに保存された Anthropic API キーを削除",
    promptPlaceholder: (dialect: string) =>
      `生成したいスキーマを ${dialect} DDL 向けに記述 — 例:「ブログ用の users, posts, comments」`,
    chat: "チャット",
    running: "実行中…",
    progressPrefill: (tokens: number, sec: string) =>
      `プロンプトを処理中… ${tokens} トークン · ${sec} 秒`,
    progressGenerating: (tokens: number, tps: string, sec: string) =>
      `生成中 · ${tokens} トークン · ${tps} tok/s · ${sec} 秒`,
    progressChunk: (index: number, total: number) => `チャンク ${index}/${total}`,
    progressThinking: "思考中…",
    resultEditableHint: "編集できます(適用・コピーは編集後の内容を使います)",
    cancel: "キャンセル",
    apply: "エディタに反映",
    copy: "コピー",
    send: "送信",
    clear: "クリア",
    generateHint: "上にスキーマを記述して「生成」を押してください。",
    reviewHint: "スキーマをパースしてから「レビュー」で AI の設計フィードバックを取得します。",
    chatHint: "現在のスキーマについて何でも質問できます — 正規化・インデックス・命名など。",
    chatPlaceholder: "スキーマについて質問… (Enter で送信)",
    reviewCategories: {
      naming: "命名",
      normalization: "正規化",
      relationship: "リレーション",
      type: "型",
      index: "インデックス",
      constraint: "制約",
      other: "その他",
    },
    reviewEmpty: "ルールチェックの結果に加えて、モデルからの指摘はありませんでした。",
    reviewRawNote:
      "モデルの回答を構造化された指摘として読み取れなかったため、生のテキストを表示しています。",
  },

  schemaViewer: {
    schema: "スキーマ",
    searchPlaceholder: "テーブル・Enum を絞り込む…",
    searchCount: (n: number) => `${n} 件一致`,
    noResults: "一致するテーブルまたは Enum がありません",
    relations: (n: number) => `リレーション ${n} 件`,
    enums: "Enum",
    tables: "テーブル",
    emptyTitle: "DDL をパースするとスキーマが表示されます",
    emptyHint: "エディタで ⌘↵ を押してパース",
    warnings: (n: number) => `警告 (${n})`,
  },

  tableCard: {
    table: "TABLE",
    cols: (n: number) => `${n} カラム`,
    fk: (n: number) => `FK ${n}`,
    pkTitle: "主キー",
    fkTitle: "外部キー",
    notNull: "NOT NULL",
    autoIncrement: "自動採番",
    unique: (n: number) => `ユニーク ${n}`,
    index: (n: number) => `インデックス ${n}`,
    pii: "PII",
    togglePii: "PII フラグを切り替え",
  },

  erDiagram: {
    fit: "全体表示",
    fitTitle: "図をビューに合わせる",
    layoutVertical: "縦",
    layoutHorizontal: "横",
    layoutTitle: "レイアウトの向きを切り替え",
    layoutV: "縦",
    layoutH: "横",
    layoutVerticalTitle: "テーブルを上から下に並べる",
    layoutHorizontalTitle: "テーブルを左から右に並べる",
    rearrange: "再配置",
    rearrangeTitle: "現在の向きで自動レイアウトを再実行",
    notationTitle: "コネクタ両端に描くリレーションシップ記法",
    notation: { crowsfoot: "IE", uml: "UML", none: "なし" },
    comments: "コメント",
    commentsTitle: "テーブル/カラムのコメントを図中に表示",
    groupByArea: "エリア",
    groupByAreaTitle: "サブジェクトエリアごとにまとめて配置",
    groupByAreaNone: "サブジェクトエリアを定義するとエリア単位で配置できます",
    colorClear: "既定",
    connect: "接続",
    connectOn: "接続中…",
    connectTitle: "接続を描く: あるテーブルから別のテーブルへドラッグ",
    connectHint: "テーブルの辺から別テーブルへドラッグで接続 · ✕ で削除",
    edit: "編集",
    editTitle: "このテーブルを編集",
    empty: "スキーマをパースすると ER 図が表示されます",
    controls:
      "スクロールでズーム · ドラッグでパン · テーブルをドラッグで移動 · クリックで選択 · 端点ドラッグで接続位置を変更",
    fkFrom: "元",
    fkTo: "先",
    fkOnDelete: "削除時",
    fkOnUpdate: "更新時",
    fkClose: "×",
  },

  subjectArea: {
    title: "サブジェクトエリア",
    add: "エリアを追加",
    namePlaceholder: "エリア名",
    delete: "削除",
    deleteConfirmTitle: "エリアを削除しますか?",
    deleteConfirmBody: (name: string) =>
      `エリア「${name}」を削除しますか? テーブル自体は残り、グループ化のみ解除されます。`,
    addTable: "テーブルを追加…",
    removeTable: "×",
    empty: "エリアがありません — 追加するとテーブルを色でグループ化できます。",
    unassigned: "エリア未割り当て",
  },

  tableEditor: {
    title: "テーブルを編集",
    close: "閉じる",
    tableName: "テーブル名",
    tableComment: "テーブルコメント",
    tableCommentPlaceholder: "説明（任意）…",
    name: "名前",
    type: "型",
    nullable: "N",
    nullableTitle: "NULL 許可",
    pk: "PK",
    pkTitle: "主キー",
    removeColumn: "カラムを削除",
    addColumn: "+ カラムを追加",
    columnCommentPlaceholder: "カラムコメント…",
    apply: "適用",
    cancel: "キャンセル",
    note: "SQL エディタへ書き戻します",
  },

  error: {
    title: "問題が発生しました",
    body: "予期しないエラーが発生し、表示を停止しました。詳細は以下とブラウザのコンソールに表示されています。",
    reload: "再読み込み",
    tryAgain: "再試行",
  },

  toaster: {
    notifications: "通知",
    dismiss: "通知を閉じる",
  },

  offline: {
    banner:
      "オフラインです — ローカル編集は動作しますが、共有と AI 機能にはネットワーク接続が必要です。",
  },

  docs: {
    eyebrow: "ドキュメント",
    title: "db-tabula — Web ER 設計ツール",
    intro:
      "ブラウザで動作する、スキーマ・アズ・コード兼ビジュアル ER 設計ツール。DDL をインポートし、スキーマを編集し、方言に正しい SQL を出力します。すべてはひとつの正規中間表現を経由し、Rust + WebAssembly コアで動作します。",
    toc: {
      overview: "概要",
      quickStart: "クイックスタート",
      architecture: "アーキテクチャ",
      dialects: "対応方言",
      desktop: "デスクトップアプリ",
      cli: "CLI",
      typeMapping: "型マッピング",
      roadmap: "ロードマップ",
    },
    overview: {
      title: "概要",
      p1: "db-tabula はデータベーススキーマを単一の型付きモデル（Schema IR）として扱い、すべてのインポートとエクスポートをこれを経由させます。ある方言を別の方言へ直接変換するのではなく、ソースを IR にパースし、IR からターゲットを出力します。",
      p2: "各カラムは正規型（変換に使用）と元のネイティブ型（ソース方言を正確に復元するために使用）の両方を保持します。変換がロスレスにならない場合 — 例えばネイティブの UUID 型を持たないバックエンドでの UUID — IR は情報を黙って捨てるのではなく、警告を記録します。",
    },
    quickStart: {
      title: "クイックスタート",
      browser: "ブラウザで",
      step1Pre: "",
      step1Link: "エディタ",
      step1Post: "を開き、左ペインに DDL を貼り付けます。",
      step2: "スキーマ・リレーション・警告が右側に表示されます。",
      step3: "エクスポートパネルでターゲット方言を選ぶと、変換済み SQL が出力されます。",
      local: "ローカルで実行",
    },
    architecture: {
      title: "アーキテクチャ",
      p1: "UI がコアを直接呼ぶことはありません。React の状態（Zustand）が Comlink 経由で Web Worker と通信し、Worker が WASM モジュールをホストします。そのため大規模スキーマのパースでも描画がブロックされません。",
      b1: "IR が唯一の信頼できる情報源 — 方言から方言への直接経路はありません。",
      b2: "WASM 呼び出しは粗粒度: カラムごとではなく parse_sql(text) を 1 回。",
      b3: "ロスのある変換は黙って失敗せず、必ず警告を付与します。",
    },
    dialects: {
      title: "対応方言",
      colDialect: "方言",
      colStatus: "状態",
      colNotes: "備考",
      available: "利用可能",
      planned: "予定",
      notes: {
        postgres: "リファレンス方言 — 完全ラウンドトリップ",
        mysql: "AUTO_INCREMENT、ENGINE オプション、unsigned 整数",
        sqlite: "型アフィニティをネイティブ型に保持",
        mssql: "IDENTITY、NVARCHAR、DATETIMEOFFSET",
        dbml: "双方向、TableGroup ↔ サブジェクトエリア対応",
        atlas: "スキーマ・アズ・コード出力（テーブル・FK・チェック）",
        tabula: "簡潔な記述用 DSL — SQL とラウンドトリップ",
      },
    },
    desktop: {
      title: "デスクトップアプリ",
      p1: "db-tabula-gui は iced で構築された、ネイティブな純 Rust のデスクトップアプリケーションです — ブラウザも WebAssembly も使いません。Web アプリと CLI を支えているのと同じ Rust クレートを 1 つのバイナリに直接リンクし、ひとつのウィンドウの中でスキーマ「Studio」とデータベース「Database」の 2 つの領域を統合しています。",
      p2: "ブラウザのタブではなくスタンドアロンのアプリとして db-tabula を使いたい人や、CLI の設定ファイル駆動のデータベース操作をビジュアルな UI で行いたい人向けです。破壊的な操作の前には確認ステップも用意されています。",
      studioTitle: "Studio",
      studioB1:
        "SQL・DBML・Tabula DSL をパースし、方言間でロスレスに変換します — Web アプリが WebAssembly 経由で駆動しているのと同じスキーマエンジン(core-wasm)を使用します。",
      studioB2: "パースされたスキーマ(テーブル・カラム・キー・リレーション)を閲覧できます。",
      studioB3:
        "SQL Server / MySQL / PostgreSQL / SQLite、DBML、Atlas HCL を含む方言間で変換・エクスポートできます。",
      studioB4:
        "変換時の警告はインラインで表示され、それぞれ重大度(エラー / 警告 / 情報)でラベル付けされます。",
      studioB5:
        "SQL 入力をその場で整形できます(CLI の format コマンドを内蔵)。スキーマの読み込み/保存はネイティブのファイルダイアログで行えます。",
      ergonomics:
        "Ctrl+Enter(macOS では Cmd+Enter)で主要アクション — Studio ではパース、Database では実行 — が走り、Escape で確認ダイアログを閉じられます。パース後に入力を編集すると、再パースするまで結果が古いことを示すマークが表示されます。",
      dbTitle: "Database",
      dbB1: "CLI と同じ設定ファイル駆動の操作 — query・スキーマイントロスペクション・check・diff・migrate・sync — を BigQuery・Spanner・PostgreSQL・MySQL・SQL Server に対して実行できます。",
      dbB2: "db-tabula.toml 設定を指定するか、保存済み接続に対してその場で実行できます。",
      dbB3: "結果はテーブル(クエリの場合は CSV/JSON も選択可)として表示され、CLI の出力形式と一致します。",
      confirmTitle: "破壊的な実行には確認が必要です",
      confirmBody:
        "マイグレーションの適用や sync の書き込みは、明示的な確認ステップの背後に置かれています — 確認するまで実行されず、CLI の「デフォルトは dry-run」という姿勢を踏襲しています。",
      buildTitle: "ビルドと実行",
    },
    cli: {
      title: "CLI",
      intro:
        "db-tabula は clap で構築された、スクリプト向けのコマンドラインツール(db-tabula バイナリ)でもあります。ほとんどのサブコマンドは TOML 設定(デフォルト db-tabula.toml)を読み込みますが、convert・format・lint・schemadiff はデータベースも設定も不要で完全オフラインに動作します。",
      colCommand: "コマンド",
      colPurpose: "概要",
      subcommands: {
        schema:
          "sink テーブルの設計(カラム・型・キー)をイントロスペクトします。CREATE TABLE DDL として出力することもできます。",
        migrate:
          "config の [schema] 設計に sink テーブルを近づける DDL を計画し、任意で適用します。",
        sync: "config ファイルで定義された sync を source から sink へ実行します。",
        check:
          "プリフライト: source/sink への接続性と、sink テーブルが sync 可能な状態かを検証します。",
        diff: "宣言された [schema] 設計と、実際の sink テーブルとのスキーマドリフトを報告します。",
        query:
          "SQL クエリを実行し、結果セットをテーブル・CSV・JSON のいずれかで出力します(--limit で表示行数を制限)。",
        tables: "バックエンドから見えるテーブルを 1 行に 1 つずつ一覧します。",
        explain: "単一の SQL 文に対するデータベースの実行計画を表示します。",
        lint: "スキーマファイルをコアの設計ルールでレビューします(オフライン)。エラー所見があれば非ゼロ終了(--strict で警告も失敗扱い)し、CI に組み込めます。",
        schemadiff:
          "2 つのスキーマファイル(old → new)をオフラインで diff し、マイグレーション SQL を出力します。破壊的変更の警告と --fail-on-destructive の CI ゲート付きです。",
        sqlgen:
          "実テーブルのイントロスペクト結果から SELECT/INSERT/UPDATE/DELETE/COUNT の SQL テンプレートを生成します。",
        history:
          "記録されたクエリ履歴を表示・削除します。デスクトップアプリの History パネルと同じファイルを読みます。",
        analyze:
          "SQL クエリログを、合計時間でランク付けしたクエリクラスにダイジェストします(オフライン)。--schema を指定すると、不足しているインデックスの提案と未使用インデックスの検出も行います。--format json でツール連携も可能です。",
        csv: "CSV ファイルから、テーブル設計に基づいて型付けされた INSERT/UPSERT SQL を生成します。",
        export: "source からクエリまたはテーブルを CSV へストリーミングでエクスポートします。",
        conn: "-C/--connection で指定できる、保存済み接続プロファイルを管理します。",
        convert:
          "SQL・DBML・Atlas HCL・ドキュメント・ソースコードなど、方言間でスキーマを変換します(完全オフライン)。",
        format: "ファイルまたは標準入力から読み込んだ SQL を整形して出力します。",
      },
      configTitle: "設定ファイル: db-tabula.toml",
      configIntro:
        "ほとんどのサブコマンドは最大 4 つのセクションを持つ TOML 設定を読み込みます。[source] と [sink] はそれぞれ type によるタグ付き共用体です(bigquery / spanner / postgres / mysql / sqlserver — BigQuery は UPSERT 先を持たないため source 専用)。[sync] と [schema] は省略可能です。",
      configSourceNote:
        "[source] は type(bigquery・spanner・postgres・mysql・sqlserver のいずれか)でバックエンドを選び、その結果セットが入力行になる query を持ちます。",
      configSinkNote:
        "[sink] も同じタグ付き構造です — spanner・postgres・mysql・sqlserver のいずれか(BigQuery は UPSERT 先を持たないため sink にはなれません)に加え、UPSERT 先の table を持ちます。",
      configSyncNote:
        "[sync] は省略可能: batch_size(コミット/バッチあたりの行数、デフォルト 500)と prune(source の結果セットに存在しない target 行を削除、デフォルト false)。",
      configSchemaNote:
        "[schema] も省略可能で、migrate と diff が使う目標のテーブル設計です。カラムの型は Spanner 構文(INT64、STRING(MAX) など)で記述し、実際の sink の方言へレンダリングされます。table は省略すると sink の table になります。",
      connTitle: "保存済み接続",
      connIntro:
        "conn add/list/show/remove は、完全な設定ファイルを書かずに -C/--connection(schema・query・export で使用)でその場で指定できる、名前付きバックエンドを管理します。接続には接続に必要な情報のみを保持し、query や table はコマンドごとに指定します。",
      connStorage:
        "保存済み接続は $DB_TABULA_CONNECTIONS、なければ $XDG_CONFIG_HOME/db-tabula/connections.toml(デフォルトは ~/.config/db-tabula/connections.toml)に TOML として保存されます。パスワードは暗号化されます(Windows ではサインイン中のユーザー用に、macOS と Linux では OS のキーチェーンにある鍵で、サーバーやコンテナでは $DB_TABULA_SECRET_KEY の鍵で)。conn list / conn show の出力ではシークレットがマスクされます。",
      examplesTitle: "使用例",
      flagsTitle: "グローバルフラグ",
      flagsBody:
        "-v/--verbose(繰り返し指定可: -v で info、-vv で debug、-vvv で trace)、-q/--quiet(エラーのみ、--verbose とは併用不可)、--no-color(色出力を無効化)は、すべてのサブコマンドに適用されます。",
    },
    typeMapping: {
      title: "型マッピング",
      bodyPre: "正規 ⇄ ネイティブのマップから代表的な行を抜粋しています。",
      bodyMid: " は警告を伴うロスのある変換を表します。完全な表は ",
      bodyPost: " にあります。",
    },
    roadmap: {
      title: "ロードマップ",
      done: "完了",
      next: "次",
      planned: "予定",
      phase1: "WASM コア — PostgreSQL ラウンドトリップ",
      phase2: "MySQL / SQLite / SQL Server + 警告",
      phase3: "DBML 双方向 + Tabula DSL",
      phase4: "差分エンジン + マイグレーション SQL",
      phase5: "WebGL レンダラ（数百テーブル規模）",
      phase6: "Atlas HCL + 図の SVG/PNG/PDF エクスポート",
      beyond: "サブジェクトエリア、DrawDB インポート、インライン編集、IndexedDB",
    },
    openEditor: "エディタを開く →",
    viewGithub: "GitHub で見る",
  },
};
