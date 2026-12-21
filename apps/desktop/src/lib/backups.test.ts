import { describe, expect, it } from "vitest";
import { setLocale } from "@/lib/i18n";
import { BACKUP_KINDS, type RestorePlan } from "./api-backups";
import { invalidateAllPrefixes, queryKeys } from "./events";
import { BACKUP_KIND, archivePathProblem, describeCompatibility, folderName, folderPathProblem, passphraseProblem, replacedLabel, restoreConfirmed, restoreConsequences } from "./backups";

const plan = (over: Partial<RestorePlan> = {}): RestorePlan => ({
  confirmation_token: "t",
  expires_at: "2026-12-18T10:15:00Z",
  archive_path: "C:\\data\\backups\\a.aaibak",
  archive_size: 2048,
  archive_sha256: "0".repeat(64),
  encrypted: false,
  backup_id: "b1",
  backup_kind: "manual",
  backup_created_at: "2026-12-17T10:00:00Z",
  backup_app_version: "0.1.0",
  compatibility: { status: "same" },
  database: { target: "C:\\data\\americanai.db", exists: true, current_bytes: 4096, incoming_bytes: 2048 },
  roots: [{ name: "workspaces", target: "C:\\data\\workspaces", exists: true, current_files: 3, current_bytes: 30, incoming_files: 1, incoming_bytes: 10, excluded_patterns: ["target", "node_modules"] }],
  roots_left_untouched: [],
  archive_roots_not_restored: [],
  incoming_row_counts: {},
  secret_refs: [],
  warnings: [],
  ...over,
});

describe("backups presentation", () => {
  it("labels every kind", () => {
    for (const k of BACKUP_KINDS) expect(BACKUP_KIND[k].label.length).toBeGreaterThan(0);
  });

  it("asks for the exact confirmation word", () => {
    expect(restoreConfirmed("RESTORE")).toBe(true);
    expect(restoreConfirmed("  RESTORE ")).toBe(true);
    expect(restoreConfirmed("restore")).toBe(false);
    expect(restoreConfirmed("")).toBe(false);
  });

  it("checks passphrases only when one is given", () => {
    expect(passphraseProblem("", "", 8)).toBeNull();
    expect(passphraseProblem("short", "short", 8)).toContain("8");
    expect(passphraseProblem("long enough", "long enougH", 8)).toContain("differ");
    expect(passphraseProblem("long enough", "long enough", 8)).toBeNull();
  });

  it("names the app's own folders, and leaves another folder as it is on disk", async () => {
    expect(folderName("safety-backups")).toBe("Safety backups");
    expect(replacedLabel("root:attachments")).toBe("the Attachments folder");
    expect(folderName("something")).toBe("something");
    await setLocale("pl");
    expect(replacedLabel("root:attachments")).toBe("folder Załączniki");
    await setLocale("en");
  });

  it("accepts full Windows paths only", () => {
    expect(folderPathProblem("")).not.toBeNull();
    expect(folderPathProblem("backups")).not.toBeNull();
    expect(folderPathProblem("D:\\Backups")).toBeNull();
    expect(folderPathProblem("\\\\nas\\share\\aai")).toBeNull();
    expect(archivePathProblem("D:\\Backups\\x.zip")).toContain(".aaibak");
    expect(archivePathProblem("D:\\Backups\\x.aaibak")).toBeNull();
    expect(archivePathProblem("")).toBe("Enter the backup file.");
  });

  it("says what a restore replaces, that it restarts, and which keys to enter again", () => {
    const lines = restoreConsequences(plan({ secret_refs: [{ reference: "acc-1", source: "accounts.secret_ref", label: "Work Anthropic" }] }));
    const text = lines.join(" ");
    expect(text).toContain("current database (4.00 KB) is replaced");
    expect(text).toContain("3 files now");
    expect(text).toContain("target, node_modules");
    expect(text).toContain("safety backup");
    expect(text).toContain("restarts");
    expect(text).toContain("Work Anthropic");
    expect(restoreConsequences(plan()).join(" ")).not.toContain("API keys");
  });

  it("explains schema compatibility and replaced items", () => {
    expect(describeCompatibility({ status: "older_migratable", pending: [24, 25] })).toContain("2 steps");
    expect(describeCompatibility({ status: "newer_than_app", unknown: [99] })).toContain("newer");
    expect(replacedLabel("root:workspaces")).toContain("workspaces");
    expect(replacedLabel("database")).toContain("database");
  });

  it("keeps backup queries under one prefix that a lagged event stream refreshes", () => {
    for (const key of [queryKeys.backupStatus, queryKeys.backupList, queryKeys.backupHistory]) expect(key[0]).toBe(queryKeys.backups[0]);
    expect(invalidateAllPrefixes()).toContainEqual(queryKeys.backups);
  });
});
