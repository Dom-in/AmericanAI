/**
 * Harness for message previews, never shipped: real message bubbles with sample answers.
 * tools/check-previews.mjs drives it, and the screenshots come from it.
 *
 *   pnpm exec vite --port 5241 --strictPort
 *   http://localhost:5241/dev/message-previews.html?show=samples&theme=dark&lang=pl
 *   ?show=samples|notes|hostile|heavy|many|stream|file   &base=http://127.0.0.1:8990 (the counting server)
 */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { useEffect, useMemo, useState } from "react";
import { createRoot } from "react-dom/client";
import { MemoryRouter } from "react-router";
import { MessageBubble } from "@/features/chat/MessageBubble";
import { RichReply } from "@/features/chat/rich/RichReply";
import { FilePreviewDialog } from "@/features/file-library/FilePreviewDialog";
import { useThreadScroll } from "@/features/chat/useThreadScroll";
import type { ChatMessage } from "@/lib/api-chat";
import type { LibraryFile } from "@/lib/api-file-library";
import { setLocale, type Locale } from "@/lib/i18n";
import "@/styles/tokens.css";
import "@/styles/base.css";
import "@/styles/components.css";
import "@/styles/primitives.css";
import "@/styles/shell.css";
import "@/styles/features.css";
import "@/styles/work.css";
import "@/features/chat/chat.css";
import { fenced, HEAVY, hostile, SAMPLES } from "./preview-samples.mjs";

const params = new URLSearchParams(location.search);
const show = params.get("show") ?? "samples";
const base = params.get("base") ?? "http://127.0.0.1:8990";
document.documentElement.dataset.theme = params.get("theme") === "light" ? "light" : "dark";

const message = (seq: number, body: string): ChatMessage => ({
  id: `m${seq}`,
  seq,
  channel_id: "c",
  author: { type: "employee", id: "e1" } as ChatMessage["author"],
  kind: "chat",
  body,
  payload: { kind: "chat" },
  thread_root: null,
  references: { tasks: [], mentions: [], messages: [] },
  attachments: [],
  reply_count: 0,
  created_at: "2026-12-21T09:45:00Z",
  edited_at: null,
});

const S = SAMPLES;
if (show === "file") {
  Object.assign(window, { __TAURI_INTERNALS__: { transformCallback: () => 0, invoke: (name: string) => (name === "file_library_preview" ? Promise.resolve({ state: "text", text: S.banner.code, truncated: false, size: S.banner.code.length }) : Promise.reject(new Error("No backend in the harness"))) } });
}
const bodies: Record<string, () => string[]> = {
  samples: () => [
    `Here is the banner for the bakery's page:\n\n${fenced(S.banner)}\n\nIf you like it, I will put it on the home page on Friday.`,
    `The logo as a picture:\n\n${fenced(S.svg)}\n\nAnd the settings for it:\n\n${fenced({ lang: "json", code: '{ "logo": "mill-street.svg", "width": 320 }' })}`,
  ],
  notes: () => [`The team page:\n\n${fenced(S.picture)}`, `The full price list:\n\n${fenced(S.long)}`, `A small app:\n\n${fenced(S.app)}`, fenced(S.tall), fenced(S.spin)],
  hostile: () => hostile(base).map((h) => `${h.name}\n\n${fenced(h)}`),
  heavy: () => HEAVY.map((h) => `${h.name}\n\n${fenced(h)}`),
  many: () => Array.from({ length: 200 }, (_, i) => `Banner ${i + 1}\n\n${fenced({ lang: "html", code: S.banner.code.replace("Mill Street", `street ${i + 1}`) })}\n\nDone.`),
};

function Stream() {
  const text = `Here is the banner:\n\n${fenced(S.banner)}\n\nTell me if you want another colour.\n\n${fenced(S.app)}\n\n${fenced(S.svg)}\n\nDone.\n`;
  const [end, setEnd] = useState(1);
  useEffect(() => {
    const timer = window.setInterval(() => setEnd((n) => Math.min(n + 60, text.length)), 30);
    return () => window.clearInterval(timer);
  }, [text]);
  return (
    <article className="bubble-row is-theirs is-first is-last">
      <div className="bubble" data-ended={end === text.length || undefined}>
        <RichReply text={text.slice(0, end)} streaming />
      </div>
    </article>
  );
}

/** The Files screen's dialog, with its one backend call answered here. */
function File() {
  const [open, setOpen] = useState(true);
  const file = { id: 1, name: "banner.html", path: "site/banner.html", file_type: "code", created: true, at: "2026-12-21T09:45:00Z", run_id: "r1", employee_id: "e1", employee_name: "Ada", task_id: null, task_title: null, on_disk: { state: "present", size: S.banner.code.length, modified_at: null, full_path: "D:\\bakery\\site\\banner.html" } } satisfies LibraryFile;
  return open ? <FilePreviewDialog companyId="c1" file={file} onClose={() => setOpen(false)} /> : <p>closed</p>;
}

function Page() {
  const messages = useMemo(() => (bodies[show]?.() ?? []).map((body, i) => message(i, body)), []);
  const { scroller, content, onScroll } = useThreadScroll("m0", messages);
  return (
    <div ref={scroller} onScroll={onScroll} className="conversation-scroll" style={{ height: "100vh", background: "var(--bg)" }}>
      <div ref={content} className="conversation-column">
        {show === "file" ? (
          <File />
        ) : show === "stream" ? (
          <Stream />
        ) : (
          messages.map((m) => (
            <div key={m.id} data-key={m.id} className="thread-item thread-message">
              <MessageBubble message={m} name="Ada" first last question={null} onAnswer={() => {}} employeeId="e1" onQuote={null} onOpenQuoted={() => {}} reply={null} />
            </div>
          ))
        )}
      </div>
    </div>
  );
}

const lang = (params.get("lang") ?? "en") as Locale;
void setLocale(lang).then(() => {
  createRoot(document.getElementById("root")!).render(
    <QueryClientProvider client={new QueryClient()}>
      <MemoryRouter>
        <Page />
      </MemoryRouter>
    </QueryClientProvider>,
  );
});
