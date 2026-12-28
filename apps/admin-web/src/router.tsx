import type { Permission } from "@businessos/api-client";
import { Button, EmptyState, ErrorState, PageSkeleton } from "@businessos/ui";
import type { ComponentType } from "react";
import {
  Link,
  Navigate,
  Outlet,
  createBrowserRouter,
  useLocation,
  useRouteError,
  type RouteObject,
} from "react-router";
import { homeFor } from "./shell/nav";
import { Shell } from "./shell/shell";
import { useCan, useSession } from "./lib/session-store";

function Gate() {
  const session = useSession();
  const { pathname, search } = useLocation();
  if (session.status === "loading") {
    return (
      <div className="mx-auto max-w-4xl p-8">
        <PageSkeleton />
      </div>
    );
  }
  if (session.status !== "ready") {
    const next = pathname === "/" ? "" : `?next=${encodeURIComponent(pathname + search)}`;
    return <Navigate to={`/login${next}`} replace />;
  }
  return <Outlet />;
}

function Home() {
  const to = homeFor(useCan());
  return to ? (
    <Navigate to={to} replace />
  ) : (
    <EmptyState title="Nothing to show yet">Your role has no permissions. Ask an administrator to add some.</EmptyState>
  );
}

function RouteError() {
  const error = useRouteError();
  // A deploy replaces the chunks that an open tab still refers to.
  const outdated =
    error instanceof TypeError && /dynamically imported module|module script|Failed to fetch/i.test(error.message);
  return (
    <ErrorState
      error={outdated ? new Error("BusinessOS was updated, or the connection dropped. Reload to continue.") : error}
      onRetry={() => window.location.reload()}
    />
  );
}

const NotFound = () => (
  <EmptyState
    title="Page not found"
    action={
      <Button asChild>
        <Link to="/">Go to the start page</Link>
      </Button>
    }
  >
    The address may be mistyped, or the page has moved.
  </EmptyState>
);

type Loader<M> = () => Promise<M>;
/** A lazily loaded page that needs any of the given permissions. */
function page<M extends Record<K, ComponentType>, K extends string>(
  path: string,
  any: Permission[],
  load: Loader<M>,
  name: K,
): RouteObject {
  return {
    path,
    lazy: async () => {
      const Page: ComponentType = (await load())[name];
      return {
        Component: function Guarded() {
          const can = useCan();
          return any.length === 0 || can(...any) ? (
            <Page />
          ) : (
            <EmptyState title="You do not have access to this page">
              Ask an administrator if you need it for your work.
            </EmptyState>
          );
        },
      };
    },
  };
}

const auth = () => import("./routes/auth");
const products = () => import("./routes/products");
const priceLists = () => import("./routes/price-lists");
const parties = () => import("./routes/parties");
const orders = () => import("./routes/orders");
const orderForm = () => import("./routes/order-form");
const invoices = () => import("./routes/invoices");
const invoicePrint = () => import("./routes/invoice-print");
const payments = () => import("./routes/payments");
const stock = () => import("./routes/stock");
const stockForms = () => import("./routes/stock-forms");
const purchases = () => import("./routes/purchases");
const purchaseForms = () => import("./routes/purchase-forms");
const marketing = () => import("./routes/marketing");
const segments = () => import("./routes/segments");
const reports = () => import("./routes/reports");
const settings = () => import("./routes/settings");
const access = () => import("./routes/access");

export const router = createBrowserRouter([
  {
    ErrorBoundary: RouteError,
    HydrateFallback: () => null,
    children: [
      { path: "/login", lazy: async () => ({ Component: (await auth()).LoginPage }) },
      { path: "/register", lazy: async () => ({ Component: (await auth()).RegisterPage }) },
      {
        Component: Gate,
        children: [
          page("/invoices/:id/print", ["invoices.read", "pos.sell"], invoicePrint, "InvoicePrintPage"),
          {
            Component: Shell,
            children: [
              {
                ErrorBoundary: RouteError,
                children: [
                  { index: true, Component: Home },
                  page("dashboard", ["reports.read"], () => import("./routes/dashboard"), "DashboardPage"),
                  page("pos", ["pos.sell"], () => import("./routes/pos/pos"), "PosPage"),

                  page("products", ["products.read"], products, "ProductsPage"),
                  page("products/new", ["products.write"], products, "ProductCreatePage"),
                  page("products/:id", ["products.read"], products, "ProductPage"),
                  page("categories", ["products.read"], products, "CategoriesPage"),
                  page("price-lists", ["pricing.read"], priceLists, "PriceListsPage"),
                  page("price-lists/:id", ["pricing.read"], priceLists, "PriceListPage"),

                  page("customers", ["customers.read"], parties, "CustomersPage"),
                  page("customers/:id", ["customers.read"], parties, "CustomerPage"),
                  page("suppliers", ["suppliers.read"], parties, "SuppliersPage"),
                  page("suppliers/:id", ["suppliers.read"], parties, "SupplierPage"),

                  page("orders", ["orders.read"], orders, "OrdersPage"),
                  page("orders/new", ["orders.create"], orderForm, "OrderCreatePage"),
                  page("orders/:id", ["orders.read"], orders, "OrderPage"),
                  page("invoices", ["invoices.read", "pos.sell"], invoices, "InvoicesPage"),
                  page("invoices/:id", ["invoices.read", "pos.sell"], invoices, "InvoicePage"),
                  page("credit-notes", ["invoices.read"], invoices, "CreditNotesPage"),
                  page("payments", ["payments.read"], payments, "PaymentsPage"),
                  page("visits", ["visits.create"], () => import("./routes/visits"), "VisitsPage"),

                  page("stock", ["inventory.read"], stock, "StockPage"),
                  page("stock/movements", ["inventory.read"], stock, "MovementsPage"),
                  page("stock/adjust", ["inventory.write"], stockForms, "AdjustPage"),
                  page("stock/transfer", ["inventory.write"], stockForms, "TransferPage"),
                  page("warehouses", ["inventory.read"], stock, "WarehousesPage"),
                  page("purchases", ["purchases.read"], purchases, "PurchaseOrdersPage"),
                  page("purchases/new", ["purchases.write"], purchaseForms, "PurchaseOrderCreatePage"),
                  page("purchases/:id", ["purchases.read"], purchases, "PurchaseOrderPage"),
                  page("goods-receipts", ["purchases.read"], purchases, "GoodsReceiptsPage"),
                  page("goods-receipts/new", ["purchases.write"], purchaseForms, "GoodsReceiptCreatePage"),

                  page("marketing", ["marketing.read"], marketing, "CampaignsPage"),
                  page("marketing/campaigns/:id", ["marketing.read"], marketing, "CampaignPage"),
                  page("marketing/segments", ["marketing.read"], segments, "SegmentsPage"),
                  page("marketing/suppressions", ["marketing.manage"], marketing, "SuppressionsPage"),
                  page("marketing/insights", ["marketing.read"], () => import("./routes/insights"), "InsightsPage"),

                  page("reports", ["reports.read", "accounting.read"], reports, "ReportsPage"),
                  page("reports/gst", ["reports.read"], reports, "GstPage"),
                  page("reports/aging", ["reports.read"], reports, "AgingPage"),
                  page("reports/trial-balance", ["accounting.read"], reports, "TrialBalancePage"),

                  page("settings", [], settings, "SettingsPage"),
                  page("settings/organization", ["org.manage"], settings, "OrganizationPage"),
                  page("settings/users", ["users.read"], access, "UsersPage"),
                  page("settings/roles", ["users.read"], access, "RolesPage"),
                  page("settings/territories", ["users.manage"], settings, "TerritoriesPage"),
                  page("settings/audit", ["audit.read"], settings, "AuditPage"),
                  page("settings/sync", ["sync.manage"], () => import("./routes/sync"), "SyncPage"),
                  { path: "*", Component: NotFound },
                ],
              },
            ],
          },
        ],
      },
    ],
  },
]);
