import { ApiError, errorFromResponse } from "./errors";
import type { SessionResponse } from "./types";

/** Where a native app keeps its refresh token (keychain). Browsers use the HttpOnly cookie and need none. */
export interface RefreshTokenStore {
  get(): Promise<string | null>;
  set(token: string | null): Promise<void>;
}

export interface ClientOptions {
  /** Origin of the core API, "" for same origin. */
  baseUrl?: string;
  /** Origin of the marketing service, defaults to `baseUrl`. */
  marketingBaseUrl?: string;
  /** Set for native apps: sends `X-Client-Type: native` and stores the refresh token here. */
  refreshTokenStore?: RefreshTokenStore;
  onSession?: (session: SessionResponse) => void;
  /** The refresh token is no longer accepted: the user must sign in again. */
  onSessionLost?: () => void;
  fetch?: typeof fetch;
  timeoutMs?: number;
  /** Wait before repeating a request that the server answered with RETRY. */
  retryDelayMs?: number;
}

export type QueryValue = string | number | boolean | null | undefined;

export interface RequestOptions {
  query?: object;
  body?: unknown;
  signal?: AbortSignal;
  idempotencyKey?: string;
  /** Public endpoint: no token, no refresh on 401. */
  anonymous?: boolean;
}

const API = "/api/v1";
const MARKETING = "/api/marketing/v1";
const MAX_RETRIES = 2;

export class HttpClient {
  private accessToken: string | null = null;
  private refreshing: Promise<SessionResponse> | null = null;
  /** Bumped on sign-in and sign-out so that a refresh that was in flight cannot revive an old session. */
  private epoch = 0;

  constructor(private readonly options: ClientOptions = {}) {}

  get hasToken() {
    return this.accessToken !== null;
  }

  async startSession(session: SessionResponse) {
    this.epoch++;
    await this.accept(session);
  }

  async endSession() {
    this.epoch++;
    this.accessToken = null;
    await this.options.refreshTokenStore?.set(null);
  }

  private async accept(session: SessionResponse) {
    this.accessToken = session.access_token;
    if (session.refresh_token) await this.options.refreshTokenStore?.set(session.refresh_token);
    this.options.onSession?.(session);
  }

  api<T>(method: string, path: string, options?: RequestOptions) {
    return this.request<T>(method, (this.options.baseUrl ?? "") + API + path, options);
  }

  marketing<T>(method: string, path: string, options?: RequestOptions) {
    const base = this.options.marketingBaseUrl ?? this.options.baseUrl ?? "";
    return this.request<T>(method, base + MARKETING + path, options);
  }

  /** Body of refresh and logout: the token itself for native apps, nothing for browsers. */
  async refreshBody() {
    return { refresh_token: (await this.options.refreshTokenStore?.get()) ?? null };
  }

  /** Concurrent callers share one request, because a refresh token works only once. */
  refresh(): Promise<SessionResponse> {
    this.refreshing ??= this.exclusively(() => this.doRefresh()).finally(() => {
      this.refreshing = null;
    });
    return this.refreshing;
  }

  /** Browser tabs share the cookie, so they must also take turns between them. */
  private exclusively<T>(work: () => Promise<T>): Promise<T> {
    const locks = this.options.refreshTokenStore ? undefined : globalThis.navigator?.locks;
    return locks ? locks.request("businessos-refresh", work) : work();
  }

  private async doRefresh() {
    const epoch = this.epoch;
    try {
      const session = await this.api<SessionResponse>("POST", "/auth/refresh", {
        body: await this.refreshBody(),
        anonymous: true,
      });
      if (epoch !== this.epoch) throw new ApiError(401, "UNAUTHORIZED", "The session has ended.");
      await this.accept(session);
      return session;
    } catch (e) {
      if (e instanceof ApiError && e.status === 401 && epoch === this.epoch) {
        const hadSession = this.accessToken !== null;
        await this.endSession();
        if (hadSession) this.options.onSessionLost?.();
      }
      throw e;
    }
  }

  private async request<T>(method: string, url: string, options: RequestOptions = {}): Promise<T> {
    const target = url + toQuery(options.query);
    let refreshed = false;
    for (let retries = 0; ;) {
      const token = this.accessToken;
      const res = await this.send(method, target, options);
      if (res.ok) return (res.status === 204 ? undefined : await readJson(res)) as T;
      const error = await errorFromResponse(res);
      if (res.status === 401 && !options.anonymous && !refreshed) {
        refreshed = true;
        // Another request may have refreshed while this one was on its way.
        if (token === this.accessToken || this.accessToken === null) await this.refresh();
        continue;
      }
      if (error.code === "RETRY" && retries < MAX_RETRIES) {
        retries++;
        await new Promise((r) => setTimeout(r, (this.options.retryDelayMs ?? 250) * retries));
        continue;
      }
      throw error;
    }
  }

  private async send(method: string, url: string, options: RequestOptions) {
    const headers: Record<string, string> = { Accept: "application/json" };
    if (options.body !== undefined) headers["Content-Type"] = "application/json";
    if (this.accessToken && !options.anonymous) headers["Authorization"] = `Bearer ${this.accessToken}`;
    if (options.idempotencyKey) headers["Idempotency-Key"] = options.idempotencyKey;
    if (this.options.refreshTokenStore) headers["X-Client-Type"] = "native";
    const timeout = AbortSignal.timeout(this.options.timeoutMs ?? 30_000);
    try {
      return await (this.options.fetch ?? globalThis.fetch)(url, {
        method,
        headers,
        body: options.body === undefined ? undefined : JSON.stringify(options.body),
        credentials: this.options.refreshTokenStore ? "omit" : "same-origin",
        signal: options.signal ? AbortSignal.any([options.signal, timeout]) : timeout,
      });
    } catch (e) {
      if (options.signal?.aborted) throw e;
      throw new ApiError(
        0,
        "NETWORK",
        timeout.aborted
          ? "The server took too long to answer. Try again."
          : "Cannot reach the server. Check your connection and try again.",
      );
    }
  }
}

async function readJson(res: Response): Promise<unknown> {
  try {
    return await res.json();
  } catch {
    throw new ApiError(0, "NETWORK", "The answer from the server was cut off. Try again.");
  }
}

export function toQuery(query: object = {}) {
  const params = new URLSearchParams();
  for (const [key, value] of Object.entries(query) as [string, QueryValue][]) {
    if (value !== null && value !== undefined && value !== "") params.set(key, String(value));
  }
  const text = params.toString();
  return text ? `?${text}` : "";
}
