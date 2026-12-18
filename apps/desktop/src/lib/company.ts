/**
 * Which company the company-scoped screens (organisation, tasks, board) show.
 * A view preference, kept in this window's local storage; the companies
 * themselves always come from the backend.
 */
import { useSyncExternalStore } from "react";
import type { Company } from "./api";
import { useCompanies } from "./queries";

const STORAGE_KEY = "aai.current-company";
const listeners = new Set<() => void>();

function read(): string | null {
  try {
    return window.localStorage.getItem(STORAGE_KEY);
  } catch {
    return null;
  }
}

export function setCurrentCompanyId(id: string): void {
  try {
    window.localStorage.setItem(STORAGE_KEY, id);
  } catch {
    // Storage unavailable: the choice simply lasts for this session's listeners.
  }
  listeners.forEach((l) => l());
}

/** The stored choice if it still exists, else the first company. */
export function pickCompany(companies: readonly Company[], storedId: string | null): Company | null {
  return companies.find((c) => c.id === storedId) ?? companies[0] ?? null;
}

export function useCurrentCompany() {
  const companies = useCompanies();
  const storedId = useSyncExternalStore(
    (l) => {
      listeners.add(l);
      return () => listeners.delete(l);
    },
    read,
  );
  const list = companies.data ?? [];
  return { companies, list, company: pickCompany(list, storedId), select: setCurrentCompanyId };
}
