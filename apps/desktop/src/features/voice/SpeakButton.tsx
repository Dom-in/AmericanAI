/** On an answer: read it aloud, or stop. */
import { Square, Volume2 } from "lucide-react";
import { IconButton } from "@/components/ui";
import { hasBackend } from "@/lib/api";
import { useT } from "@/lib/i18n";
import { speech, useIsRead } from "./useSpeech";

export function SpeakButton({ id, text }: { id: string; text: string }) {
  const t = useT();
  const reading = useIsRead(id);
  if (!hasBackend()) return null;
  return <IconButton icon={reading ? Square : Volume2} size={13} active={reading} label={t(reading ? "voice.stopReading" : "voice.readAloud")} onClick={() => (reading ? speech.stop() : speech.say(id, text))} />;
}
