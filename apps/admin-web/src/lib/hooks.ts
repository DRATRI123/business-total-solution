import { useCallback, useEffect, useRef, useState } from "react";
import { useSearchParams } from "react-router";

export function useDebounced<T>(value: T, ms = 250) {
  const [settled, setSettled] = useState(value);
  useEffect(() => {
    const t = setTimeout(() => setSettled(value), ms);
    return () => clearTimeout(t);
  }, [value, ms]);
  return settled;
}

/**
 * Id of one user intent. Every attempt of the same submit sends the same id, so a lost answer can never create the
 * record twice. Renew it only after the server confirmed.
 */
export function useIntent() {
  const id = useRef<string>(undefined);
  const current = useCallback(() => (id.current ??= crypto.randomUUID()), []);
  const renew = useCallback(() => {
    id.current = undefined;
  }, []);
  return { current, renew };
}

export const PER_PAGE = 50;

/** Search, filters and page of a list, kept in the URL so that links, reload and back work. */
export function useListState<K extends string = never>(filterKeys: readonly K[] = []) {
  const [url, setUrl] = useSearchParams();
  const q = url.get("q") ?? "";
  const [text, setText] = useState(q);
  const [lastQ, setLastQ] = useState(q);
  // Back and forward change the URL without typing.
  if (q !== lastQ) {
    setLastQ(q);
    if (text.trim() !== q) setText(q);
  }

  const update = useCallback(
    (changes: Record<string, string | null | undefined>) =>
      setUrl(
        (previous) => {
          const next = new URLSearchParams(previous);
          if (!("page" in changes)) next.delete("page");
          for (const [k, v] of Object.entries(changes)) {
            if (v) next.set(k, v);
            else next.delete(k);
          }
          return next;
        },
        { replace: true },
      ),
    [setUrl],
  );

  const settled = useDebounced(text.trim());
  const pushed = useRef(q);
  useEffect(() => {
    if (settled !== pushed.current) {
      pushed.current = settled;
      update({ q: settled });
    }
  }, [settled, update]);
  useEffect(() => {
    pushed.current = q;
  }, [q]);

  const page = Math.max(1, Math.floor(Number(url.get("page"))) || 1);
  const filters = Object.fromEntries(filterKeys.map((k) => [k, url.get(k) ?? ""])) as Record<K, string>;
  return {
    text,
    setText,
    filters,
    setFilter: (key: K, value: string) => update({ [key]: value }),
    update,
    clear: () => {
      setText("");
      update(Object.fromEntries([...filterKeys, "q"].map((k) => [k, null])));
    },
    filtered: !!q || filterKeys.some((k) => url.get(k)),
    page,
    setPage: (p: number) => update({ page: p > 1 ? String(p) : null }),
    query: { q: q || undefined, page, per_page: PER_PAGE, ...filters },
  };
}
/** What filter bars and tables need, whatever the filters are. */
export type ListState = Pick<
  ReturnType<typeof useListState>,
  "text" | "setText" | "filtered" | "clear" | "page" | "setPage"
> & { query: object };

export function useDocumentTitle(title: string) {
  useEffect(() => {
    document.title = `${title} | BusinessOS`;
  }, [title]);
}
