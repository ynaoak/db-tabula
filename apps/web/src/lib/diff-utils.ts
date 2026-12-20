import type { DiffOp } from "@db-tabula/shared-types";

/**
 * Operations that can lose data — mirrored from the Rust `DiffOp::is_destructive`.
 * Shared between the diff view and migration-history persistence so the two
 * never drift apart.
 */
export function isDestructive(op: DiffOp): boolean {
  switch (op.op) {
    case "dropTable":
    case "dropColumn":
    case "dropEnum":
    case "dropPrimaryKey":
      return true;
    case "alterColumn":
      return (
        (op.before.nullable && !op.after.nullable) ||
        JSON.stringify(op.before.canonicalType) !== JSON.stringify(op.after.canonicalType)
      );
    default:
      return false;
  }
}

/** A short human-readable label for an op. */
export function describeOp(op: DiffOp): { verb: string; target: string } {
  switch (op.op) {
    case "createTable":
      return { verb: "CREATE TABLE", target: op.table.name };
    case "dropTable":
      return { verb: "DROP TABLE", target: op.table };
    case "addColumn":
      return { verb: "ADD COLUMN", target: `${op.table}.${op.column.name}` };
    case "dropColumn":
      return { verb: "DROP COLUMN", target: `${op.table}.${op.column}` };
    case "alterColumn":
      return { verb: "ALTER COLUMN", target: `${op.table}.${op.after.name}` };
    case "addIndex":
      return { verb: "ADD INDEX", target: `${op.table} (${op.index.columns.join(", ")})` };
    case "dropIndex":
      return { verb: "DROP INDEX", target: `${op.table} (${op.index.columns.join(", ")})` };
    case "addForeignKey":
      return { verb: "ADD FK", target: `${op.table} (${op.foreignKey.columns.join(", ")})` };
    case "dropForeignKey":
      return { verb: "DROP FK", target: `${op.table} (${op.foreignKey.columns.join(", ")})` };
    case "addPrimaryKey":
      return { verb: "ADD PK", target: `${op.table} (${op.primaryKey.columns.join(", ")})` };
    case "dropPrimaryKey":
      return { verb: "DROP PK", target: op.table };
    case "addCheck":
      return { verb: "ADD CHECK", target: op.table };
    case "dropCheck":
      return { verb: "DROP CHECK", target: op.table };
    case "createEnum":
      return { verb: "CREATE TYPE", target: op.enumType.name };
    case "dropEnum":
      return { verb: "DROP TYPE", target: op.name };
  }
}
