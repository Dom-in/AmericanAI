/**
 * The signed-in person's "last looked at Home" time, for the "While you were
 * away" recap (src-tauri commands/away.rs, aai-app last_looked.rs). Same
 * mirroring rules as `api.ts`.
 */
import { call, type IsoDateTime } from "./api";

export const awayApi = {
  /** Records "looked now" for the signed-in person and returns the time before, or null the first time. */
  markLooked: () => call<IsoDateTime | null>("home_mark_looked"),
};
