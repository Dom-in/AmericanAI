import { toast } from "./toast";
import { t } from "@/lib/i18n";

/** Copy text and confirm it. Failures are reported, not swallowed. */
export async function copyText(text: string, what = t("lib.copied")): Promise<void> {
  try {
    await navigator.clipboard.writeText(text);
    toast("info", what);
  } catch (e) {
    toast("error", t("lib.copyFailed"), e instanceof Error ? e.message : String(e));
  }
}
