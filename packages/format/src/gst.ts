export const STATES: readonly (readonly [code: string, name: string])[] = [
  ["01", "Jammu and Kashmir"],
  ["02", "Himachal Pradesh"],
  ["03", "Punjab"],
  ["04", "Chandigarh"],
  ["05", "Uttarakhand"],
  ["06", "Haryana"],
  ["07", "Delhi"],
  ["08", "Rajasthan"],
  ["09", "Uttar Pradesh"],
  ["10", "Bihar"],
  ["11", "Sikkim"],
  ["12", "Arunachal Pradesh"],
  ["13", "Nagaland"],
  ["14", "Manipur"],
  ["15", "Mizoram"],
  ["16", "Tripura"],
  ["17", "Meghalaya"],
  ["18", "Assam"],
  ["19", "West Bengal"],
  ["20", "Jharkhand"],
  ["21", "Odisha"],
  ["22", "Chhattisgarh"],
  ["23", "Madhya Pradesh"],
  ["24", "Gujarat"],
  ["26", "Dadra and Nagar Haveli and Daman and Diu"],
  ["27", "Maharashtra"],
  ["29", "Karnataka"],
  ["30", "Goa"],
  ["31", "Lakshadweep"],
  ["32", "Kerala"],
  ["33", "Tamil Nadu"],
  ["34", "Puducherry"],
  ["35", "Andaman and Nicobar Islands"],
  ["36", "Telangana"],
  ["37", "Andhra Pradesh"],
  ["38", "Ladakh"],
  ["96", "Foreign country"],
  ["97", "Other territory"],
];
const NAMES = new Map(STATES);
export const stateName = (code: string) => NAMES.get(code) ?? code;
export const stateLabel = (code: string) => (NAMES.has(code) ? `${NAMES.get(code)} (${code})` : code);

const ALPHABET = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
/** Format and base-36 checksum. The server also checks that it belongs to the state. */
export function isGstin(v: string) {
  if (!/^\d{2}[0-9A-Z]{13}$/.test(v)) return false;
  let total = 0;
  for (let i = 0; i < 14; i++) {
    const p = ALPHABET.indexOf(v[i]!) * (1 + (i % 2));
    total += Math.floor(p / 36) + (p % 36);
  }
  return ALPHABET[(36 - (total % 36)) % 36] === v[14];
}
