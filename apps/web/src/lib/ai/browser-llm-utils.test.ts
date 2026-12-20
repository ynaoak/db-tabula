import { describe, expect, it } from "vitest";
import {
  createProgressAggregator,
  createThrottle,
  describeGeneration,
  previewStream,
  progressFraction,
  stripThinking,
} from "./browser-llm-utils";

describe("stripThinking", () => {
  it("removes complete think blocks", () => {
    expect(stripThinking("<think>plan…</think>\n\nCREATE TABLE a (id int);")).toBe(
      "CREATE TABLE a (id int);",
    );
  });
  it("handles an orphan closing tag", () => {
    expect(stripThinking("reasoning\n</think>\nanswer")).toBe("answer");
  });
  it("drops an unterminated block", () => {
    expect(stripThinking("partial <think>still thinking")).toBe("partial");
  });
  it("leaves plain text untouched", () => {
    expect(stripThinking("  hello  ")).toBe("hello");
  });
});

describe("createProgressAggregator", () => {
  it("sums bytes across files and tracks the current file", () => {
    const agg = createProgressAggregator();
    expect(agg.update({ status: "initiate", file: "a" })).toBeNull();
    expect(agg.update({ status: "progress", file: "a", loaded: 10, total: 100 })).toEqual({
      loadedBytes: 10,
      totalBytes: 100,
      file: "a",
    });
    expect(agg.update({ status: "progress", file: "b", loaded: 50, total: 200 })).toEqual({
      loadedBytes: 60,
      totalBytes: 300,
      file: "b",
    });
    expect(agg.update({ status: "done", file: "a" })).toEqual({
      loadedBytes: 150,
      totalBytes: 300,
      file: "a",
    });
  });
  it("ignores malformed events", () => {
    const agg = createProgressAggregator();
    expect(agg.update(null)).toBeNull();
    expect(agg.update({ status: "progress" })).toBeNull();
  });
});

describe("progressFraction", () => {
  it("clamps and handles unknown totals", () => {
    expect(progressFraction({ loadedBytes: 5, totalBytes: 0 })).toBe(0);
    expect(progressFraction({ loadedBytes: 50, totalBytes: 100 })).toBe(0.5);
    expect(progressFraction({ loadedBytes: 200, totalBytes: 100 })).toBe(1);
  });
});

describe("describeGeneration", () => {
  const base = {
    phase: "prefill" as const,
    promptTokens: 120,
    tokens: 0,
    startedAt: 1_000,
    firstTokenAt: null,
    text: "",
  };

  it("reports elapsed time and no speed during prefill", () => {
    const d = describeGeneration(base, 4_500);
    expect(d.elapsedSec).toBeCloseTo(3.5);
    expect(d.tokensPerSec).toBeNull();
    expect(d.promptTokens).toBe(120);
  });

  it("measures tokens/sec from the first token, not from the start", () => {
    const d = describeGeneration(
      { ...base, phase: "generating", tokens: 20, firstTokenAt: 3_000 },
      5_000,
    );
    expect(d.elapsedSec).toBeCloseTo(4);
    expect(d.tokensPerSec).toBeCloseTo(10);
  });

  it("returns null speed when no time has passed since the first token", () => {
    const d = describeGeneration(
      { ...base, phase: "generating", tokens: 1, firstTokenAt: 3_000 },
      3_000,
    );
    expect(d.tokensPerSec).toBeNull();
  });

  it("never reports negative elapsed time", () => {
    expect(describeGeneration(base, 0).elapsedSec).toBe(0);
  });
});

describe("createThrottle", () => {
  it("allows the first event, blocks within the interval, then allows again", () => {
    const ok = createThrottle(100);
    expect(ok(0)).toBe(true);
    expect(ok(50)).toBe(false);
    expect(ok(99)).toBe(false);
    expect(ok(100)).toBe(true);
    expect(ok(150)).toBe(false);
  });

  it("force always passes and restarts the window", () => {
    const ok = createThrottle(100);
    ok(0);
    expect(ok(10, true)).toBe(true);
    expect(ok(50)).toBe(false);
    expect(ok(110)).toBe(true);
  });
});

describe("previewStream", () => {
  it("passes plain text through", () => {
    expect(previewStream("CREATE TABLE t")).toEqual({ text: "CREATE TABLE t", thinking: false });
  });

  it("hides an unterminated think block and flags thinking", () => {
    expect(previewStream("<think>hmm let me")).toEqual({ text: "", thinking: true });
    expect(previewStream("ok <think>hmm")).toEqual({ text: "ok ", thinking: true });
  });

  it("drops complete and orphan-closed think blocks", () => {
    expect(previewStream("<think>x</think>answer")).toEqual({ text: "answer", thinking: false });
    expect(previewStream("reasoning</think>answer")).toEqual({ text: "answer", thinking: false });
  });
});
