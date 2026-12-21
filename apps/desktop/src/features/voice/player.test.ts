import { expect, it } from "vitest";
import { Player, lengthMs } from "./player";

function setup() {
  let time = 1000;
  let last = 0;
  const told: string[] = [];
  const player = new Player({ play: async (id, from) => (told.push(`play ${id} ${from}`), { outcome: "done", value: ++last }), stop: async (id) => void told.push(`stop ${id}`) }, () => time);
  return { player, told, pass: (ms: number) => (time += ms), event: (id: number, state: "speaking" | "ended") => player.onEvent(state === "ended" ? { kind: "speaking", id, state, problem: null } : { kind: "speaking", id, state }) };
}

it("plays, pauses where it is, goes on from there and starts over after the end", async () => {
  const { player, told, pass, event } = setup();
  await player.play("a");
  expect(player.position("a")).toBe(0);
  event(1, "speaking");
  pass(700);
  expect(player.position("a")).toBe(700);
  player.pause();
  event(1, "ended");
  pass(500);
  expect([player.position("a"), player.get().playing]).toEqual([700, false]);
  await player.play("a");
  event(2, "speaking");
  player.seek("a", 3000);
  event(2, "ended");
  await new Promise((r) => setTimeout(r));
  expect(player.get().playing).toBe(true);
  event(3, "ended");
  expect([player.position("a"), player.get().playing]).toEqual([0, false]);
  expect(told).toEqual(["play a 0", "stop 1", "play a 700", "play a 3000"]);
});

it("stops a recording that was paused before it began", async () => {
  const { player, told } = setup();
  const playing = player.play("a");
  player.pause();
  await playing;
  expect(told).toEqual(["play a 0", "stop 1"]);
  expect(player.get().playing).toBe(false);
});

it("knows the length from the size", () => {
  expect(lengthMs(44 + 32_000 * 3)).toBe(3000);
});
