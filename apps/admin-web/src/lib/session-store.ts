import { grants, type Me, type Permission } from "@businessos/api-client";
import { useSyncExternalStore } from "react";

export type SessionState =
  | { status: "loading" }
  | { status: "anonymous"; expired?: boolean }
  | { status: "unreachable"; message: string }
  | { status: "ready"; me: Me };

let state: SessionState = { status: "loading" };
const listeners = new Set<() => void>();

export const session = {
  get: () => state,
  set(next: SessionState) {
    state = next;
    listeners.forEach((l) => l());
  },
  subscribe: (listener: () => void) => {
    listeners.add(listener);
    return () => void listeners.delete(listener);
  },
};

export const useSession = () => useSyncExternalStore(session.subscribe, session.get);

/** The signed-in user. Only for screens behind the session gate. */
export function useMe(): Me {
  const s = useSession();
  if (s.status !== "ready") throw new Error("no session");
  return s.me;
}

export const useTimezone = () => useMe().organization.timezone;

/** `can("a", "b")` is true when the user holds any of them. */
export function useCan() {
  const { permissions } = useMe();
  return (...any: Permission[]) => any.some((p) => grants(permissions, p));
}
