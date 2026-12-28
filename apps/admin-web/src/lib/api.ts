import { ApiError, HttpClient, createApi } from "@businessos/api-client";
import { QueryClient } from "@tanstack/react-query";
import { session } from "./session-store";

export const queryClient = new QueryClient({
  defaultOptions: {
    queries: {
      staleTime: 15_000,
      // 4xx answers will not change by asking again.
      retry: (count, error) => count < 2 && error instanceof ApiError && error.isAmbiguous,
    },
  },
});

const env = import.meta.env as { VITE_API_URL?: string; VITE_MARKETING_URL?: string };

export const http = new HttpClient({
  baseUrl: env.VITE_API_URL ?? "",
  marketingBaseUrl: env.VITE_MARKETING_URL ?? env.VITE_API_URL ?? "",
  onSession: (s) => {
    const current = session.get();
    if (current.status === "ready" && current.me.user.id !== s.me.user.id) queryClient.clear();
    session.set({ status: "ready", me: s.me });
  },
  onSessionLost: () => {
    queryClient.clear();
    session.set({ status: "anonymous", expired: true });
  },
});

export const api = createApi(http);

export async function resumeSession() {
  session.set({ status: "loading" });
  try {
    await api.auth.resume();
  } catch (e) {
    if (e instanceof ApiError && e.status === 401) session.set({ status: "anonymous" });
    else session.set({ status: "unreachable", message: e instanceof Error ? e.message : String(e) });
  }
}

export async function signOut() {
  await api.auth.logout();
  queryClient.clear();
  session.set({ status: "anonymous" });
}

/** Server state changed: everything on screen is fetched again, everything else when it is next opened. */
export const refreshAll = () => void queryClient.invalidateQueries();

export function errorMessage(e: unknown) {
  if (!(e instanceof ApiError)) return e instanceof Error ? e.message : "Something went wrong.";
  switch (e.code) {
    case "VERSION_CONFLICT":
      return "Someone else changed this record while you were editing. Reload the page to see the latest version, then make your change again.";
    case "IDEMPOTENCY_MISMATCH":
      return "An earlier attempt of this entry was already saved, with different contents. Check the list before you enter it again.";
    case "RETRY":
      return "The system is busy with this record. Try again in a moment.";
    case "FORBIDDEN":
      return `You do not have access to do this. ${sentence(e.message)}`;
    case "RATE_LIMITED":
      return "Too many attempts. Wait 15 minutes and try again.";
    case "INTERNAL":
      return "The server had a problem. Try again in a moment.";
    default:
      return sentence(e.message);
  }
}
/** The server names fields as `items[0].unit_price: is required`; people count lines from 1. */
const readable = (s: string) =>
  s.replace(/^\s*([a-z_]+(?:(?:\[\d+\]|\.\d+)?\.?[a-z_]*)*): /, (_, path: string) => {
    const line = /\[(\d+)\]|\.(\d+)/.exec(path);
    const name = path.slice(path.lastIndexOf(".") + 1).replace(/_/g, " ");
    return `${line ? `line ${Number(line[1] ?? line[2]) + 1}, ` : ""}${name} `;
  });
export const sentence = (s: string) => {
  const t = readable(s).trim();
  return t && t[0]!.toUpperCase() + t.slice(1) + (/[.!?]$/.test(t) ? "" : ".");
};
