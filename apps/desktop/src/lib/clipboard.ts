import { toast } from "./toast";

/** Copy text and confirm it. Failures are reported, not swallowed. */
export async function copyText(text: string, what = "Copied"): Promise<void> {
  try {
    await navigator.clipboard.writeText(text);
    toast("info", what);
  } catch (e) {
    toast("error", "Could not copy to the clipboard", e instanceof Error ? e.message : String(e));
  }
}
