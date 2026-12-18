import { describe, expect, it } from "vitest";
import { SIGNAL_LABEL, firstPassText, reviewerLabel } from "./learning";

describe("lessons and review numbers", () => {
  it("shows no rate before anything was reviewed", () => {
    expect(firstPassText({ tasks_reviewed: 0, first_pass_accepted: 0, first_pass_rate: null })).toBeNull();
  });

  it("shows the counts the rate comes from", () => {
    expect(firstPassText({ tasks_reviewed: 4, first_pass_accepted: 3, first_pass_rate: 0.75 })).toBe("3 of 4 reviewed tasks accepted at the first review (75%)");
    expect(firstPassText({ tasks_reviewed: 1, first_pass_accepted: 0, first_pass_rate: 0 })).toBe("0 of 1 reviewed task accepted at the first review (0%)");
  });

  it("names every signal and reviewer", () => {
    expect(Object.keys(SIGNAL_LABEL).sort()).toEqual(["accepted", "repeated_failure", "sent_back"]);
    expect(reviewerLabel({ kind: "owner" })).toBe("you");
    expect(reviewerLabel({ kind: "employee", id: "e1" }, new Map([["e1", "Grace"]]))).toBe("Grace");
    expect(reviewerLabel({ kind: "employee", id: "e2" })).toBe("a manager");
  });
});
