import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router";
import { describe, expect, it } from "vitest";
import type { PlaceRepo, TaskFolder } from "@/lib/api-work-place";
import { FolderCard, PlaceQuestion, TrustQuestion } from "./WorkPlaceCard";

const noop = () => {};
const question = (repositories: PlaceRepo[]) =>
  renderToStaticMarkup(createElement(MemoryRouter, null, createElement(PlaceQuestion, { repositories, busy: false, onChoose: noop, onOpen: noop })));
const card = (state: TaskFolder["state"], left_out: string[] = []) => renderToStaticMarkup(createElement(FolderCard, { folder: { path: "D:/x", state, left_out }, onOpen: noop }));

describe("where a task works", () => {
  it("offers every repository, a download for one that is not here, and no repository at all", () => {
    const html = question([
      { repository_id: "1", name: "acme/site", downloaded: true, closed: false },
      { repository_id: "2", name: "acme/app", downloaded: false, closed: false },
    ]);
    expect(html).toContain("Where should this work be done?");
    expect(html).toMatch(/>acme\/site</);
    expect(html).toContain("Download acme/app");
    expect(html).toContain("Work without a repository");
    expect(html).not.toContain('href="/repositories"');
  });

  it("asks before employees work in a repository that is not open to them, and offers a plain folder", () => {
    const html = question([{ repository_id: "1", name: "acme/site", downloaded: true, closed: true }]);
    expect(html).toContain("Employees may not work in acme/site yet");
    expect(html).toContain("Let employees work here");
    expect(html).toContain("Work without a repository");
    expect(html).not.toMatch(/>acme\/site</);
  });

  it("asks the owner to trust the repository an AI app loads settings from", () => {
    const html = renderToStaticMarkup(createElement(TrustQuestion, { ask: { company_id: "c", repository_id: "1", repository: "acme/site", app: "Claude Code" }, busy: false, onTrust: noop }));
    expect(html).toContain("Claude Code waits until you trust acme/site");
    expect(html).toContain("Only trust code whose authors you trust");
    expect(html).toContain("I trust acme/site");
  });

  it("sends the owner to the repositories when no company was chosen, and still offers a plain folder", () => {
    const html = question([]);
    expect(html).toContain('href="/repositories"');
    expect(html).toContain("Work without a repository");
  });

  it("says where the files are, and names the ones that were kept apart", () => {
    expect(card({ kind: "task" })).toContain("When you accept the work");
    expect(card({ kind: "kept" })).toContain("The next tasks start from them");
    const apart = card({ kind: "apart", files: ["menu.md"] });
    expect(apart).toContain("menu.md");
    expect(apart).toContain("nothing there was overwritten");
    expect(apart).toContain("Open the folder");
    expect(apart).not.toContain("not added");
    expect(card({ kind: "kept" }, ["linked"])).toMatch(/not added.*linked/s);
  });
});
