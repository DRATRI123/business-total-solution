import type { RuleField, RuleOp, SegmentRule, SegmentRules } from "@businessos/api-client";
import { dec, isDecimal } from "@businessos/format";

/** A rule while it is being edited: always a list of strings, whatever the operator needs. */
export interface DraftRule {
  field: RuleField;
  op: RuleOp;
  values: string[];
}
type Kind = "set" | "count" | "money";

export const RULE_FIELDS: Record<RuleField, { label: string; kind: Kind }> = {
  customer_type: { label: "Customer type", kind: "set" },
  state_code: { label: "State", kind: "set" },
  territory_id: { label: "Territory", kind: "set" },
  last_purchase_days: { label: "Days since last purchase", kind: "count" },
  order_count: { label: "Number of purchases", kind: "count" },
  total_spent: { label: "Total spent", kind: "money" },
  bought_variant_id: { label: "Bought product", kind: "set" },
  bought_category_id: { label: "Bought category", kind: "set" },
  created_days: { label: "Days since added", kind: "count" },
};

export const opsFor = (field: RuleField): [RuleOp, string][] => {
  if (field.startsWith("bought_"))
    return [
      ["in", "is any of"],
      ["ne", "never"],
    ];
  return RULE_FIELDS[field].kind === "set"
    ? [
        ["in", "is any of"],
        ["ne", "is not"],
      ]
    : [
        ["gte", "at least"],
        ["lte", "at most"],
        ["eq", "exactly"],
        ["ne", "not"],
      ];
};

export const blankRule = (field: RuleField): DraftRule => ({ field, op: opsFor(field)[0]![0], values: [] });

export const toDraft = (rules: SegmentRules): DraftRule[] =>
  rules.all.map((r) => ({
    field: r.field,
    // One choice and a list of one mean the same.
    op: r.op === "eq" && RULE_FIELDS[r.field].kind === "set" ? "in" : r.op,
    values: (Array.isArray(r.value) ? r.value : [r.value]).map(String),
  }));

export function ruleProblem({ field, values }: DraftRule): string | null {
  const { kind } = RULE_FIELDS[field];
  if (kind === "set")
    return values.length === 0 ? "Choose at least one" : values.length > 100 ? "At most 100 choices" : null;
  const v = values[0]?.trim() ?? "";
  if (kind === "count") return /^\d{1,7}$/.test(v) && Number(v) <= 1_000_000 ? null : "Enter a whole number";
  return isDecimal(v) && dec(v).gte(0) ? null : "Enter an amount";
}

export const toRules = (draft: readonly DraftRule[]): SegmentRules => ({
  all: draft.map(({ field, op, values }): SegmentRule => {
    if (op === "in") return { field, op, value: values };
    const v = values[0]!.trim();
    return { field, op, value: RULE_FIELDS[field].kind === "count" ? Number(v) : v };
  }),
});
