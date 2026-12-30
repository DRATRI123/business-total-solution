import { useSyncExternalStore } from "react";

const root = document.documentElement;
const listeners = new Set<() => void>();
type Theme = "light" | "dark";

const get = (): Theme => (root.dataset["theme"] === "dark" ? "dark" : "light");
export const useTheme = () =>
  useSyncExternalStore((l) => {
    listeners.add(l);
    return () => void listeners.delete(l);
  }, get);

export function toggleTheme() {
  const next: Theme = get() === "dark" ? "light" : "dark";
  root.dataset["theme"] = next;
  try {
    localStorage.setItem("bos-theme", next);
  } catch {
    // Private mode: the choice lasts until reload.
  }
  listeners.forEach((l) => l());
}
