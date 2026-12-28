import type { HttpClient } from "./client";
import type * as T from "./types";

/** `q`, `page` from 1, `per_page` up to 200. */
export interface ListParams {
  q?: string;
  page?: number;
  per_page?: number;
}
export interface DateRange {
  from?: string;
  to?: string;
}
type Signal = AbortSignal | undefined;

/**
 * One function per route of docs/contracts/README.md and MARKETING.md. Writes that have no id in the body take
 * the caller's idempotency key: create it once per user intent, not per attempt.
 */
export function createApi(http: HttpClient) {
  const get = <R>(path: string, query?: object, signal?: Signal) => http.api<R>("GET", path, { query, signal });
  const post = <R>(path: string, body: unknown = {}, idempotencyKey?: string) =>
    http.api<R>("POST", path, { body, idempotencyKey });
  const put = <R>(path: string, body: unknown) => http.api<R>("PUT", path, { body });
  const mGet = <R>(path: string, query?: object, signal?: Signal) => http.marketing<R>("GET", path, { query, signal });
  const mSend = <R>(method: "POST" | "PUT" | "DELETE", path: string, body?: unknown, idempotencyKey?: string) =>
    http.marketing<R>(method, path, { body, idempotencyKey });

  const signIn = async (path: string, body: unknown) => {
    const session = await http.api<T.SessionResponse>("POST", path, { body, anonymous: true });
    await http.startSession(session);
    return session;
  };

  return {
    auth: {
      login: (body: T.LoginRequest) => signIn("/auth/login", body),
      register: (body: T.RegisterOrganizationRequest) => signIn("/auth/register", body),
      /** Resumes the session from the stored refresh token or cookie. */
      resume: () => http.refresh(),
      logout: async () => {
        const body = await http.refreshBody();
        await http.api<void>("POST", "/auth/logout", { body, anonymous: true });
        await http.endSession();
      },
      me: (signal?: Signal) => get<T.Me>("/auth/me", undefined, signal),
    },

    organization: {
      get: (signal?: Signal) => get<T.Organization>("/organization", undefined, signal),
      update: (body: T.OrganizationInput) => put<T.Organization>("/organization", body),
    },
    users: {
      list: (query: ListParams, signal?: Signal) => get<T.Page<T.User>>("/users", query, signal),
      create: (body: T.CreateUserRequest) => post<T.User>("/users", body),
      update: (id: string, body: T.UpdateUserRequest) => put<T.User>(`/users/${id}`, body),
    },
    roles: {
      list: (signal?: Signal) => get<T.Role[]>("/roles", undefined, signal),
      create: (body: T.RoleInput) => post<T.Role>("/roles", body),
      update: (id: string, body: T.RoleInput) => put<T.Role>(`/roles/${id}`, body),
    },
    territories: {
      list: (signal?: Signal) => get<T.Territory[]>("/territories", undefined, signal),
      create: (body: T.TerritoryInput) => post<T.Territory>("/territories", body),
    },
    auditLog: (query: ListParams & { entity?: string; entity_id?: string }, signal?: Signal) =>
      get<T.Page<T.AuditEntry>>("/audit-log", query, signal),

    categories: {
      list: (signal?: Signal) => get<T.Category[]>("/categories", undefined, signal),
      create: (body: T.CategoryInput) => post<T.Category>("/categories", body),
      update: (id: string, body: T.CategoryInput) => put<T.Category>(`/categories/${id}`, body),
    },
    products: {
      list: (query: ListParams & { category_id?: string; active?: boolean }, signal?: Signal) =>
        get<T.Page<T.Product>>("/products", query, signal),
      get: (id: string, signal?: Signal) => get<T.Product>(`/products/${id}`, undefined, signal),
      create: (body: T.ProductInput) => post<T.Product>("/products", body),
      update: (id: string, body: T.ProductInput) => put<T.Product>(`/products/${id}`, body),
    },
    catalog: (query: ListParams & { barcode?: string }, signal?: Signal) =>
      get<T.Page<T.CatalogItem>>("/catalog", query, signal),
    priceLists: {
      list: (signal?: Signal) => get<T.PriceList[]>("/price-lists", undefined, signal),
      create: (body: T.PriceListInput) => post<T.PriceList>("/price-lists", body),
      update: (id: string, body: T.PriceListInput) => put<T.PriceList>(`/price-lists/${id}`, body),
      items: (id: string, signal?: Signal) => get<T.PriceListItem[]>(`/price-lists/${id}/items`, undefined, signal),
      replaceItems: (id: string, items: T.PriceListItemInput[]) =>
        put<T.PriceListItem[]>(`/price-lists/${id}/items`, { items }),
    },

    customers: {
      list: (query: ListParams & { customer_type?: string; status?: string; territory_id?: string }, signal?: Signal) =>
        get<T.Page<T.Customer>>("/customers", query, signal),
      get: (id: string, signal?: Signal) => get<T.Customer>(`/customers/${id}`, undefined, signal),
      create: (body: T.CustomerInput) => post<T.Customer>("/customers", body),
      update: (id: string, body: T.CustomerInput) => put<T.Customer>(`/customers/${id}`, body),
      ledger: (id: string, query: DateRange, signal?: Signal) =>
        get<T.PartyLedger>(`/customers/${id}/ledger`, query, signal),
      advance: (id: string, signal?: Signal) => get<T.CustomerAdvance>(`/customers/${id}/advance`, undefined, signal),
      applyAdvance: (id: string, body: T.ApplyAdvanceRequest, key: string) =>
        post<T.ApplyAdvanceResult>(`/customers/${id}/apply-advance`, body, key),
    },
    suppliers: {
      list: (query: ListParams & { status?: string }, signal?: Signal) =>
        get<T.Page<T.Supplier>>("/suppliers", query, signal),
      get: (id: string, signal?: Signal) => get<T.Supplier>(`/suppliers/${id}`, undefined, signal),
      create: (body: T.SupplierInput) => post<T.Supplier>("/suppliers", body),
      update: (id: string, body: T.SupplierInput) => put<T.Supplier>(`/suppliers/${id}`, body),
      ledger: (id: string, query: DateRange, signal?: Signal) =>
        get<T.PartyLedger>(`/suppliers/${id}/ledger`, query, signal),
    },

    warehouses: {
      list: (signal?: Signal) => get<T.Warehouse[]>("/warehouses", undefined, signal),
      create: (body: T.WarehouseInput) => post<T.Warehouse>("/warehouses", body),
      update: (id: string, body: T.WarehouseInput) => put<T.Warehouse>(`/warehouses/${id}`, body),
    },
    stock: {
      list: (
        query: ListParams & { warehouse_id?: string; variant_id?: string; low?: boolean; expiring_days?: number },
        signal?: Signal,
      ) => get<T.Page<T.StockRow>>("/stock", query, signal),
      movements: (query: ListParams & { variant_id?: string; warehouse_id?: string; kind?: string }, signal?: Signal) =>
        get<T.Page<T.StockMovement>>("/stock/movements", query, signal),
      adjust: (body: T.AdjustmentRequest, key: string) => post<T.Created>("/stock/adjustments", body, key),
      transfer: (body: T.TransferRequest, key: string) => post<T.Created>("/stock/transfers", body, key),
    },
    purchaseOrders: {
      list: (query: ListParams & { status?: string; supplier_id?: string }, signal?: Signal) =>
        get<T.Page<T.PurchaseOrder>>("/purchase-orders", query, signal),
      get: (id: string, signal?: Signal) => get<T.PurchaseOrder>(`/purchase-orders/${id}`, undefined, signal),
      create: (body: T.PurchaseOrderInput, key: string) => post<T.PurchaseOrder>("/purchase-orders", body, key),
      cancel: (id: string, key: string) => post<T.PurchaseOrder>(`/purchase-orders/${id}/cancel`, {}, key),
    },
    goodsReceipts: {
      list: (query: ListParams, signal?: Signal) => get<T.Page<T.GoodsReceipt>>("/goods-receipts", query, signal),
      create: (body: T.GoodsReceiptInput, key: string) => post<T.GoodsReceipt>("/goods-receipts", body, key),
    },

    orders: {
      quote: (body: T.OrderInput, signal?: Signal) => http.api<T.Quote>("POST", "/orders/quote", { body, signal }),
      list: (
        query: ListParams & DateRange & { status?: string; channel?: string; customer_id?: string },
        signal?: Signal,
      ) => get<T.Page<T.OrderSummary>>("/orders", query, signal),
      get: (id: string, signal?: Signal) => get<T.Order>(`/orders/${id}`, undefined, signal),
      create: (body: T.OrderInput & { id: string }) => post<T.Order>("/orders", body, body.id),
      approve: (id: string, body: T.ApproveOrderRequest, key: string) =>
        post<T.Order>(`/orders/${id}/approve`, body, key),
      cancel: (id: string, reason: string, key: string) => post<T.Order>(`/orders/${id}/cancel`, { reason }, key),
      invoice: (id: string, key: string) => post<T.Invoice>(`/orders/${id}/invoice`, {}, key),
      dispatch: (id: string, body: T.DispatchRequest, key: string) =>
        post<T.Order>(`/orders/${id}/dispatch`, body, key),
      deliver: (id: string, key: string) => post<T.Order>(`/orders/${id}/deliver`, {}, key),
    },
    invoices: {
      list: (query: ListParams & DateRange & { customer_id?: string; payment_status?: string }, signal?: Signal) =>
        get<T.Page<T.InvoiceSummary>>("/invoices", query, signal),
      get: (id: string, signal?: Signal) => get<T.Invoice>(`/invoices/${id}`, undefined, signal),
      return: (id: string, body: T.ReturnRequest, key: string) =>
        post<T.CreditNote>(`/invoices/${id}/returns`, body, key),
    },
    creditNotes: (query: ListParams, signal?: Signal) => get<T.Page<T.CreditNote>>("/credit-notes", query, signal),
    pos: { sell: (body: T.PosSaleInput) => post<T.PosSaleResult>("/pos/sales", body, body.id) },

    payments: {
      list: (query: ListParams & { direction?: string; party_id?: string; method?: string }, signal?: Signal) =>
        get<T.Page<T.Payment>>("/payments", query, signal),
      create: (body: T.PaymentInput & { id: string }) => post<T.Payment>("/payments", body, body.id),
    },
    reports: {
      dashboard: (query: DateRange, signal?: Signal) => get<T.DashboardSummary>("/reports/dashboard", query, signal),
      gstSummary: (query: DateRange, signal?: Signal) => get<T.GstSummary>("/reports/gst-summary", query, signal),
      receivablesAging: (signal?: Signal) =>
        get<T.ReceivableAgingRow[]>("/reports/receivables-aging", undefined, signal),
      trialBalance: (asOf?: string, signal?: Signal) =>
        get<T.TrialBalance>("/accounting/trial-balance", { as_of: asOf }, signal),
      closedPeriod: (signal?: Signal) => get<T.ClosedPeriod>("/accounting/closed-period", undefined, signal),
      closePeriod: (body: T.ClosedPeriod) => put<T.ClosedPeriod>("/accounting/closed-period", body),
    },

    visits: {
      list: (query: ListParams & DateRange & { user_id?: string; customer_id?: string }, signal?: Signal) =>
        get<T.Page<T.Visit>>("/visits", query, signal),
      create: (body: T.VisitInput & { id: string }) => post<T.Visit>("/visits", body, body.id),
    },
    sync: {
      devices: (signal?: Signal) => get<T.Device[]>("/sync/devices", undefined, signal),
      registerDevice: (body: T.DeviceInput) => post<T.Device>("/sync/devices", body),
      updateDevice: (id: string, body: T.DeviceUpdate) => put<T.Device>(`/sync/devices/${id}`, body),
      push: (body: T.PushRequest) => post<T.PushResponse>("/sync/push", body),
      pull: (query: { cursor?: string; limit?: number }, signal?: Signal) =>
        get<T.PullResponse>("/sync/pull", query, signal),
      stock: (warehouseId?: string, signal?: Signal) =>
        get<T.StockLevel[]>("/sync/stock", { warehouse_id: warehouseId }, signal),
      rejected: (query: ListParams, signal?: Signal) =>
        get<T.Page<T.RejectedMutation>>("/sync/rejected", query, signal),
      resolveRejected: (mutationId: string, note: string) =>
        post<void>(`/sync/rejected/${mutationId}/resolve`, { note }),
    },

    marketing: {
      segments: {
        list: (query: ListParams, signal?: Signal) => mGet<T.Page<T.Segment>>("/segments", query, signal),
        create: (body: T.SegmentInput) => mSend<T.Segment>("POST", "/segments", body),
        update: (id: string, body: T.SegmentInput) => mSend<T.Segment>("PUT", `/segments/${id}`, body),
        remove: (id: string) => mSend<void>("DELETE", `/segments/${id}`),
        preview: (body: { rules: T.SegmentRules; channel?: T.MarketingChannel }) =>
          mSend<T.SegmentPreview>("POST", "/segments/preview", body),
      },
      campaigns: {
        list: (query: ListParams, signal?: Signal) => mGet<T.Page<T.Campaign>>("/campaigns", query, signal),
        get: (id: string, signal?: Signal) => mGet<T.Campaign>(`/campaigns/${id}`, undefined, signal),
        create: (body: T.CampaignInput, key: string) => mSend<T.Campaign>("POST", "/campaigns", body, key),
        update: (id: string, body: T.CampaignInput) => mSend<T.Campaign>("PUT", `/campaigns/${id}`, body),
        schedule: (id: string, scheduledAt: string | null, key: string) =>
          mSend<T.Campaign>("POST", `/campaigns/${id}/schedule`, { scheduled_at: scheduledAt }, key),
        cancel: (id: string) => mSend<T.Campaign>("POST", `/campaigns/${id}/cancel`, {}),
        messages: (id: string, query: ListParams & { status?: string }, signal?: Signal) =>
          mGet<T.Page<T.CampaignMessage>>(`/campaigns/${id}/messages`, query, signal),
      },
      suppressions: {
        list: (query: ListParams, signal?: Signal) => mGet<T.Page<T.Suppression>>("/suppressions", query, signal),
        create: (body: T.SuppressionInput) => mSend<T.Suppression>("POST", "/suppressions", body),
        remove: (id: string) => mSend<void>("DELETE", `/suppressions/${id}`),
      },
      insights: {
        /** Customers due for a reorder, up to `within_days` ahead. */
        repeatPurchase: (query: ListParams & { within_days?: number }, signal?: Signal) =>
          mGet<T.RepeatPurchasePage>("/insights/repeat-purchase", query, signal),
        customers: (query: ListParams, signal?: Signal) =>
          mGet<T.Page<T.CustomerScore>>("/insights/customers", query, signal),
        demandForecast: (query: ListParams & { days?: number }, signal?: Signal) =>
          mGet<T.DemandForecastPage>("/insights/demand-forecast", query, signal),
      },
      providers: (signal?: Signal) => mGet<T.ProviderInfo[]>("/providers", undefined, signal),
    },
  };
}

export type Api = ReturnType<typeof createApi>;
