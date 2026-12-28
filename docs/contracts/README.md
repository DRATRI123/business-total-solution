# API contract

**Source of truth for bodies:** `crates/contracts` (Rust). OpenAPI is generated from it
(`cargo run -p businessos-server -- openapi`), and TypeScript types are generated from that.
**Source of truth for routes:** the table below. Only the orchestrator (Agent 00) changes either.

## Conventions
- Base path `/api/v1`. JSON only. `Authorization: Bearer <access token>` unless marked public.
- Ids are UUIDs (v7 from the server). Clients may generate them where an input has `id`.
- **Money, quantities and rates are JSON strings** (`"1250.50"`). Never parse them into floats for arithmetic, and do not
  rely on trailing zeros (zero may arrive as `"0"`): format on display.
- Timestamps are RFC 3339 UTC. Dates are `YYYY-MM-DD` in the organization's timezone.
- Lists take `q`, `page`, `per_page` plus the filters shown, and return `Page<T>`. Newest first unless stated.
- `PUT` replaces the whole resource. Versioned resources need the `version` that was read.
- Creates return 201 with the full resource; other writes return 200 with the resource, or 204.
- Money or stock writes are idempotent: by body `id` when present, else by a mandatory `Idempotency-Key` header.

## Errors: `ErrorBody`
| HTTP | code | meaning |
|---|---|---|
| 401 | UNAUTHORIZED | missing/expired token or wrong credentials |
| 403 | FORBIDDEN | permission missing |
| 404 | NOT_FOUND | also for records of another organization, or not visible to the caller |
| 409 | DUPLICATE, VERSION_CONFLICT, INVALID_STATE, IDEMPOTENCY_MISMATCH | |
| 409 | INSUFFICIENT_STOCK, CREDIT_LIMIT_EXCEEDED, CUSTOMER_NOT_APPROVED | business refusals |
| 409 | PERIOD_CLOSED | the books are closed up to a later date than the document's |
| 409 | SYNC_RESET | the pull cursor belongs to a database that has since been restored, or the user's readable records changed; drop the cursor and resync fully |
| 409 | RETRY | lock contention; safe to retry |
| 422 | VALIDATION_FAILED | `fields` maps field to problem |
| 429 | RATE_LIMITED | |
| 500 | INTERNAL | details only in server logs |

## Routes
Permission in brackets. `A03`/`A05` = owning agent.

### Auth (done)
`POST /auth/register` public · `POST /auth/login` public · `POST /auth/refresh` · `POST /auth/logout` · `GET /auth/me`
Browsers get the refresh token as an HttpOnly cookie. Native clients send `X-Client-Type: native` and get it in the body.

### Organization (A03, `organizations/`)
| Route | Body → Response | Permission |
|---|---|---|
| GET, PUT `/organization` | OrganizationInput → Organization | any / org.manage |
| GET `/users` | Page\<User\> | users.read |
| POST `/users`, PUT `/users/{id}` | CreateUserRequest, UpdateUserRequest → User | users.manage |
| GET `/roles`; POST `/roles`; PUT `/roles/{id}` | RoleInput → Role | users.read / users.manage |
| GET, POST `/territories` | TerritoryInput → Territory (GET returns a plain array) | any / users.manage |
| GET `/audit-log?entity=&entity_id=` | Page\<AuditEntry\> | audit.read |

A user can never grant permissions they do not hold, edit a system role, or remove the last active Owner.

### Catalogue (A03, `products/`, `pricing/`)
| Route | Body → Response | Permission |
|---|---|---|
| GET `/categories` (array); POST; PUT `/categories/{id}` | CategoryInput → Category | products.read / write |
| GET `/products?category_id=&active=` ; GET `/products/{id}` | Page\<Product\>, Product | products.read |
| POST `/products`, PUT `/products/{id}` | ProductInput → Product | products.write |
| GET `/catalog?q=&barcode=` | Page\<CatalogItem\>, active only, by name | products.read |
| GET `/price-lists` (array); POST; PUT `/price-lists/{id}` | PriceListInput → PriceList | pricing.read / write |
| GET, PUT `/price-lists/{id}/items` | PriceListItemsInput → array of PriceListItem | pricing.read / write |

### Parties (A03, `parties/`)
| Route | Body → Response | Permission |
|---|---|---|
| GET `/customers?customer_type=&status=&territory_id=`; GET `/customers/{id}` | Page\<Customer\> | customers.read |
| POST `/customers`, PUT `/customers/{id}` | CustomerInput → Customer | customers.write |
| GET `/customers/{id}/ledger?from=&to=` | PartyLedger | payments.read |
| same three for `/suppliers` | SupplierInput → Supplier | suppliers.* / payments.read |

### Inventory and purchasing (A03)
| Route | Body → Response | Permission |
|---|---|---|
| GET `/warehouses` (array); POST; PUT `/warehouses/{id}` | WarehouseInput → Warehouse | inventory.read / write |
| GET `/stock?warehouse_id=&variant_id=&low=&expiring_days=` | Page\<StockRow\>, by name | inventory.read |
| GET `/stock/movements?variant_id=&warehouse_id=&kind=` | Page\<StockMovement\> | inventory.read |
| POST `/stock/adjustments` | AdjustmentRequest → Created | inventory.write |
| POST `/stock/transfers` | TransferRequest → Created | inventory.write |
| GET `/purchase-orders?status=&supplier_id=`; GET `/{id}`; POST | PurchaseOrderInput → PurchaseOrder | purchases.read / write |
| POST `/purchase-orders/{id}/cancel` | → PurchaseOrder (only while nothing is received) | purchases.write |
| GET, POST `/goods-receipts` | GoodsReceiptInput → GoodsReceipt | purchases.read / write |

### Sales (A05, `sales/`, `invoicing/`)
| Route | Body → Response | Permission |
|---|---|---|
| POST `/orders/quote` | OrderInput → Quote | orders.create or pos.sell |
| GET `/orders?status=&channel=&customer_id=&from=&to=`; GET `/orders/{id}` | Page\<OrderSummary\>, Order | orders.read (own only without orders.read_all) |
| POST `/orders` | OrderInput → Order | orders.create |
| POST `/orders/{id}/approve` | ApproveOrderRequest → Order | orders.approve |
| POST `/orders/{id}/cancel` | CancelOrderRequest → Order | orders.approve, or the creator while pending |
| POST `/orders/{id}/invoice` | → Invoice | invoices.create |
| POST `/orders/{id}/dispatch`, `/orders/{id}/deliver` | DispatchRequest → Order | orders.fulfil |
| GET `/invoices?customer_id=&payment_status=&from=&to=`; GET `/invoices/{id}` | Page\<InvoiceSummary\>, Invoice | invoices.read, or pos.sell for own POS bills |
| POST `/invoices/{id}/returns` | ReturnRequest → CreditNote | returns.create |
| GET `/credit-notes` | Page\<CreditNote\> | invoices.read |
| POST `/pos/sales` | PosSaleInput → PosSaleResult | pos.sell |

### Finance (A05 `payments/`; A03 `accounting/`, `reports/`)
| Route | Body → Response | Permission |
|---|---|---|
| GET `/payments?direction=&party_id=&method=` | Page\<Payment\> | payments.read |
| POST `/payments` | PaymentInput → Payment | payments.create (direction `out` also needs purchases.write or accounting.read) |
| GET `/customers/{id}/advance` (A05) | CustomerAdvance | payments.read |
| POST `/customers/{id}/apply-advance` (A05) | ApplyAdvanceRequest → ApplyAdvanceResult | payments.create |
| GET `/accounting/trial-balance?as_of=` | TrialBalance | accounting.read |
| GET `/accounting/closed-period` | ClosedPeriod | accounting.read |
| PUT `/accounting/closed-period` | ClosedPeriod -> ClosedPeriod | accounting.close |
| GET `/reports/dashboard?from=&to=` | DashboardSummary | reports.read |
| GET `/reports/gst-summary?from=&to=` | GstSummary | reports.read |
| GET `/reports/receivables-aging` | array of ReceivableAgingRow | reports.read |

### Field and sync (A05, `visits/`, `sync/`)
| Route | Body → Response | Permission |
|---|---|---|
| GET `/visits?user_id=&customer_id=&from=&to=`; POST | VisitInput → Visit | visits.create (own only without visits.read_all) |
| GET, POST `/sync/devices` | DeviceInput → Device (GET: array) | pos.sell |
| PUT `/sync/devices/{id}` | DeviceUpdate → Device | sync.manage |
| POST `/sync/push` | PushRequest → PushResponse | per mutation, same as the online route |
| GET `/sync/pull?cursor=&limit=` | PullResponse | products.read; entities the caller may not read are omitted |
| GET `/sync/stock?warehouse_id=` | array of StockLevel | inventory.read |
| GET `/sync/rejected`; POST `/sync/rejected/{mutation_id}/resolve` | Page\<RejectedMutation\>; ResolveRejectedRequest → 204 | sync.manage |

A customer also appears in `/sync/pull` whenever their ledger balance moves, so offline credit checks stay current.

## Changing the contract
Propose in your completion report. Agent 00 edits `crates/contracts` and this file together, regenerates
types, and names the affected agents in `docs/DECISIONS.md`. `/api/v1` changes are additive once released.
