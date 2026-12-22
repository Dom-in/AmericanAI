/** Making or changing a channel, and writing an announcement. */
import { useState } from "react";
import { Dialog } from "@/components/Dialog";
import { EmployeeAvatar } from "@/components/avatar";
import { Button, ErrorState, Field } from "@/components/ui";
import type { ChatMessage } from "@/lib/api-chat";
import type { RecordCompany, RecordConversation } from "@/lib/api-communication";
import { useCurrentCompany } from "@/lib/company";
import { useT } from "@/lib/i18n";
import { useAnnouncing, useSaveChannel } from "./data";
import { employeesIn } from "./logic";

/** The backend trims and checks as well (aai-comms). */
const MAX_NAME = 120;
const MAX_TOPIC = 500;

/** The company a new channel or announcement starts in: the one filtered on, else the current one. */
function useStartCompany(companies: readonly RecordCompany[], wanted: string | null) {
  const { company } = useCurrentCompany();
  const [chosen, setChosen] = useState<string | null>(null);
  const find = (id: string | null | undefined) => companies.find((c) => c.id === id);
  return [find(chosen) ?? find(wanted) ?? find(company?.id) ?? companies[0], setChosen] as const;
}

function CompanyField({ companies, value, onChange }: { companies: readonly RecordCompany[]; value: string; onChange: (id: string) => void }) {
  const t = useT();
  if (companies.length < 2) return null;
  return (
    <Field label={t("chat.filterCompany")}>
      {(p) => (
        <select {...p} className="select" value={value} onChange={(e) => onChange(e.target.value)}>
          {companies.map((c) => (
            <option key={c.id} value={c.id}>
              {c.name}
            </option>
          ))}
        </select>
      )}
    </Field>
  );
}

interface ChannelProps {
  /** Null makes a new one. */
  channel: RecordConversation | null;
  companies: readonly RecordCompany[];
  startCompany: string | null;
  onClose: () => void;
  onSaved: (channel: RecordConversation) => void;
}

export function ChannelDialog({ channel, companies, startCompany, onClose, onSaved }: ChannelProps) {
  const t = useT();
  const [started, choose] = useStartCompany(companies, startCompany);
  const company = channel ? companies.find((c) => c.id === channel.company_id) : started;
  const [name, setName] = useState(channel?.name ?? "");
  const [topic, setTopic] = useState(channel?.topic ?? "");
  const [members, setMembers] = useState<readonly string[]>(channel ? employeesIn(channel) : []);
  const save = useSaveChannel();
  if (!company) return null;
  // Someone who has left stays listed while they are a member, so that they can be taken out.
  const people = company.people.filter((p) => !p.retired || (channel !== null && employeesIn(channel).includes(p.id)));
  const ready = name.trim() !== "" && members.length > 0;
  const submit = () => {
    if (!ready || save.isPending) return;
    save.mutate({ channelId: channel?.channel_id ?? null, companyId: company.id, draft: { name: name.trim(), topic: topic.trim(), members: [...members] } }, { onSuccess: onSaved });
  };
  return (
    <Dialog
      open
      onClose={onClose}
      title={t(channel ? "communication.editChannel" : "communication.newChannel")}
      description={channel ? undefined : t("communication.newChannelHint")}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button variant="primary" onClick={submit} why={!ready && t("whyOff.missing")} busy={save.isPending}>
            {t(channel ? "common.save" : "communication.createChannel")}
          </Button>
        </>
      }
    >
      <form
        className="record-form"
        onSubmit={(e) => {
          e.preventDefault();
          submit();
        }}
      >
        <Field label={t("communication.channelName")}>{(p) => <input {...p} className="input" maxLength={MAX_NAME} value={name} data-autofocus onChange={(e) => setName(e.target.value)} />}</Field>
        <Field label={t("communication.channelTopic")} optional>
          {(p) => <input {...p} className="input" maxLength={MAX_TOPIC} value={topic} onChange={(e) => setTopic(e.target.value)} />}
        </Field>
        {!channel && (
          <CompanyField
            companies={companies}
            value={company.id}
            onChange={(id) => {
              choose(id);
              setMembers([]);
            }}
          />
        )}
        <fieldset className="record-members">
          <legend className="field-label">{t("communication.members")}</legend>
          {people.map((p) => (
            <label key={p.id}>
              <input type="checkbox" checked={members.includes(p.id)} onChange={(e) => setMembers((all) => (e.target.checked ? [...all, p.id] : all.filter((x) => x !== p.id)))} />
              <EmployeeAvatar id={p.id} name={p.name} size="sm" decorative />
              <span className="record-member-text">
                <span>{p.retired ? t("communication.personLeft", { name: p.name }) : p.name}</span>
                <span className="muted">{p.retired || p.reads_channels ? p.title : t("communication.cannotRead")}</span>
              </span>
            </label>
          ))}
        </fieldset>
        {/* So that Enter in a field saves; the visible button is in the foot of the dialog. */}
        <button type="submit" hidden disabled={!ready} />
      </form>
      {save.error && <ErrorState compact error={save.error} title={t("communication.saveFailed")} />}
    </Dialog>
  );
}

export function AnnounceDialog({ companies, startCompany, onClose, onSent }: { companies: readonly RecordCompany[]; startCompany: string | null; onClose: () => void; onSent: (message: ChatMessage) => void }) {
  const t = useT();
  const [company, choose] = useStartCompany(companies, startCompany);
  const [text, setText] = useState("");
  const send = useAnnouncing();
  if (!company) return null;
  const missed = company.people.filter((p) => !p.retired && !p.reads_channels);
  return (
    <Dialog
      open
      onClose={onClose}
      title={t("communication.newAnnouncement")}
      description={t("communication.announceHint")}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button variant="primary" disabled={text.trim() === ""} busy={send.isPending} onClick={() => send.mutate({ companyId: company.id, body: text.trim() }, { onSuccess: onSent })}>
            {t("communication.announce")}
          </Button>
        </>
      }
    >
      <div className="record-form">
        <CompanyField companies={companies} value={company.id} onChange={choose} />
        <Field label={t("communication.announcementText")} hint={missed.length > 0 ? t("communication.notReached", { names: missed.map((p) => p.name).join(", ") }) : undefined}>
          {(p) => <textarea {...p} className="textarea" rows={6} value={text} data-autofocus onChange={(e) => setText(e.target.value)} />}
        </Field>
      </div>
      {send.error && <ErrorState compact error={send.error} title={t("communication.notSent")} />}
    </Dialog>
  );
}
