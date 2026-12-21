/** In the header of a conversation: hold it by voice. The first time it asks for what that needs. */
import { Headphones } from "lucide-react";
import { useState } from "react";
import { cx } from "@/components/ui";
import { hasBackend } from "@/lib/api";
import { useT } from "@/lib/i18n";
import { conversing, useConversing } from "./conversing";
import { useVoicePack, useVoiceSettings } from "./data";
import { SpeakSetup } from "./SpeakSetup";
import { TalkSetup } from "./TalkSetup";
import "./voice.css";

export function ConverseButton({ conversationId, disabled = false }: { conversationId: string; disabled?: boolean }) {
  const t = useT();
  const open = useConversing(conversationId);
  const hearing = useVoicePack("hearing");
  const settings = useVoiceSettings().data;
  const [asking, setAsking] = useState<"hearing" | "speaking" | null>(null);
  if (!hasBackend() || !hearing || !settings) return null;

  const hears = hearing.state === "ready";
  const next = () => {
    if (!hears) setAsking("hearing");
    else if (!settings.voice) setAsking("speaking");
    else conversing.open(conversationId);
  };
  const label = t(open ? "voice.converseEnd" : "voice.converse");
  return (
    <>
      <button
        type="button"
        className={cx("icon-btn voice-converse", open && "is-active")}
        aria-pressed={open}
        aria-label={label}
        title={label}
        disabled={disabled && !open}
        onClick={() => (open ? conversing.close(conversationId) : next())}
      >
        <Headphones size={16} aria-hidden />
      </button>
      {asking === "hearing" && (
        <TalkSetup
          pack={hearing}
          use="converse"
          onClose={() => {
            setAsking(null);
            if (hears) next();
          }}
        />
      )}
      {asking === "speaking" && (
        <SpeakSetup
          onClose={() => setAsking(null)}
          onReady={() => {
            setAsking(null);
            conversing.open(conversationId);
          }}
        />
      )}
    </>
  );
}
