import type { BridgeStatus, LocalAddress, PairedComputer } from "@/lib/api-bridge";

/** Nothing was ever linked or switched on here. */
export const isNew = (s: BridgeStatus): boolean => !s.on && !s.main && s.computers.length === 0;

export const allComputers = (s: BridgeStatus): PairedComputer[] => (s.main ? [s.main, ...s.computers] : s.computers);

/** The address the owner most likely wants: the one in use, then the home network's. */
export function suggestedAddress(s: Pick<BridgeStatus, "listening" | "addresses">): string {
  const now = s.listening?.split(":")[0];
  const pick = s.addresses.find((a) => a.ip === now) ?? s.addresses.find((a) => a.main) ?? s.addresses[0];
  return pick?.ip ?? "";
}

/** "192.168.1.5 (Wi-Fi)"; the adapter tells a home network from a virtual one. */
export const addressLabel = (a: LocalAddress): string => (a.adapter ? `${a.ip} (${a.adapter})` : a.ip);

/** Whether the code that was shown has run out. */
export const codeExpired = (expiresAt: string, now: Date): boolean => new Date(expiresAt).getTime() <= now.getTime();
