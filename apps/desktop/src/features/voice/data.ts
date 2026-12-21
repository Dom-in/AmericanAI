import { useQuery, useQueryClient } from "@tanstack/react-query";
import { listen } from "@tauri-apps/api/event";
import { useEffect } from "react";
import { hasBackend } from "@/lib/api";
import { VOICE_EVENT, voiceApi, type VoiceEvent, type VoicePack, type VoicePackId, type VoiceStatus } from "@/lib/api-voice";

const STATUS_KEY = ["voice-status"] as const;
/** Windows may have got a new voice: read again whenever Settings opens. */
export const VOICES_KEY = ["voice-voices"] as const;
export const VOICE_SETTINGS_KEY = ["voice-settings"] as const;

const listeners = new Set<(event: VoiceEvent) => void>();
let connected = false;

/** The backend's voice events, over one subscription for the whole window. */
export function onVoiceEvent(listener: (event: VoiceEvent) => void): () => void {
  listeners.add(listener);
  if (!connected && hasBackend()) {
    connected = true;
    void listen<VoiceEvent>(VOICE_EVENT, ({ payload }) => listeners.forEach((l) => l(payload))).catch(() => {
      connected = false;
    });
    // This window was just loaded: whatever an earlier load left listening or speaking ends.
    voiceApi.cancel(null).catch(() => undefined);
    voiceApi.speakStop(null).catch(() => undefined);
  }
  return () => void listeners.delete(listener);
}

/** One download and how it stands, kept up to date while it moves. */
export function useVoicePack(id: VoicePackId): VoicePack | undefined {
  const client = useQueryClient();
  const status = useQuery({ queryKey: STATUS_KEY, queryFn: voiceApi.status, enabled: hasBackend() });
  useEffect(
    () =>
      onVoiceEvent((event) => {
        if (event.kind !== "pack") return;
        client.setQueryData<VoiceStatus>(STATUS_KEY, (old) => old && { ...old, packs: old.packs.map((p) => (p.id === event.status.id ? event.status : p)) });
      }),
    [client],
  );
  return status.data?.packs.find((p) => p.id === id);
}

export const useVoiceSettings = () => useQuery({ queryKey: VOICE_SETTINGS_KEY, queryFn: voiceApi.settings, enabled: hasBackend() });
