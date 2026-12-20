import { beforeEach, describe, expect, it, vi } from "vitest";
import { useSchemaStore } from "./use-schema-store";

describe("editable AI result", () => {
  const parse = vi.fn(async () => undefined);
  beforeEach(() => {
    parse.mockClear();
    useSchemaStore.setState({ aiResult: "CREATE TABLE a (id int);", inputSql: "", parse });
  });

  it("setAiResult replaces the stored result", () => {
    useSchemaStore.getState().setAiResult("CREATE TABLE b (id int);");
    expect(useSchemaStore.getState().aiResult).toBe("CREATE TABLE b (id int);");
  });

  it("applyGeneratedDdl applies the edited text and parses it", async () => {
    useSchemaStore.getState().setAiResult("CREATE TABLE edited (id int);");
    await useSchemaStore.getState().applyGeneratedDdl();
    expect(useSchemaStore.getState().inputSql).toBe("CREATE TABLE edited (id int);");
    expect(parse).toHaveBeenCalledOnce();
  });
});
