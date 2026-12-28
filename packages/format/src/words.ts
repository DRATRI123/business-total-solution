import { dec, type Numeric } from "./money";

const ONES =
  "zero one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen sixteen seventeen eighteen nineteen".split(
    " ",
  );
const TENS = "- - twenty thirty forty fifty sixty seventy eighty ninety".split(" ");

function below100(n: number) {
  if (n < 20) return ONES[n]!;
  return TENS[Math.floor(n / 10)]! + (n % 10 ? `-${ONES[n % 10]}` : "");
}

function words(n: bigint): string {
  if (n < 100n) return below100(Number(n));
  for (const [size, name] of [
    [10_000_000n, "crore"],
    [100_000n, "lakh"],
    [1_000n, "thousand"],
    [100n, "hundred"],
  ] as const) {
    if (n >= size) {
      const rest = n % size;
      return `${words(n / size)} ${name}${rest ? ` ${words(rest)}` : ""}`;
    }
  }
  return "";
}

/** "Rupees one lakh twenty thousand five hundred and fifty paise only" */
export function amountInWords(v: Numeric) {
  const amount = dec(v);
  const [rupees = "0", paise = "00"] = amount.abs().toFixed(2).split(".");
  const p = Number(paise);
  const text = `rupees ${words(BigInt(rupees))}${p ? ` and ${below100(p)} paise` : ""} only`;
  return (amount.lt(0) ? "Minus " : "") + (amount.lt(0) ? text : text[0]!.toUpperCase() + text.slice(1));
}
