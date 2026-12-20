/**
 * Session saves must land in the order they were asked for, each with the
 * state current when it runs.
 *
 * They used to run concurrently. A save started with older state — the
 * debounced one after an edit, say — could finish after one started with newer
 * state, such as a toggle, and overwrite it. A setting changed just before a
 * reload then came back undone; that is what made the persistence e2e specs
 * flaky. These tests drive `persistSession` against a storage whose writes
 * finish in whatever order the test chooses.
 */

import { beforeEach, describe, expect, it, vi } from "vitest";

type Write = { showComments: boolean | undefined; finish: () => void };
const writes: Write[] = [];

vi.mock("../lib/persistence", async (importOriginal) => {
  const real = await importOriginal<typeof import("../lib/persistence")>();
  return {
    ...real,
    saveSession: vi.fn(
      (_sql: string, _dialect: string, diagram?: { showComments?: boolean }) =>
        new Promise<void>((resolve) => {
          writes.push({ showComments: diagram?.showComments, finish: resolve });
        }),
    ),
  };
});

const { useSchemaStore } = await import("./use-schema-store");

/** Let queued promise callbacks run. */
const settle = () => new Promise((r) => setTimeout(r, 0));

describe("persistSession", () => {
  beforeEach(() => {
    writes.length = 0;
    useSchemaStore.setState({ showComments: false, savesRequested: 0, savesCompleted: 0 });
  });

  it("does not start a save until the previous one has finished", async () => {
    const first = useSchemaStore.getState().persistSession();
    const second = useSchemaStore.getState().persistSession();
    await settle();
    expect(writes).toHaveLength(1);

    writes[0].finish();
    await first;
    await settle();
    expect(writes).toHaveLength(2);

    writes[1].finish();
    await second;
  });

  it("leaves the newest state stored, whatever order the writes would finish in", async () => {
    // Storage where the last write to *finish* wins — which is how OPFS and
    // IndexedDB behave when writes overlap.
    let stored: boolean | undefined;
    const done = new Set<Write>();
    const finishNewestPending = () => {
      // The worst case for ordering: the most recently started write
      // finishes first.
      const pending = writes.filter((w) => !done.has(w));
      const w = pending[pending.length - 1];
      done.add(w);
      stored = w.showComments;
      w.finish();
    };

    // A save is queued (think: the debounced save after an edit)…
    const stale = useSchemaStore.getState().persistSession();
    await settle();
    // …then a setting changes and saves again before the first has landed.
    useSchemaStore.setState({ showComments: true });
    const fresh = useSchemaStore.getState().persistSession();
    await settle();

    while (writes.some((w) => !done.has(w))) {
      finishNewestPending();
      await settle();
    }
    await Promise.all([stale, fresh]);

    expect(stored).toBe(true);
  });

  it("counts saves asked for and finished, for anything that must wait on them", async () => {
    const save = useSchemaStore.getState().persistSession();
    expect(useSchemaStore.getState().savesRequested).toBe(1);
    expect(useSchemaStore.getState().savesCompleted).toBe(0);
    await settle();
    writes[0].finish();
    await save;
    expect(useSchemaStore.getState().savesCompleted).toBe(1);
  });

  it("a failed save still counts as finished, so nothing waits on it forever", async () => {
    const { saveSession } = await import("../lib/persistence");
    vi.mocked(saveSession).mockRejectedValueOnce(new Error("quota"));
    const quiet = vi.spyOn(console, "error").mockImplementation(() => {});
    await useSchemaStore.getState().persistSession();
    expect(useSchemaStore.getState().savesCompleted).toBe(1);
    quiet.mockRestore();
  });
});
