import { describe, expect, it } from "vitest";
import { Reader, pieces, speakable } from "./speakable";

describe("speakable", () => {
  it("keeps the words and leaves out marks, addresses, code and pictures", () => {
    const answer = [
      "## Plan na piątek",
      "",
      "Oto **trzy** kroki, *krótko* i `pnpm test`[1]:",
      "",
      "- [x] Otwórz [stronę](https://example.com/a?b=1)",
      "- Sprawdź https://example.com/x, potem wyślij",
      "1) Gotowe!",
      "",
      "```rust",
      "fn main() { println!(\"nie czytaj\"); }",
      "```",
      "",
      "![wykres](chart.png)",
      "",
      "| Dzień | Zadania |",
      "|---|---|",
      "| Piątek | 3 |",
      "",
      "> Cytat\\* z <b>książki</b>",
      "dalej.",
      "",
      "[1]: https://example.com/source",
    ].join("\n");
    expect(speakable(answer).split("\n")).toEqual([
      "Plan na piątek.",
      "Oto trzy kroki, krótko i pnpm test:",
      "Otwórz stronę.",
      "Sprawdź, potem wyślij.",
      "1. Gotowe!",
      "Dzień, Zadania.",
      "Piątek, 3.",
      "Cytat* z książki dalej.",
    ]);
  });

  it("does not read code inside a list, even when its end is missing", () => {
    expect(speakable("- Uruchom:\n  ```\n  rm x\n  ```\n  i czekaj\n\n~~~\nnigdy")).toBe("Uruchom:\ni czekaj.");
  });

  it("leaves names with underscores and sums with stars alone", () => {
    expect(speakable("Plik my_file_name i 2 * 3 * 4")).toBe("Plik my_file_name i 2 * 3 * 4.");
    expect(speakable("```js\nx\n```\n\n---\n\nhttps://example.com")).toBe("");
  });
});

describe("Reader", () => {
  it("gives every sentence once, as soon as it is complete, and says the same as the whole answer", () => {
    const answer = "Pierwsze zdanie. Drugie, z [linkiem](https://e.pl/a.b) w środku! Trzecie\n\n- punkt pierwszy\n- punkt drugi\n\n```\nkod. Nie czytaj.\n```\n\nKoniec bez kropki";
    const reader = new Reader();
    const said: string[] = [];
    for (let i = 1; i <= answer.length; i++) said.push(reader.next(answer.slice(0, i), false));
    expect(said.filter(Boolean)).toEqual(["Pierwsze zdanie.", "Drugie, z linkiem w środku!", "Trzecie.", "punkt pierwszy.", "punkt drugi."]);
    expect(reader.isPartOf(answer)).toBe(true);
    expect(reader.isPartOf("Inna odpowiedź.")).toBe(false);
    said.push(reader.next(answer, true));
    expect(said.filter(Boolean).join(" ")).toBe(speakable(answer).replaceAll("\n", " "));
  });

  it("goes on where a rewritten answer differs", () => {
    const reader = new Reader();
    expect(reader.next("Raz. Dwa. Trz", false)).toBe("Raz. Dwa.");
    expect(reader.next("Raz. Trzy.", true)).toBe("Trzy.");
  });
});

it("cuts long text into pieces without losing a word", () => {
  const text = Array.from({ length: 300 }, (_, i) => `Zdanie numer ${i}.`).join(" ");
  const cut = pieces(text, 500);
  expect(cut.every((p) => p.length <= 501 && p.trim().endsWith("."))).toBe(true);
  expect(cut.join(" ").replace(/\s+/g, " ")).toBe(text);
  expect(pieces("ż".repeat(25), 10).map((p) => p.length)).toEqual([10, 10, 5]);
});
