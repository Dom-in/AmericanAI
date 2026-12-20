import { describe, expect, it } from "vitest";
import type { BackupEntry, BackupKind, BackupRecord } from "@/lib/api-backups";
import { backupOverview, newestFirst } from "./overview";

const entry = (created_at: string, kind: BackupKind = "manual"): BackupEntry => ({
  path: `D:\\b\\${created_at}`,
  file_name: created_at,
  folder: kind === "safety" ? "safety" : "backups",
  backup_id: created_at,
  kind,
  size_bytes: 10,
  content_bytes: 20,
  encrypted: false,
  created_at,
  verified_at: null,
  app_version: "0.1.2",
  schema_version: 73,
});
const attempt = (finished_at: string, status: BackupRecord["status"]): BackupRecord => ({
  id: finished_at,
  kind: "manual",
  status,
  path: null,
  size_bytes: null,
  archive_sha256: null,
  encrypted: false,
  verified_at: null,
  started_at: finished_at,
  finished_at,
  error: status === "failed" ? "disk full" : null,
  summary: null,
  pruned_at: null,
});

const MON = "2026-12-14T10:00:00Z";
const TUE = "2026-12-15T10:00:00Z";
const WED = "2026-12-16T10:00:00Z";

describe("backupOverview", () => {
  it("has nothing to say when there is nothing", () => {
    expect(backupOverview([], [])).toEqual({ latest: null, failure: null });
  });

  it("takes the newest backup, whatever the order it arrives in", () => {
    expect(backupOverview([entry(MON), entry(WED), entry(TUE, "scheduled")], []).latest?.created_at).toBe(WED);
    expect(newestFirst([entry(MON), entry(WED), entry(TUE)]).map((b) => b.created_at)).toEqual([WED, TUE, MON]);
  });

  it("does not present an automatic safety copy as the owner's backup", () => {
    expect(backupOverview([entry(WED, "safety"), entry(WED, "pre_migration")], []).latest).toBeNull();
    expect(backupOverview([entry(WED, "safety"), entry(MON)], []).latest?.created_at).toBe(MON);
  });

  it("reports a failed last attempt until a newer backup exists", () => {
    expect(backupOverview([entry(MON)], [attempt(TUE, "failed"), attempt(MON, "completed")]).failure?.error).toBe("disk full");
    expect(backupOverview([entry(WED)], [attempt(TUE, "failed")]).failure).toBeNull();
    expect(backupOverview([], [attempt(MON, "failed"), attempt(TUE, "cancelled")]).failure).toBeNull();
  });
});
