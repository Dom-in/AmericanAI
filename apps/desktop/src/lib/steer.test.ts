import { beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke, isTauri: () => true, Channel: class {} }));

import { steerApi, type NoteView } from "./api-steer";
import { canNoteRun, noteStateLabel, noteTone, notesByIndex, notesOutsideTranscript } from "./steer";

const note = (over: Partial<NoteView>): NoteView => ({
  id: "n",
  task_id: "t1",
  run_id: null,
  body: "Use docs/",
  sent_by: "user u",
  channel: "desk",
  sent_at: "2026-12-20T10:00:00Z",
  status: "queued",
  delivered_run_id: null,
  delivered_step: null,
  delivered_seq: null,
  delivered_at: null,
  state: "queued",
  transcript_index: null,
  ...over,
});

describe("note commands", () => {
  beforeEach(() => invoke.mockReset().mockResolvedValue([]));

  it("send the argument names the Rust commands take", async () => {
    const request = { run_id: "r1", task_id: null, body: "Hi" };
    await steerApi.send(request);
    expect(invoke).toHaveBeenLastCalledWith("note_send", { request });
    await steerApi.runNotes("r1");
    expect(invoke).toHaveBeenLastCalledWith("run_notes", { runId: "r1" });
    await steerApi.taskNotes("t1");
    expect(invoke).toHaveBeenLastCalledWith("task_notes", { taskId: "t1" });
  });
});

describe("notes in the transcript", () => {
  const delivered = note({ id: "d", state: "delivered", status: "delivered", delivered_step: 2, transcript_index: 5 });
  const cut = note({ id: "c", state: "delivered", status: "delivered", delivered_step: 1, transcript_index: null });
  const queued = note({ id: "q" });
  const lost = note({ id: "l", task_id: null, state: "not_delivered" });

  it("places delivered notes at their message and the rest after the transcript", () => {
    const by = notesByIndex([delivered, cut, queued, lost]);
    expect([...by.keys()]).toEqual([5]);
    expect(by.get(5)?.id).toBe("d");
    expect(notesOutsideTranscript([delivered, cut, queued, lost]).map((n) => n.id)).toEqual(["c", "q", "l"]);
  });

  it("labels each state plainly", () => {
    expect(noteStateLabel(delivered, true)).toBe("Delivered at step 2");
    expect(noteStateLabel(queued, true)).toBe("Pending: read at the next step");
    expect(noteStateLabel(queued, false)).toBe("Queued for the next run");
    expect(noteStateLabel(lost, false)).toBe("Not delivered (run ended)");
    expect([noteTone(delivered), noteTone(queued), noteTone(lost)]).toEqual(["ok", "accent", "warn"]);
  });

  it("offers the note box while a run goes, or when its open task can carry it", () => {
    expect(canNoteRun({ status: "working", task_id: null }, false)).toBe(true);
    expect(canNoteRun({ status: "completed", task_id: null }, true)).toBe(false);
    expect(canNoteRun({ status: "completed", task_id: "t" }, true)).toBe(true);
    expect(canNoteRun({ status: "failed", task_id: "t" }, false)).toBe(false);
  });
});
