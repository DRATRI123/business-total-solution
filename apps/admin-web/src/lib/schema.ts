import { dec, isDecimal, isGstin } from "@businessos/format";
import { z } from "zod";

/** Forms hold strings; these turn them into what the API expects (blank becomes null). */
export const text = (max = 200, message = "Required") =>
  z.string().trim().min(1, message).max(max, `At most ${max} characters`);
export const optionalText = (max = 500) =>
  z
    .string()
    .trim()
    .max(max, `At most ${max} characters`)
    .transform((v) => v || null);
export const email = z.string().trim().min(1, "Required").pipe(z.email("Enter a valid email address"));
export const optionalEmail = z
  .string()
  .trim()
  .refine((v) => !v || z.email().safeParse(v).success, "Enter a valid email address")
  .transform((v) => v || null);
export const optionalPhone = z
  .string()
  .trim()
  .refine((v) => {
    const digits = v.replace(/\D/g, "").length;
    return !v || (/^[\d\s+()-]+$/.test(v) && digits >= 7 && digits <= 15);
  }, "Enter a valid phone number")
  .transform((v) => v || null);
export const optionalGstin = z
  .string()
  .trim()
  .toUpperCase()
  .refine((v) => !v || isGstin(v), "This is not a valid GSTIN. Check each character")
  .transform((v) => v || null);
export const stateCode = z.string().min(1, "Choose a state");
export const password = z.string().min(10, "At least 10 characters").max(128, "At most 128 characters");
export const id = (message: string) => z.string().min(1, message);
export const optionalId = z.string().transform((v) => v || null);
export const optionalDate = z.string().transform((v) => v || null);

interface DecimalRules {
  places?: number;
  min?: number;
  max?: number;
  /** Value must be above `min`, not equal to it. */
  above?: boolean;
  signed?: boolean;
}

const decimalProblem = (v: string, { places = 2, min = 0, max, above, signed }: DecimalRules) => {
  if (!isDecimal(v)) return "Enter a number";
  const n = dec(v);
  if ((v.split(".")[1]?.replace(/0+$/, "").length ?? 0) > places)
    return places ? `At most ${places} decimals` : "Enter a whole number";
  if (signed) return n.eq(0) ? "Cannot be zero" : null;
  if (above ? n.lte(min) : n.lt(min)) return above ? `Must be more than ${min}` : `Must be at least ${min}`;
  if (max !== undefined && n.gt(max)) return `Must be at most ${max}`;
  return null;
};
const plain = (v: string) => v.trim().replaceAll(",", "");

export const decimal = (rules: DecimalRules = {}) =>
  z
    .string()
    .transform(plain)
    .superRefine((v, ctx) => {
      const message = v ? decimalProblem(v, rules) : "Required";
      if (message) ctx.addIssue({ code: "custom", message });
    });
export const optionalDecimal = (rules: DecimalRules = {}) =>
  z
    .string()
    .transform(plain)
    .superRefine((v, ctx) => {
      const message = v && decimalProblem(v, rules);
      if (message) ctx.addIssue({ code: "custom", message });
    })
    .transform((v) => v || null);
export const quantity = decimal({ places: 3, above: true });
export const wholeNumber = (max = 365) => decimal({ places: 0, max }).transform(Number);
export const HSN = z
  .string()
  .trim()
  .refine((v) => !v || /^\d{4}(\d{2}){0,2}$/.test(v), "HSN codes have 4, 6 or 8 digits")
  .transform((v) => v || null);
