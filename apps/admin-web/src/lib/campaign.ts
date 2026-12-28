import type { MarketingChannel } from "@businessos/api-client";
import { z } from "zod";
import * as s from "./schema";

export const BODY_LIMIT: Record<MarketingChannel, number> = { email: 20_000, sms: 1000, whatsapp: 1024 };
export const VARIABLES = ["name", "contact_person", "business_name"] as const;

/** `subject` means something different on each channel. */
export const SUBJECT: Record<
  MarketingChannel,
  { label: string; hint: string; required: boolean; placeholder: string }
> = {
  email: { label: "Subject", hint: "", required: true, placeholder: "Diwali offers for {{name}}" },
  whatsapp: {
    label: "Approved template name",
    hint: "The template that WhatsApp approved, with its language if it is not the default.",
    required: true,
    placeholder: "diwali_offer:en",
  },
  sms: {
    label: "DLT template id",
    hint: "10 to 25 digits from your DLT portal. Blank uses the one set on the server.",
    required: false,
    placeholder: "",
  },
};

function templateProblem(text: string) {
  const rest = text.replace(/\{\{(.*?)\}\}/gs, "");
  const unknown = [...text.matchAll(/\{\{(.*?)\}\}/gs)].find(
    (m) => !(VARIABLES as readonly string[]).includes(m[1]!.trim()),
  )?.[1];
  if (unknown !== undefined) return `There is no variable {{${unknown.trim()}}}`;
  return /\{\{|\}\}/.test(rest) ? "A variable is not closed. Write it as {{name}}" : null;
}

export const campaignSchema = z
  .object({
    name: s.text(200),
    channel: z.enum(["email", "sms", "whatsapp"]),
    segment_id: s.id("Choose a segment"),
    subject: z.string().trim(),
    body: z.string().trim().min(1, "Required"),
  })
  .superRefine((v, ctx) => {
    const add = (path: string, message: string | null) => {
      if (message) ctx.addIssue({ code: "custom", path: [path], message });
    };
    if (v.body.length > BODY_LIMIT[v.channel])
      add("body", `At most ${BODY_LIMIT[v.channel].toLocaleString("en-IN")} characters`);
    add("body", templateProblem(v.body));
    if (!v.subject) {
      if (SUBJECT[v.channel].required) add("subject", "Required");
      return;
    }
    if (v.channel === "email")
      add("subject", v.subject.length > 200 ? "At most 200 characters" : templateProblem(v.subject));
    if (v.channel === "sms" && !/^\d{10,25}$/.test(v.subject)) add("subject", "A DLT template id has 10 to 25 digits");
    if (v.channel === "whatsapp" && !/^[a-z0-9_]{1,512}(:[a-z]{2,3}(_[A-Z]{2})?)?$/.test(v.subject))
      add("subject", "Small letters, digits and underscores, for example diwali_offer:en");
  })
  .transform((v) => ({ ...v, subject: v.subject || null }));
