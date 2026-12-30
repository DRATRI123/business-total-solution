import type { Permission } from "@businessos/api-client";
import {
  BarChart3,
  Boxes,
  ContactRound,
  FileText,
  IndianRupee,
  LayoutDashboard,
  MapPin,
  Megaphone,
  Package,
  ReceiptText,
  ScanBarcode,
  Settings,
  ShoppingCart,
  Truck,
  type LucideIcon,
} from "lucide-react";

export interface NavItem {
  to: string;
  label: string;
  icon: LucideIcon;
  /** Any of these opens it; empty means everyone. */
  any: Permission[];
  /** Second key after G. */
  key?: string;
  keywords?: string[];
  /** Other paths that belong to this entry. */
  also?: string[];
}

export const NAV: { heading?: string; items: NavItem[] }[] = [
  {
    items: [
      {
        to: "/dashboard",
        label: "Dashboard",
        icon: LayoutDashboard,
        any: ["reports.read"],
        key: "d",
        keywords: ["home", "overview"],
      },
      {
        to: "/pos",
        label: "Counter sale",
        icon: ScanBarcode,
        any: ["pos.sell"],
        key: "b",
        keywords: ["pos", "billing", "retail", "till"],
      },
    ],
  },
  {
    heading: "Sales",
    items: [
      { to: "/orders", label: "Orders", icon: ShoppingCart, any: ["orders.read"], key: "o" },
      {
        to: "/invoices",
        label: "Invoices",
        icon: FileText,
        any: ["invoices.read", "pos.sell"],
        key: "i",
        keywords: ["bill", "gst"],
        also: ["/credit-notes"],
      },
      {
        to: "/payments",
        label: "Payments",
        icon: IndianRupee,
        any: ["payments.read"],
        key: "y",
        keywords: ["receipts", "collections"],
      },
      {
        to: "/customers",
        label: "Customers",
        icon: ContactRound,
        any: ["customers.read"],
        key: "c",
        keywords: ["distributor", "retailer", "party"],
      },
      {
        to: "/visits",
        label: "Field visits",
        icon: MapPin,
        any: ["visits.create"],
        key: "v",
        keywords: ["mr", "doctor"],
      },
    ],
  },
  {
    heading: "Goods",
    items: [
      {
        to: "/products",
        label: "Products",
        icon: Package,
        any: ["products.read"],
        key: "p",
        also: ["/categories", "/price-lists"],
      },
      {
        to: "/stock",
        label: "Stock",
        icon: Boxes,
        any: ["inventory.read"],
        key: "s",
        keywords: ["inventory", "batch", "expiry"],
        also: ["/warehouses"],
      },
      {
        to: "/purchases",
        label: "Purchases",
        icon: ReceiptText,
        any: ["purchases.read"],
        key: "u",
        keywords: ["po", "goods receipt", "grn"],
        also: ["/goods-receipts"],
      },
      { to: "/suppliers", label: "Suppliers", icon: Truck, any: ["suppliers.read"], keywords: ["vendor"] },
    ],
  },
  {
    heading: "Business",
    items: [
      {
        to: "/marketing",
        label: "Marketing",
        icon: Megaphone,
        any: ["marketing.read"],
        key: "m",
        keywords: ["campaign", "segment"],
      },
      {
        to: "/reports",
        label: "Reports",
        icon: BarChart3,
        any: ["reports.read", "accounting.read"],
        key: "r",
        keywords: ["gst", "aging", "trial balance"],
      },
      {
        to: "/settings",
        label: "Settings",
        icon: Settings,
        any: ["org.manage", "users.read", "users.manage", "audit.read", "sync.manage"],
        key: "e",
        keywords: ["users", "roles", "audit", "sync", "territories"],
      },
    ],
  },
];

/** Pages that are not in the sidebar but can be reached by name. */
export const MORE: Omit<NavItem, "icon">[] = [
  { to: "/orders/new", label: "New order", any: ["orders.create"], keywords: ["create"] },
  { to: "/products/new", label: "New product", any: ["products.write"], keywords: ["create"] },
  { to: "/purchases/new", label: "New purchase order", any: ["purchases.write"], keywords: ["create", "po"] },
  { to: "/goods-receipts/new", label: "Receive goods", any: ["purchases.write"], keywords: ["grn", "purchase"] },
  {
    to: "/stock/adjust",
    label: "Adjust stock",
    any: ["inventory.write"],
    keywords: ["opening stock", "damage", "count"],
  },
  { to: "/stock/transfer", label: "Transfer stock", any: ["inventory.write"] },
  { to: "/categories", label: "Categories", any: ["products.read"] },
  { to: "/price-lists", label: "Price lists", any: ["pricing.read"] },
  { to: "/credit-notes", label: "Credit notes", any: ["invoices.read"], keywords: ["returns"] },
  { to: "/stock/movements", label: "Stock movements", any: ["inventory.read"] },
  { to: "/warehouses", label: "Warehouses", any: ["inventory.read"] },
  { to: "/goods-receipts", label: "Goods receipts", any: ["purchases.read"], keywords: ["grn"] },
  { to: "/reports/gst", label: "GST summary", any: ["reports.read"], keywords: ["hsn", "gstr"] },
  { to: "/reports/aging", label: "Receivables aging", any: ["reports.read"], keywords: ["outstanding"] },
  { to: "/reports/trial-balance", label: "Trial balance", any: ["accounting.read"], keywords: ["accounts"] },
  { to: "/marketing/segments", label: "Customer segments", any: ["marketing.read"] },
  {
    to: "/marketing/insights",
    label: "Marketing insights",
    any: ["marketing.read"],
    keywords: ["rfm", "forecast", "reorder"],
  },
  { to: "/settings/organization", label: "Organization settings", any: ["org.manage"] },
  { to: "/settings/users", label: "Users", any: ["users.read"] },
  { to: "/settings/roles", label: "Roles and permissions", any: ["users.read"] },
  { to: "/settings/territories", label: "Territories", any: ["users.manage"] },
  { to: "/settings/sync", label: "Sync issues", any: ["sync.manage"], keywords: ["offline", "rejected"] },
  { to: "/settings/audit", label: "Audit log", any: ["audit.read"] },
];

export const isActive = (item: Pick<NavItem, "to" | "also">, path: string) =>
  [item.to, ...(item.also ?? [])].some((p) => path === p || path.startsWith(`${p}/`));

/** First page a user may open; used as home. */
export const homeFor = (can: (...p: Permission[]) => boolean) =>
  NAV.flatMap((g) => g.items).find((i) => can(...i.any))?.to ?? null;
