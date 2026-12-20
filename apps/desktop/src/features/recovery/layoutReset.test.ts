import { describe, expect, it } from "vitest";
import { clearStoredLayout } from "./layoutReset";

function memoryStorage(entries: Record<string, string>): Storage {
  const map = new Map(Object.entries(entries));
  return {
    get length() {
      return map.size;
    },
    key: (i) => [...map.keys()][i] ?? null,
    getItem: (k) => map.get(k) ?? null,
    setItem: (k, v) => void map.set(k, v),
    removeItem: (k) => void map.delete(k),
    clear: () => map.clear(),
  };
}

describe("clearStoredLayout", () => {
  it("clears how things look and keeps everything else", () => {
    const storage = memoryStorage({
      "aai.appearance": "{}",
      "aai.split.tasks": "300",
      "americanai.locale": "pl",
      "aai.split.chat": "420",
      "aai.current-company": "c1",
      "aai.first-run.done": "1",
      "aai.display": "broken",
      "aai.draft.1": "unsent text",
    });
    expect(clearStoredLayout(storage).sort()).toEqual(["aai.appearance", "aai.display", "aai.split.chat", "aai.split.tasks"]);
    expect(Array.from({ length: storage.length }, (_, i) => storage.key(i)).sort()).toEqual(["aai.current-company", "aai.draft.1", "aai.first-run.done", "americanai.locale"]);
  });

  it("does nothing when nothing is stored", () => {
    expect(clearStoredLayout(memoryStorage({}))).toEqual([]);
  });
});
