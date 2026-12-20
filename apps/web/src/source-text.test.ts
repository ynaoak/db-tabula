import { readFileSync, readdirSync, statSync } from "node:fs";
import { join, relative } from "node:path";
import { describe, expect, it } from "vitest";

/**
 * Every source file must stay plain text. A raw control character (a NUL
 * written into a string literal, say) makes git classify the whole file as
 * binary, and from then on its diffs — and every PR review of it — show only
 * "Bin N -> M bytes". Write such characters as escapes (`"\u0000"`) instead.
 */
const ROOT = __dirname;
// Tab, line feed and carriage return are ordinary whitespace.
const WHITESPACE = new Set([0x09, 0x0a, 0x0d]);

function hasControl(text: string): boolean {
  for (let i = 0; i < text.length; i++) {
    const code = text.charCodeAt(i);
    if (code < 0x20 && !WHITESPACE.has(code)) return true;
  }
  return false;
}

function sources(dir: string): string[] {
  return readdirSync(dir).flatMap((name) => {
    const path = join(dir, name);
    if (statSync(path).isDirectory()) return sources(path);
    return /\.(ts|tsx|css)$/.test(name) ? [path] : [];
  });
}

describe("source files", () => {
  it("contain no raw control characters", () => {
    const offenders = sources(ROOT).filter((p) => hasControl(readFileSync(p, "utf8")));
    expect(offenders.map((p) => relative(ROOT, p))).toEqual([]);
  });
});
