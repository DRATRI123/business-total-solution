import type { PaymentMethod } from "@businessos/api-client";
import type { Line } from "../order-form";
import type { TenderEntry } from "./tender";

export interface Cart {
  /** Id of the sale. It stays with the bill across retries and page reloads, so the bill can never be made twice. */
  id: string;
  /** null is the walk-in customer. */
  customer: { id: string; name: string } | null;
  lines: Line[];
  entries: TenderEntry[];
}

export const blankEntry = (method: PaymentMethod = "cash"): TenderEntry => ({ method, amount: "", reference: "" });
export const newCart = (): Cart => ({ id: crypto.randomUUID(), customer: null, lines: [], entries: [blankEntry()] });

const key = (userId: string) => `businessos.cart.${userId}`;

/** This tab only: two tills open side by side keep separate bills. */
export function loadCart(userId: string): Cart {
  try {
    const cart = JSON.parse(sessionStorage.getItem(key(userId)) ?? "null") as Cart | null;
    if (cart?.id && Array.isArray(cart.lines) && Array.isArray(cart.entries)) return cart;
  } catch {
    // Storage is off or holds something else.
  }
  return newCart();
}
export function saveCart(userId: string, cart: Cart) {
  try {
    if (cart.lines.length) sessionStorage.setItem(key(userId), JSON.stringify(cart));
    else sessionStorage.removeItem(key(userId));
  } catch {
    // The bill still works, it just does not survive a reload.
  }
}
