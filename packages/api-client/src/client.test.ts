import { readFileSync } from "node:fs";
import { describe, expect, it, vi } from "vitest";
import { ApiError, HttpClient, PERMISSIONS, createApi, grants, toQuery, type SessionResponse } from ".";

const json = (status: number, body: unknown) => new Response(JSON.stringify(body), { status });
const fail = (status: number, code: string, fields?: Record<string, string>) =>
  json(status, { error: { code, message: code, fields } });
const session = (token: string, refresh?: string) =>
  ({ access_token: token, refresh_token: refresh, expires_at: "", me: {} }) as SessionResponse;

type Handler = (path: string, init: RequestInit & { headers: Record<string, string> }) => Response | Promise<Response>;
const client = (handler: Handler, options = {}) => {
  const fetch = vi.fn((url: string, init: RequestInit) => Promise.resolve(handler(url, init as never)));
  return { http: new HttpClient({ fetch: fetch as never, retryDelayMs: 0, ...options }), fetch };
};

describe("refresh", () => {
  const server = () => {
    let valid = "old-expired";
    return client(async (path, init) => {
      if (path.endsWith("/auth/refresh")) {
        await new Promise((r) => setTimeout(r, 5));
        valid = "new";
        return json(200, session("new"));
      }
      return init.headers["Authorization"] === `Bearer ${valid}` && valid === "new"
        ? json(200, { ok: true })
        : fail(401, "UNAUTHORIZED");
    });
  };

  it("happens once for many concurrent 401s and repeats each request", async () => {
    const { http, fetch } = server();
    await http.startSession(session("old"));
    const results = await Promise.all([1, 2, 3, 4].map((n) => http.api("GET", `/x/${n}`)));
    expect(results).toEqual(Array(4).fill({ ok: true }));
    expect(fetch.mock.calls.filter(([url]) => url.endsWith("/auth/refresh"))).toHaveLength(1);
  });

  it("reports a lost session once and does not loop", async () => {
    const onSessionLost = vi.fn();
    const { http, fetch } = client(() => fail(401, "UNAUTHORIZED"), { onSessionLost });
    await http.startSession(session("old"));
    const results = await Promise.allSettled([http.api("GET", "/a"), http.api("GET", "/b")]);
    expect(results.every((r) => r.status === "rejected")).toBe(true);
    expect(onSessionLost).toHaveBeenCalledTimes(1);
    expect(fetch.mock.calls.length).toBeLessThanOrEqual(3);
    expect(http.hasToken).toBe(false);
  });

  it("keeps the session when the refresh fails for lack of network", async () => {
    const onSessionLost = vi.fn();
    const { http } = client(
      (path) => {
        if (path.endsWith("/auth/refresh")) throw new TypeError("offline");
        return fail(401, "UNAUTHORIZED");
      },
      { onSessionLost },
    );
    await http.startSession(session("old"));
    await expect(http.api("GET", "/a")).rejects.toMatchObject({ code: "NETWORK", isAmbiguous: true });
    expect(onSessionLost).not.toHaveBeenCalled();
    expect(http.hasToken).toBe(true);
  });

  it("does not revive a session that was signed out meanwhile", async () => {
    let answer: (r: Response) => void = () => {};
    const { http } = client(() => new Promise<Response>((r) => (answer = r)));
    const pending = http.refresh();
    await vi.waitFor(() => expect(answer).not.toHaveLength(0));
    await http.endSession();
    answer(json(200, session("late")));
    await expect(pending).rejects.toBeInstanceOf(ApiError);
    expect(http.hasToken).toBe(false);
  });

  it("gives native apps their refresh token through the store", async () => {
    let stored: string | null = "r1";
    const refreshTokenStore = {
      get: () => Promise.resolve(stored),
      set: (t: string | null) => Promise.resolve(void (stored = t)),
    };
    const { http, fetch } = client(() => json(200, session("a", "r2")), { refreshTokenStore });
    await http.refresh();
    const init = fetch.mock.calls[0]![1] as unknown as { headers: Record<string, string>; body: string };
    expect(init.headers["X-Client-Type"]).toBe("native");
    expect(JSON.parse(init.body)).toEqual({ refresh_token: "r1" });
    expect(stored).toBe("r2");
  });
});

describe("errors", () => {
  it("carries the code and field problems", async () => {
    const { http } = client(() => fail(422, "VALIDATION_FAILED", { "items[0].quantity": "is required" }));
    await expect(http.api("POST", "/orders", { body: {} })).rejects.toMatchObject({
      status: 422,
      code: "VALIDATION_FAILED",
      fields: { "items[0].quantity": "is required" },
      isAmbiguous: false,
    });
  });
  it("survives a proxy's HTML page", async () => {
    const { http } = client(() => new Response("<html>", { status: 502 }));
    await expect(http.api("GET", "/x")).rejects.toMatchObject({ code: "INTERNAL", isAmbiguous: true });
  });
  it("passes an abort through unchanged", async () => {
    const controller = new AbortController();
    const { http } = client((_, init) => {
      controller.abort();
      init.signal!.throwIfAborted();
      return json(200, {});
    });
    await expect(http.api("GET", "/x", { signal: controller.signal })).rejects.toMatchObject({ name: "AbortError" });
  });
});

describe("writes", () => {
  it("repeats RETRY answers with the same key and body, then gives up", async () => {
    const { http, fetch } = client(() => fail(409, "RETRY"));
    await expect(createApi(http).orders.invoice("o1", "key-12345")).rejects.toMatchObject({ code: "RETRY" });
    expect(fetch).toHaveBeenCalledTimes(3);
    for (const [, init] of fetch.mock.calls) {
      expect((init.headers as Record<string, string>)["Idempotency-Key"]).toBe("key-12345");
    }
  });
  it("never repeats a write by itself after a network failure", async () => {
    const { http, fetch } = client(() => {
      throw new TypeError("offline");
    });
    await expect(http.api("POST", "/payments", { body: {} })).rejects.toMatchObject({ status: 0 });
    expect(fetch).toHaveBeenCalledTimes(1);
  });
  it("addresses the marketing service under its own prefix", async () => {
    const { http, fetch } = client(() => json(200, {}), { marketingBaseUrl: "http://m" });
    await createApi(http).marketing.campaigns.schedule("c1", null, "key-12345");
    expect(fetch.mock.calls[0]![0]).toBe("http://m/api/marketing/v1/campaigns/c1/schedule");
  });
});

it("leaves empty filters out of the query", () => {
  expect(toQuery({ q: "", page: 2, low: false, status: undefined })).toBe("?page=2&low=false");
});

describe("permissions", () => {
  it("lists exactly what the server knows", () => {
    const source = readFileSync("crates/contracts/src/permissions.rs", "utf8");
    const all = source.slice(source.indexOf("ALL:"), source.indexOf("];"));
    expect([...all.matchAll(/"([^"]+)"/g)].map((m) => m[1])).toEqual([...PERMISSIONS]);
  });
  it("honours the wildcard", () => {
    expect(grants(["*"], "org.manage")).toBe(true);
    expect(grants(["orders.read"], "orders.read_all")).toBe(false);
  });
});
