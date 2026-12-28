import { beforeEach, describe, expect, it } from "vitest";
import { loadCart, newCart, saveCart } from "./cart";
import { quickCash, settle, type TenderEntry } from "./tender";

const pay = (method: TenderEntry["method"], amount: string, reference = ""): TenderEntry => ({
  method,
  amount,
  reference,
});

describe("settle", () => {
  it("gives change for cash and never sends a tender above the bill", () => {
    const r = settle("1448.00", [pay("cash", "2000")], "0");
    expect(r.tenders).toEqual([{ method: "cash", amount: "1448.00", reference: null }]);
    expect(r.change.toFixed(2)).toBe("552.00");
    expect(r.problem).toBeNull();
  });

  it("takes the exact digital amount first and cash for the rest", () => {
    const r = settle("105.30", [pay("cash", "100"), pay("upi", "55.10", " 4431 ")], "0");
    expect(r.tenders).toEqual([
      { method: "cash", amount: "50.20", reference: null },
      { method: "upi", amount: "55.10", reference: "4431" },
    ]);
    expect(r.change.toFixed(2)).toBe("49.80");
  });

  it("adds paise exactly", () => {
    const r = settle("0.30", [pay("upi", "0.10"), pay("card", "0.20")], "0");
    expect(r.balance.toFixed(2)).toBe("0.00");
    expect(r.problem).toBeNull();
  });

  it("refuses change on digital payments", () => {
    expect(settle("100", [pay("upi", "100.01")], null).problem).toMatch(/cannot be more/);
  });

  it("refuses an unpaid balance for a walk-in and above the credit left", () => {
    expect(settle("100", [pay("cash", "99.99")], "0").problem).toBe("The bill is not fully paid.");
    expect(settle("100", [], "99.99").problem).toMatch(/₹99\.99/);
    expect(settle("100", [], "100").problem).toBeNull();
    expect(settle("100", [], null).balance.toFixed(2)).toBe("100.00");
  });

  it.each(["abc", "-5", "1.005", "1,000"])("refuses the amount %s", (amount) => {
    const r = settle("100", [pay("cash", amount)], null);
    expect(r.problem).toMatch(/Enter amounts/);
    expect(r.tenders).toEqual([]);
  });
});

it("suggests notes that cover the bill, without repeats", () => {
  expect(quickCash("1448")).toEqual(["1448", "1450", "1500", "2000"]);
  expect(quickCash("100")).toEqual(["100", "500", "2000"]);
  expect(quickCash("0")).toEqual([]);
});

describe("the open bill", () => {
  beforeEach(() => sessionStorage.clear());
  const line = { key: "a" } as never;

  it("survives a reload with the same sale id, per user", () => {
    const cart = { ...newCart(), lines: [line] };
    saveCart("u1", cart);
    expect(loadCart("u1")).toEqual(cart);
    expect(loadCart("u2").id).not.toBe(cart.id);
  });

  it("is forgotten once empty, and damaged storage starts a new one", () => {
    saveCart("u1", { ...newCart(), lines: [line] });
    saveCart("u1", newCart());
    expect(sessionStorage).toHaveLength(0);
    sessionStorage.setItem("businessos.cart.u1", "{oops");
    expect(loadCart("u1").lines).toEqual([]);
  });
});
