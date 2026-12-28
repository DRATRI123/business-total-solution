import type { OrderItemInput, Permission } from "@businessos/api-client";
import { grants } from "@businessos/api-client";
import { QueryClient, keepPreviousData, useQuery } from "@tanstack/react-query";
import { createContext, useContext } from "react";
import { native, type AppState, type SyncStatus, type TenderEntry } from "./native";

export const queryClient = new QueryClient({
  defaultOptions: {
    // Everything is on this device, so being offline must not pause anything.
    // Nothing is kept for a later visit either: reading again is quick, and an old state could mislead.
    queries: { networkMode: "always", retry: false, staleTime: 5_000, gcTime: 0, refetchOnWindowFocus: false },
    mutations: { networkMode: "always" },
  },
});

export const APP = ["app"];
export const STATUS_KEY = ["status"];

/** After every write: the lists, balances, stock and counters it changes are all local and quick to read. */
export const refresh = () => void queryClient.invalidateQueries();

let latest: SyncStatus | undefined;

export function followSync() {
  let seen = "";
  return native.onStatus((s) => {
    latest = s;
    queryClient.setQueryData(STATUS_KEY, s);
    const now = [s.last_success, s.pending, s.rejected].join();
    if (now === seen) return;
    seen = now;
    void queryClient.invalidateQueries({ predicate: (q) => q.queryKey[0] !== STATUS_KEY[0] });
  });
}

type Session = NonNullable<AppState["session"]> & { platform: string; server: string };
export const SessionContext = createContext<Session | null>(null);
export function useSession() {
  const s = useContext(SessionContext);
  if (!s) throw new Error("not signed in");
  return s;
}
export const useTimezone = () => useSession().me.organization.timezone;
export function useCan() {
  const { permissions } = useSession().me;
  return (needed: Permission) => grants(permissions, needed);
}

/** An answer that an event has overtaken on the way is out of date, and no further event may follow to correct it. */
async function currentStatus() {
  const before = latest;
  const answer = await native.status();
  return latest && latest !== before ? latest : answer;
}
export const useSyncStatus = () => useQuery({ queryKey: STATUS_KEY, queryFn: currentStatus });

/** Asked again after every sync and local change, and now and then for a till that is just left open. */
export const useWaitingDays = () =>
  useQuery({ queryKey: ["waiting"], queryFn: native.waitingDays, refetchInterval: 3_600_000 });

/**
 * A price for exactly the input it was asked for. `data` may still be the previous one while `current` is false,
 * so totals that are about to change are never treated as final.
 */
function useQuote<T>(kind: string, input: unknown, ask: () => Promise<T>) {
  const r = useQuery({
    queryKey: ["quote", kind, input],
    enabled: input !== null,
    queryFn: ask,
    placeholderData: keepPreviousData,
  });
  const active = input !== null;
  return {
    quote: active ? r.data : undefined,
    current: active && r.isSuccess && !r.isPlaceholderData,
    error: active ? r.error : null,
  };
}
export const useOrderQuote = (order: Parameters<typeof native.quoteOrder>[0] | null) =>
  useQuote("order", order, () => native.quoteOrder(order!));
export const useSaleQuote = (
  sale: { customer_id: string | null; items: OrderItemInput[]; tenders: TenderEntry[] } | null,
) => useQuote("sale", sale, () => native.quoteSale(sale!.customer_id, sale!.items, sale!.tenders));
