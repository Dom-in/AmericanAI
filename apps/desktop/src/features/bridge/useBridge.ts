import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { hasBackend } from "@/lib/api";
import { bridgeApi } from "@/lib/api-bridge";
import { needsReauthentication } from "@/lib/session";

export const BRIDGE_KEY = ["bridge"] as const;
/** Computers come and go without a click here, so the open page looks again. */
const POLL_MS = 3000;

export const useBridgeStatus = () => useQuery({ queryKey: BRIDGE_KEY, queryFn: bridgeApi.status, enabled: hasBackend(), refetchInterval: POLL_MS });

export interface BridgeAction {
  run: (action: () => Promise<unknown>) => void;
  busy: boolean;
  /** Null while the passphrase is asked for instead. */
  error: Error | null;
  /** The app is protected with a passphrase and wants it again; `retry` once it was entered. */
  asksPassphrase: boolean;
  retry: () => void;
  reset: () => void;
}

/** One change at a time; the page reads everything again after it. */
export function useBridgeAction(): BridgeAction {
  const client = useQueryClient();
  const [last, setLast] = useState<(() => Promise<unknown>) | null>(null);
  const change = useMutation({
    mutationFn: (action: () => Promise<unknown>) => action(),
    onSettled: () => client.invalidateQueries({ queryKey: BRIDGE_KEY }),
  });
  const run = (action: () => Promise<unknown>) => {
    setLast(() => action);
    change.mutate(action);
  };
  const asksPassphrase = change.error != null && needsReauthentication(change.error.message);
  return { run, busy: change.isPending, error: asksPassphrase ? null : change.error, asksPassphrase, retry: () => last && run(last), reset: change.reset };
}
