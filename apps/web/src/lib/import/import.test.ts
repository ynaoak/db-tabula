import { describe, expect, it } from "vitest";
import { importAtlasHcl } from "./atlas-hcl";
import { importDrawdb } from "./drawdb";
import { detectFormat, importText } from "./index";
import { importPrisma } from "./prisma";

describe("detectFormat", () => {
  it("detects DrawDB JSON by its tables array", () => {
    expect(detectFormat('{"tables":[{"name":"t","fields":[]}]}')).toBe("drawdb");
  });
  it("detects a Prisma schema by model/datasource blocks", () => {
    expect(detectFormat("model User {\n id Int @id\n}")).toBe("prisma");
    expect(detectFormat('datasource db { provider = "postgresql" }')).toBe("prisma");
  });
  it("returns null for unrecognised input", () => {
    expect(detectFormat("SELECT 1;")).toBeNull();
  });
});

describe("importDrawdb", () => {
  const doc = JSON.stringify({
    database: "postgresql",
    tables: [
      {
        id: 0,
        name: "users",
        fields: [
          { name: "id", type: "INT", primary: true, notNull: true },
          { name: "email", type: "VARCHAR", size: 255, notNull: true, unique: true },
        ],
        indices: [{ name: "idx_users_email", fields: ["email"], unique: true }],
      },
      {
        id: 1,
        name: "posts",
        fields: [
          { name: "id", type: "INT", primary: true, notNull: true },
          { name: "author_id", type: "INT", notNull: true },
        ],
      },
    ],
    relationships: [
      {
        name: "fk_posts_author",
        startTableId: 1,
        startFieldId: 1,
        endTableId: 0,
        endFieldId: 0,
        deleteConstraint: "Cascade",
      },
    ],
    enums: [],
  });

  it("emits CREATE TABLE for each table with PK and column types", () => {
    const { sql, dialect } = importDrawdb(doc);
    expect(dialect).toBe("postgres");
    expect(sql).toContain('CREATE TABLE "users"');
    expect(sql).toContain('"email" VARCHAR(255) NOT NULL UNIQUE');
    expect(sql).toContain('PRIMARY KEY ("id")');
  });

  it("emits a unique index and a foreign key with ON DELETE", () => {
    const { sql } = importDrawdb(doc);
    expect(sql).toContain('CREATE UNIQUE INDEX "idx_users_email" ON "users" ("email")');
    expect(sql).toMatch(/ALTER TABLE "posts" ADD CONSTRAINT "fk_posts_author"/);
    expect(sql).toContain('FOREIGN KEY ("author_id") REFERENCES "users" ("id")');
    expect(sql).toContain("ON DELETE CASCADE");
  });

  it("rejects non-DrawDB JSON", () => {
    expect(() => importDrawdb('{"foo":1}')).toThrow();
    expect(() => importDrawdb("not json")).toThrow();
  });

  it("maps increment to SERIAL on PostgreSQL", () => {
    const { sql } = importDrawdb(
      JSON.stringify({
        database: "postgresql",
        tables: [
          { name: "t", fields: [{ name: "id", type: "INT", primary: true, increment: true }] },
        ],
      }),
    );
    expect(sql).toContain('"id" SERIAL');
  });

  it("maps BIGINT increment to BIGSERIAL on PostgreSQL", () => {
    const { sql } = importDrawdb(
      JSON.stringify({
        database: "postgresql",
        tables: [
          { name: "t", fields: [{ name: "id", type: "BIGINT", primary: true, increment: true }] },
        ],
      }),
    );
    expect(sql).toContain('"id" BIGSERIAL');
  });

  it("maps increment to AUTO_INCREMENT on MySQL", () => {
    const { sql } = importDrawdb(
      JSON.stringify({
        database: "mysql",
        tables: [
          { name: "t", fields: [{ name: "id", type: "INT", primary: true, increment: true }] },
        ],
      }),
    );
    expect(sql).toContain('"id" INT NOT NULL AUTO_INCREMENT');
  });

  it("maps increment to IDENTITY(1,1) on SQL Server", () => {
    const { sql } = importDrawdb(
      JSON.stringify({
        database: "mssql",
        tables: [
          { name: "t", fields: [{ name: "id", type: "INT", primary: true, increment: true }] },
        ],
      }),
    );
    expect(sql).toContain('"id" INT IDENTITY(1,1)');
  });

  it("emits PostgreSQL enum types from the enums array", () => {
    const { sql } = importDrawdb(
      JSON.stringify({
        database: "postgresql",
        tables: [{ name: "t", fields: [{ name: "s", type: "TEXT" }] }],
        enums: [{ name: "status", values: ["active", "inactive"] }],
      }),
    );
    expect(sql).toContain(`CREATE TYPE "status" AS ENUM ('active', 'inactive')`);
  });

  it("converts enum types to CHECK constraints on MySQL", () => {
    const { sql } = importDrawdb(
      JSON.stringify({
        database: "mysql",
        tables: [
          { name: "t", fields: [{ name: "role", type: "ENUM", values: ["admin", "user"] }] },
        ],
        enums: [],
      }),
    );
    expect(sql).toContain(`CHECK ("role" IN ('admin', 'user'))`);
  });

  it("emits named enum CHECK constraints on non-PG dialects", () => {
    const { sql } = importDrawdb(
      JSON.stringify({
        database: "mysql",
        tables: [{ name: "t", fields: [{ name: "s", type: "status" }] }],
        enums: [{ name: "status", values: ["active", "inactive"] }],
      }),
    );
    expect(sql).toContain(`CHECK ("s" IN ('active', 'inactive'))`);
  });

  it("emits CHECK constraint from field.check", () => {
    const { sql } = importDrawdb(
      JSON.stringify({
        database: "postgresql",
        tables: [{ name: "t", fields: [{ name: "age", type: "INT", check: "age > 0" }] }],
      }),
    );
    expect(sql).toContain("CHECK (age > 0)");
  });

  it("includes table comment as a SQL comment above CREATE TABLE", () => {
    const { sql } = importDrawdb(
      JSON.stringify({
        database: "postgresql",
        tables: [{ name: "t", comment: "stores users", fields: [{ name: "id", type: "INT" }] }],
      }),
    );
    expect(sql).toContain("-- stores users");
    expect(sql).toMatch(/-- stores users\n.*CREATE TABLE/s);
  });

  it("handles enums with object-shaped values ({ name: string }[])", () => {
    const { sql } = importDrawdb(
      JSON.stringify({
        database: "postgresql",
        tables: [{ name: "t", fields: [{ name: "x", type: "TEXT" }] }],
        enums: [{ name: "role", values: [{ name: "ADMIN" }, { name: "USER" }] }],
      }),
    );
    expect(sql).toContain(`CREATE TYPE "role" AS ENUM ('ADMIN', 'USER')`);
  });

  it("detects sqlserver as mssql dialect", () => {
    const { dialect } = importDrawdb(
      JSON.stringify({
        database: "sqlserver",
        tables: [{ name: "t", fields: [{ name: "id", type: "INT" }] }],
      }),
    );
    expect(dialect).toBe("mssql");
  });
});

describe("importPrisma", () => {
  const schema = `
datasource db { provider = "postgresql" }

enum Role {
  ADMIN
  USER
}

model User {
  id    Int    @id @default(autoincrement())
  email String @unique
  name  String?
  role  Role   @default(USER)
  posts Post[]
}

model Post {
  id       Int    @id @default(autoincrement())
  title    String
  author   User   @relation(fields: [authorId], references: [id], onDelete: Cascade)
  authorId Int
  @@index([authorId])
}
`;

  it("selects the dialect from the datasource provider", () => {
    expect(importPrisma(schema).dialect).toBe("postgres");
    expect(
      importPrisma('datasource db { provider = "mysql" }\nmodel A { id Int @id }').dialect,
    ).toBe("mysql");
  });

  it("maps @id @default(autoincrement()) to SERIAL and scalar types", () => {
    const { sql } = importPrisma(schema);
    expect(sql).toContain('"id" SERIAL NOT NULL');
    expect(sql).toContain('"email" TEXT NOT NULL UNIQUE');
    expect(sql).toContain('"name" TEXT'); // nullable → no NOT NULL
    expect(sql).not.toMatch(/"name"[^\n]*NOT NULL/);
  });

  it("emits enum types and skips virtual relation fields", () => {
    const { sql } = importPrisma(schema);
    expect(sql).toContain(`CREATE TYPE "Role" AS ENUM ('ADMIN', 'USER')`);
    // `posts Post[]` is a virtual back-relation — no column.
    expect(sql).not.toMatch(/"posts"/);
  });

  it("turns @relation into a FOREIGN KEY with the scalar column", () => {
    const { sql } = importPrisma(schema);
    expect(sql).toContain('"authorId" INTEGER NOT NULL');
    expect(sql).toMatch(/ALTER TABLE "Post" ADD CONSTRAINT/);
    expect(sql).toContain('FOREIGN KEY ("authorId") REFERENCES "User" ("id")');
    expect(sql).toContain("ON DELETE CASCADE");
  });

  it("emits @@index as CREATE INDEX", () => {
    const { sql } = importPrisma(schema);
    expect(sql).toMatch(/CREATE INDEX "idx_Post_authorId" ON "Post" \("authorId"\)/);
  });

  it("rejects input without models", () => {
    expect(() => importPrisma('datasource db { provider = "postgresql" }')).toThrow();
  });
});

describe("importAtlasHcl", () => {
  const hcl = `
schema "public" {}

enum "status" {
  schema = schema.public
  values = ["active", "inactive"]
}

table "users" {
  schema = schema.public
  column "id" {
    null = false
    type = int
    auto_increment = true
  }
  column "email" {
    null = false
    type = varchar(255)
  }
  column "status" {
    null = false
    type = enum.status
  }
  primary_key {
    columns = [column.id]
  }
  index "users_email_idx" {
    unique  = true
    columns = [column.email]
  }
}

table "posts" {
  schema = schema.public
  column "id" {
    null = false
    type = int
    auto_increment = true
  }
  column "user_id" {
    null = false
    type = int
  }
  column "title" {
    null = false
    type = varchar(255)
  }
  primary_key {
    columns = [column.id]
  }
  foreign_key "posts_fk_0" {
    columns     = [column.user_id]
    ref_columns = [table.users.column.id]
    on_delete   = CASCADE
    on_update   = NO_ACTION
  }
}
`;

  it("detects Atlas HCL by table block pattern", () => {
    expect(detectFormat(hcl)).toBe("atlas-hcl");
  });

  it("returns PostgreSQL dialect", () => {
    expect(importAtlasHcl(hcl).dialect).toBe("postgres");
    expect(importAtlasHcl(hcl).format).toBe("atlas-hcl");
  });

  it("converts enum blocks to CREATE TYPE", () => {
    const { sql } = importAtlasHcl(hcl);
    expect(sql).toContain(`CREATE TYPE "status" AS ENUM ('active', 'inactive')`);
  });

  it("maps auto_increment int to SERIAL", () => {
    const { sql } = importAtlasHcl(hcl);
    expect(sql).toContain('"id" SERIAL');
  });

  it("maps varchar(N) and enum references", () => {
    const { sql } = importAtlasHcl(hcl);
    expect(sql).toContain('"email" VARCHAR(255)');
    expect(sql).toContain('"status" "status"');
  });

  it("emits PRIMARY KEY inline", () => {
    const { sql } = importAtlasHcl(hcl);
    expect(sql).toMatch(/PRIMARY KEY \("id"\)/);
  });

  it("emits FOREIGN KEY with ON DELETE / ON UPDATE", () => {
    const { sql } = importAtlasHcl(hcl);
    expect(sql).toContain('CONSTRAINT "posts_fk_0"');
    expect(sql).toContain('FOREIGN KEY ("user_id") REFERENCES "users" ("id")');
    expect(sql).toContain("ON DELETE CASCADE");
    expect(sql).toContain("ON UPDATE NO ACTION");
  });

  it("emits CREATE UNIQUE INDEX for unique indexes", () => {
    const { sql } = importAtlasHcl(hcl);
    expect(sql).toContain('CREATE UNIQUE INDEX "users_email_idx" ON "users" ("email")');
  });

  it("throws on non-HCL input", () => {
    expect(() => importAtlasHcl("SELECT 1;")).toThrow();
    expect(() => importAtlasHcl("{}")).toThrow();
  });
});

describe("importText dispatch", () => {
  it("auto-detects and imports Prisma", () => {
    const r = importText("model A {\n id Int @id\n}");
    expect(r.format).toBe("prisma");
  });
  it("auto-detects and imports Atlas HCL", () => {
    const r = importText(
      'schema "public" {}\ntable "t" {\n  column "id" {\n    type = int\n    null = false\n  }\n}',
    );
    expect(r.format).toBe("atlas-hcl");
  });
  it("throws on undetectable input", () => {
    expect(() => importText("hello world")).toThrow();
  });
});
