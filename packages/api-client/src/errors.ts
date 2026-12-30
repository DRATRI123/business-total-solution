export type ErrorCode =
  | "UNAUTHORIZED"
  | "FORBIDDEN"
  | "NOT_FOUND"
  | "DUPLICATE"
  | "VERSION_CONFLICT"
  | "INVALID_STATE"
  | "PERIOD_CLOSED"
  | "IDEMPOTENCY_MISMATCH"
  | "INSUFFICIENT_STOCK"
  | "CREDIT_LIMIT_EXCEEDED"
  | "CUSTOMER_NOT_APPROVED"
  | "SYNC_RESET"
  | "RETRY"
  | "VALIDATION_FAILED"
  | "RATE_LIMITED"
  | "INTERNAL"
  | "NETWORK";

/** Every failed call rejects with this. `status` is 0 when no response arrived. */
export class ApiError extends Error {
  override name = "ApiError";
  readonly status: number;
  readonly code: ErrorCode | (string & {});
  readonly fields: Record<string, string>;

  constructor(status: number, code: string, message: string, fields: Record<string, string> = {}) {
    super(message);
    this.status = status;
    this.code = code;
    this.fields = fields;
  }

  /** The server may or may not have processed the request; repeat it with the same id or idempotency key. */
  get isAmbiguous() {
    return this.status === 0 || this.status >= 500;
  }
}

export async function errorFromResponse(res: Response): Promise<ApiError> {
  const detail = await res
    .json()
    .then((b: { error?: { code?: string; message?: string; fields?: Record<string, string> } }) => b.error)
    .catch(() => undefined);
  if (detail?.code) return new ApiError(res.status, detail.code, detail.message ?? detail.code, detail.fields);
  // Not from our API, e.g. a proxy's HTML page.
  return new ApiError(
    res.status,
    res.status >= 500 ? "INTERNAL" : `HTTP_${res.status}`,
    `The server answered with an unexpected response (${res.status}).`,
  );
}
