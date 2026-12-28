import { describe, expect, it } from "vitest";
import {
  amountInWords,
  change,
  fiscalYearStart,
  formatDate,
  formatExpiry,
  inr,
  inrCompact,
  isGstin,
  presetRange,
  qty,
  sum,
  toCsv,
  today,
  zonedToUtc,
} from ".";

describe("money", () => {
  it("groups in lakhs and crores", () => {
    expect(inr("0")).toBe("₹0.00");
    expect(inr("999.5")).toBe("₹999.50");
    expect(inr("1000")).toBe("₹1,000.00");
    expect(inr("123456.78")).toBe("₹1,23,456.78");
    expect(inr("9999999999999.99")).toBe("₹99,99,99,99,99,999.99");
  });
  it("keeps every digit that a float would lose", () => {
    expect(inr("90071992547409.93")).toBe("₹9,00,71,99,25,47,409.93");
    expect(sum(["0.1", "0.2"]).toFixed()).toBe("0.3");
  });
  it("shows negatives, but never a negative zero", () => {
    expect(inr("-1234.5")).toBe("\u2212₹1,234.50");
    expect(inr("-0.001")).toBe("₹0.00");
  });
  it("shortens large amounts", () => {
    expect(inrCompact("4520")).toBe("₹4,520");
    expect(inrCompact("420000")).toBe("₹4.2 L");
    expect(inrCompact("99999.60")).toBe("₹1 L");
    expect(inrCompact("9999999")).toBe("₹1 Cr");
    expect(inrCompact("13500000")).toBe("₹1.35 Cr");
    expect(inrCompact("-250000")).toBe("\u2212₹2.5 L");
    expect(inrCompact("100000000000")).toBe("₹10,000 Cr");
  });
  it("trims quantities", () => {
    expect(qty("12.000")).toBe("12");
    expect(qty("100")).toBe("100");
    expect(qty("-1500.250")).toBe("\u22121,500.25");
  });
  it("compares only against a positive base", () => {
    expect(change("150", "100")?.toFixed()).toBe("50");
    expect(change("150", "0")).toBeNull();
  });
});

describe("amount in words", () => {
  it.each([
    ["0", "Rupees zero only"],
    ["21", "Rupees twenty-one only"],
    ["100", "Rupees one hundred only"],
    ["1250.50", "Rupees one thousand two hundred fifty and fifty paise only"],
    ["100000", "Rupees one lakh only"],
    [
      "12345678.09",
      "Rupees one crore twenty-three lakh forty-five thousand six hundred seventy-eight and nine paise only",
    ],
    ["12500000000", "Rupees one thousand two hundred fifty crore only"],
  ])("%s", (amount, words) => expect(amountInWords(amount)).toBe(words));
});

describe("dates", () => {
  it("uses the organization's day, not the browser's", () => {
    expect(today("Asia/Kolkata", new Date("2026-12-27T19:00:00Z"))).toBe("2026-12-28");
  });
  it("knows the April to March year", () => {
    expect(fiscalYearStart("2027-03-31")).toBe("2026-04-01");
    expect(presetRange("last-fy", "2026-12-28")).toEqual({ from: "2025-04-01", to: "2026-03-31" });
    expect(presetRange("last-month", "2027-01-15")).toEqual({ from: "2026-12-01", to: "2026-12-31" });
  });
  it("formats", () => {
    expect(formatDate("2026-12-28")).toBe("28 Dec 2026");
    expect(formatExpiry("2027-03-31")).toBe("03/2027");
  });
  it("converts local time to UTC", () => {
    expect(zonedToUtc("2026-12-28T18:30", "Asia/Kolkata")).toBe("2026-12-28T13:00:00.000Z");
  });
});

describe("csv", () => {
  const one = (value: string, numeric = false) => toCsv([value], [{ header: "x", value: (v) => v, numeric }]);
  it.each(["=1+1", "+91", "-2+3", "@SUM(A1)", "\t=1", "  =1", "\uFF1D1"])("neutralises %j", (v) => {
    expect(one(v).split("\r\n")[1]).toMatch(/^"?'/);
  });
  it("leaves real numbers alone, and only those", () => {
    expect(one("-120.50", true)).toBe("x\r\n-120.50\r\n");
    expect(one("-1+cmd", true)).toBe("x\r\n'-1+cmd\r\n");
  });
  it("quotes", () => expect(one('a "b", c')).toBe('x\r\n"a ""b"", c"\r\n'));
});

it("checks GSTINs like the server does", () => {
  expect(isGstin("27AAPFU0939F1ZV")).toBe(true);
  expect(isGstin("27AAPFU0939F1ZW")).toBe(false);
  expect(isGstin("27aapfu0939f1zv")).toBe(false);
});
