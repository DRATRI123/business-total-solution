import type { Campaign, CampaignInput, CampaignStats, MarketingChannel, ProviderInfo } from "@businessos/api-client";
import { formatDateTime, formatTimestampDate, qty, utcToZoned, zonedToUtc } from "@businessos/format";
import {
  Badge,
  Button,
  ConfirmDialog,
  Dialog,
  DialogActions,
  EmptyState,
  ErrorState,
  Facts,
  IconButton,
  Notice,
  PageSkeleton,
  Panel,
  Stat,
  StatBand,
  toast,
} from "@businessos/ui";
import { useQuery } from "@tanstack/react-query";
import { Trash2 } from "lucide-react";
import { useEffect, useState } from "react";
import { useWatch } from "react-hook-form";
import { useNavigate, useParams } from "react-router";
import { z } from "zod";
import { api, errorMessage, refreshAll, sentence } from "../lib/api";
import { BODY_LIMIT, SUBJECT, VARIABLES, campaignSchema } from "../lib/campaign";
import { ApiFormView, SelectField, SubmitButton, TextAreaField, TextField, useApiForm } from "../lib/forms";
import { useListState } from "../lib/hooks";
import { CAMPAIGN_STATUS, MARKETING_CHANNELS, MESSAGE_STATUS, options } from "../lib/labels";
import { AppPage, BackLink, FilterSelect, Filters, PagedTable, Status, TextLink, Two } from "../lib/list";
import { idOptions } from "../lib/pickers";
import * as s from "../lib/schema";
import { useCan, useTimezone } from "../lib/session-store";
import { MarketingNav } from "./marketing-nav";

const Sandbox = () => <Badge tone="wait">Sandbox</Badge>;

const useProviders = () =>
  useQuery({ queryKey: ["providers"], queryFn: ({ signal }) => api.marketing.providers(signal), staleTime: 60_000 });
const useSegments = () =>
  useQuery({
    queryKey: ["segments", "all"],
    queryFn: ({ signal }) => api.marketing.segments.list({ per_page: 200 }, signal),
  });

const inText = (c: MarketingChannel) => (c === "email" ? "email" : MARKETING_CHANNELS[c]);
const channelNames = (list: ProviderInfo[]) =>
  list
    .map((p) => MARKETING_CHANNELS[p.channel])
    .join(", ")
    .replace(/, ([^,]*)$/, " and $1");

function SandboxNotice() {
  const providers = useProviders();
  const sandboxed = providers.data?.filter((p) => p.sandbox) ?? [];
  if (!sandboxed.length) return null;
  return (
    <Notice tone="wait" title={`Sandbox: ${channelNames(sandboxed)}`} className="mb-5">
      No provider is connected, so these campaigns are only simulated and nobody receives anything. Provider keys are
      set on the server.
    </Notice>
  );
}

/** What happened to the messages, never calling a simulated one sent. */
const outcome = (c: Campaign) => {
  if (c.stats.simulated > 0) return <Two top={`${qty(c.stats.simulated)} simulated`} sub="Nothing was sent" />;
  if (c.stats.total === 0) return null;
  return <Two top={`${qty(c.stats.sent)} sent`} sub={`${qty(c.stats.delivered)} delivered`} />;
};

export function CampaignsPage() {
  const can = useCan();
  const tz = useTimezone();
  const navigate = useNavigate();
  const list = useListState(["status", "channel"]);
  const [creating, setCreating] = useState(false);
  return (
    <AppPage
      title="Campaigns"
      actions={
        can("marketing.manage") && (
          <Button variant="primary" data-create onClick={() => setCreating(true)}>
            New campaign
          </Button>
        )
      }
    >
      <MarketingNav />
      <SandboxNotice />
      <Filters list={list} search="Search campaigns">
        <FilterSelect
          list={list}
          name="channel"
          label="Channel"
          all="All channels"
          options={options(MARKETING_CHANNELS)}
        />
        <FilterSelect list={list} name="status" label="Status" all="Any status" options={options(CAMPAIGN_STATUS)} />
      </Filters>
      <PagedTable
        name="campaigns"
        label="Campaigns"
        list={list}
        fetch={(signal) => api.marketing.campaigns.list(list.query, signal)}
        rowKey={(c) => c.id}
        onOpen={(c) => void navigate(`/marketing/campaigns/${c.id}`)}
        empty={
          <EmptyState title="No campaigns yet">
            Choose a customer segment, write one message and send it by email, SMS or WhatsApp.
          </EmptyState>
        }
        columns={[
          {
            id: "name",
            header: "Campaign",
            cell: (c) => (
              <Two top={<TextLink to={`/marketing/campaigns/${c.id}`}>{c.name}</TextLink>} sub={c.segment_name} />
            ),
          },
          {
            id: "channel",
            header: "Channel",
            from: "sm",
            cell: (c) => (
              <span className="flex flex-wrap items-center gap-1.5">
                {MARKETING_CHANNELS[c.channel]}
                {c.sandbox && <Sandbox />}
              </span>
            ),
          },
          { id: "status", header: "Status", cell: (c) => <Status value={c.status} labels={CAMPAIGN_STATUS} /> },
          {
            id: "when",
            header: "Send time",
            from: "md",
            cell: (c) => formatDateTime(c.started_at ?? c.scheduled_at, tz),
          },
          { id: "result", header: "Result", align: "right", from: "sm", cell: outcome },
        ]}
      />
      <Dialog open={creating} onOpenChange={setCreating} kind="sheet" size="lg" title="New campaign">
        <CampaignForm onDone={(c) => void navigate(`/marketing/campaigns/${c.id}`)} />
      </Dialog>
    </AppPage>
  );
}

function CampaignForm({ campaign, onDone }: { campaign?: Campaign; onDone: (c: Campaign) => void }) {
  const segments = useSegments();
  const providers = useProviders();
  const state = useApiForm({
    schema: campaignSchema,
    defaults: {
      name: campaign?.name ?? "",
      channel: campaign?.channel ?? "email",
      segment_id: campaign?.segment_id ?? "",
      subject: campaign?.subject ?? "",
      body: campaign?.body ?? "",
    },
    submit: (v: CampaignInput, intent) =>
      campaign ? api.marketing.campaigns.update(campaign.id, v) : api.marketing.campaigns.create(v, intent),
    success: campaign ? "Campaign saved" : "Draft created",
    onDone,
  });
  const { control, getValues, setValue, clearErrors } = state.form;
  const channel = useWatch({ control, name: "channel" });
  const body = useWatch({ control, name: "body" });
  const subject = SUBJECT[channel];
  // A subject line is no template name, and the other way round.
  useEffect(() => {
    if (state.form.formState.dirtyFields.channel) {
      setValue("subject", channel === campaign?.channel ? (campaign.subject ?? "") : "");
      clearErrors("subject");
    }
    // Only when the channel changes, not while typing.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [channel]);
  if (segments.data?.items.length === 0) {
    return (
      <EmptyState title="Create a segment first">
        A campaign goes to a customer segment. <TextLink to="/marketing/segments">Open segments</TextLink>
      </EmptyState>
    );
  }
  return (
    <ApiFormView state={state} className="flex flex-1 flex-col gap-4">
      <TextField name="name" label="Name" required autoFocus hint="Only your team sees this." />
      <div className="grid gap-4 sm:grid-cols-2">
        <SelectField name="channel" label="Channel" required options={options(MARKETING_CHANNELS)} />
        <SelectField
          name="segment_id"
          label="Send to"
          required
          placeholder={segments.isPending ? "Loading segments" : "Choose a segment"}
          hint={segments.error ? errorMessage(segments.error) : undefined}
          options={idOptions(segments.data?.items)}
        />
      </div>
      {providers.data?.find((p) => p.channel === channel)?.sandbox && (
        <Notice tone="wait">{MARKETING_CHANNELS[channel]} runs in the sandbox: messages will only be simulated.</Notice>
      )}
      <TextField
        key={channel}
        name="subject"
        label={subject.label}
        hint={subject.hint || undefined}
        required={subject.required}
        placeholder={subject.placeholder}
      />
      <TextAreaField
        name="body"
        label="Message"
        required
        rows={9}
        hint={`${qty(body.length)} of ${qty(BODY_LIMIT[channel])} characters`}
      />
      <div className="flex flex-wrap items-center gap-2">
        <span className="text-sm text-ink-2">Insert</span>
        {VARIABLES.map((v) => (
          <Button
            key={v}
            size="sm"
            onClick={() => setValue("body", `${getValues("body")}{{${v}}}`, { shouldDirty: true })}
          >
            {{ name: "Customer name", contact_person: "Contact person", business_name: "Your business name" }[v]}
          </Button>
        ))}
      </div>
      {channel === "email" && <p className="text-sm text-ink-2">An unsubscribe link is added to every email.</p>}
      <DialogActions>
        <SubmitButton state={state}>{campaign ? "Save campaign" : "Create draft"}</SubmitButton>
      </DialogActions>
    </ApiFormView>
  );
}

const STATS: [keyof CampaignStats, string][] = [
  ["queued", "Queued"],
  ["sent", "Sent"],
  ["delivered", "Delivered"],
  ["opened", "Opened"],
  ["clicked", "Clicked"],
  ["bounced", "Bounced"],
  ["failed", "Failed"],
  ["suppressed", "Not contacted"],
];

export function CampaignPage() {
  const { id = "" } = useParams();
  const can = useCan();
  const tz = useTimezone();
  const list = useListState(["status"]);
  const [dialog, setDialog] = useState<"edit" | "schedule" | "cancel" | null>(null);
  const campaign = useQuery({
    queryKey: ["campaign", id],
    queryFn: ({ signal }) => api.marketing.campaigns.get(id, signal),
    refetchInterval: (q) => (q.state.data && ["scheduled", "sending"].includes(q.state.data.status) ? 5000 : false),
  });
  const c = campaign.data;
  if (!c)
    return campaign.error ? (
      <ErrorState error={campaign.error} onRetry={() => void campaign.refetch()} />
    ) : (
      <PageSkeleton />
    );
  const open = c.status === "draft" || c.status === "scheduled";
  const manage = can("marketing.manage");
  return (
    <AppPage
      title={c.name}
      back={<BackLink to="/marketing">Campaigns</BackLink>}
      meta={
        <>
          <Status value={c.status} labels={CAMPAIGN_STATUS} />
          {c.sandbox && <Sandbox />}
          <span>
            {MARKETING_CHANNELS[c.channel]} to {c.segment_name}
          </span>
        </>
      }
      actions={
        manage && (
          <>
            {(open || c.status === "sending") && c.status !== "draft" && (
              <Button onClick={() => setDialog("cancel")}>Cancel campaign</Button>
            )}
            {open && <Button onClick={() => setDialog("edit")}>Edit</Button>}
            {open && (
              <Button variant="primary" onClick={() => setDialog("schedule")}>
                {c.status === "scheduled" ? "Change time" : "Send or schedule"}
              </Button>
            )}
          </>
        )
      }
    >
      {c.failure_reason && (
        <Notice tone="bad" title="The campaign stopped" className="mb-5">
          {sentence(c.failure_reason)}
        </Notice>
      )}
      {c.stats.simulated > 0 ? (
        <Notice
          tone="wait"
          title={`${qty(c.stats.simulated)} ${c.stats.simulated === 1 ? "message" : "messages"} simulated, nothing was sent`}
          className="mb-5"
        >
          No {inText(c.channel)} provider was connected when this campaign ran.
        </Notice>
      ) : (
        c.sandbox && (
          <Notice tone="wait" title="Sandbox" className="mb-5">
            No {inText(c.channel)} provider is connected. This campaign would only be simulated.
          </Notice>
        )
      )}
      {c.stats.total > 0 && (
        <StatBand className="mb-5">
          <Stat label="Recipients" value={qty(c.stats.total)} />
          {c.stats.simulated > 0 && <Stat label="Simulated" value={qty(c.stats.simulated)} note="Not sent" />}
          {STATS.filter(([k]) => c.stats[k] > 0 || (k === "sent" && c.stats.simulated === 0)).map(([k, label]) => (
            <Stat key={k} label={label} value={qty(c.stats[k])} />
          ))}
        </StatBand>
      )}
      <div className="grid items-start gap-5 lg:grid-cols-[minmax(0,1fr)_20rem]">
        <Panel title="Message">
          {c.subject && (
            <p className="mb-3 border-b border-line pb-3">
              <span className="block text-sm text-ink-3">{SUBJECT[c.channel].label}</span>
              <span className="font-[600]">{c.subject}</span>
            </p>
          )}
          <p className="max-w-prose break-words whitespace-pre-line">{c.body}</p>
        </Panel>
        <Panel title="Timing">
          <Facts
            className="grid-cols-1!"
            items={[
              ["Created", formatDateTime(c.created_at, tz)],
              ["Scheduled for", formatDateTime(c.scheduled_at, tz)],
              ["Started", formatDateTime(c.started_at, tz)],
              [c.status === "cancelled" ? "Cancelled" : "Finished", formatDateTime(c.completed_at, tz)],
            ]}
          />
        </Panel>
      </div>
      {c.stats.total > 0 && (
        <section className="mt-6">
          <h2 className="title-type mb-3 text-lg">Messages</h2>
          <Filters list={list} search="Search customer or address">
            <FilterSelect list={list} name="status" label="Status" all="Any status" options={options(MESSAGE_STATUS)} />
          </Filters>
          <PagedTable
            name={`messages-${id}`}
            label="Messages"
            list={list}
            fetch={(signal) => api.marketing.campaigns.messages(id, list.query, signal)}
            rowKey={(m) => m.id}
            empty={<EmptyState title="No messages yet" />}
            columns={[
              { id: "who", header: "Customer", cell: (m) => <Two top={m.party_name} sub={m.recipient} /> },
              {
                id: "status",
                header: "Status",
                cell: (m) => (
                  <Two
                    top={
                      m.sandbox && m.status === "sent" ? (
                        <Badge tone="wait">Simulated</Badge>
                      ) : (
                        <Status value={m.status} labels={MESSAGE_STATUS} />
                      )
                    }
                    sub={m.last_error}
                  />
                ),
              },
              { id: "attempts", header: "Attempts", align: "right", from: "md", cell: (m) => qty(m.attempts) },
              {
                id: "when",
                header: "Time",
                from: "sm",
                cell: (m) => formatDateTime(m.sent_at ?? m.next_attempt_at ?? m.updated_at, tz),
              },
            ]}
          />
        </section>
      )}
      <Dialog
        open={dialog === "edit"}
        onOpenChange={(o) => !o && setDialog(null)}
        kind="sheet"
        size="lg"
        title="Edit campaign"
      >
        <CampaignForm campaign={c} onDone={() => setDialog(null)} />
      </Dialog>
      <Dialog open={dialog === "schedule"} onOpenChange={(o) => !o && setDialog(null)} title={`Send ${c.name}`}>
        <ScheduleForm campaign={c} onDone={() => setDialog(null)} />
      </Dialog>
      <ConfirmDialog
        open={dialog === "cancel"}
        onOpenChange={(o) => !o && setDialog(null)}
        title="Cancel this campaign?"
        description={
          c.status === "sending"
            ? "Messages already handed over still go out. The rest are stopped for good."
            : "It will not be sent and cannot be started again."
        }
        cancelLabel="Keep campaign"
        confirmLabel="Cancel campaign"
        danger
        describeError={errorMessage}
        onConfirm={async () => {
          await api.marketing.campaigns.cancel(id);
          toast.success("Campaign cancelled");
          refreshAll();
        }}
      />
    </AppPage>
  );
}

function ScheduleForm({ campaign, onDone }: { campaign: Campaign; onDone: () => void }) {
  const tz = useTimezone();
  const segments = useSegments();
  const rules = segments.data?.items.find((x) => x.id === campaign.segment_id)?.rules;
  const audience = useQuery({
    queryKey: ["audience", campaign.segment_id, campaign.channel, rules],
    enabled: !!rules,
    queryFn: () => api.marketing.segments.preview({ rules: rules!, channel: campaign.channel }),
  });
  const [min] = useState(() => utcToZoned(new Date(), tz));
  const state = useApiForm({
    schema: z.object({ when: z.enum(["now", "later"]), at: z.string() }).superRefine((v, ctx) => {
      if (v.when === "later" && !(v.at > min))
        ctx.addIssue({ code: "custom", path: ["at"], message: "Choose a time in the future" });
    }),
    defaults: {
      when: campaign.scheduled_at ? "later" : "now",
      at: campaign.scheduled_at ? utcToZoned(new Date(campaign.scheduled_at), tz) : "",
    },
    submit: (v, intent) =>
      api.marketing.campaigns.schedule(campaign.id, v.when === "now" ? null : zonedToUtc(v.at, tz), intent),
    rename: (k) => (k === "scheduled_at" ? "at" : k),
    success: (c) => (c.sandbox ? "Campaign queued in the sandbox" : "Campaign scheduled"),
    onDone,
  });
  const when = useWatch({ control: state.form.control, name: "when" });
  return (
    <ApiFormView state={state}>
      <p aria-live="polite">
        {audience.data ? (
          <>
            <span className="figure-type text-2xl">{qty(audience.data.reachable)}</span> of {qty(audience.data.total)}{" "}
            customers in {campaign.segment_name} can be reached by {inText(campaign.channel)}.
          </>
        ) : audience.error ? (
          <span className="text-bad-ink">{errorMessage(audience.error)}</span>
        ) : (
          <span className="text-ink-2">Counting customers</span>
        )}
      </p>
      <p className="text-sm text-ink-2">
        Only approved customers who agreed to {inText(campaign.channel)} messages are contacted. This is checked again
        when each message goes out.
      </p>
      {campaign.sandbox && (
        <Notice tone="wait">No provider is connected: messages will be simulated and nobody receives anything.</Notice>
      )}
      <SelectField
        name="when"
        label="When"
        options={[
          ["now", campaign.sandbox ? "Simulate now" : "Send now"],
          ["later", "At a set time"],
        ]}
      />
      {when === "later" && <TextField name="at" label="Date and time" type="datetime-local" min={min} required />}
      <DialogActions>
        <SubmitButton state={state}>
          {when === "later" ? "Schedule campaign" : campaign.sandbox ? "Simulate campaign" : "Send campaign"}
        </SubmitButton>
      </DialogActions>
    </ApiFormView>
  );
}

const REASONS = {
  unsubscribed: "Unsubscribed",
  bounced: "Address bounced",
  complaint: "Complained",
  manual: "Added by hand",
};

export function SuppressionsPage() {
  const tz = useTimezone();
  const list = useListState();
  const [adding, setAdding] = useState(false);
  const [removing, setRemoving] = useState<{ id: string; address: string } | null>(null);
  return (
    <AppPage
      title="Do not contact"
      actions={
        <Button variant="primary" data-create onClick={() => setAdding(true)}>
          Add address
        </Button>
      }
    >
      <MarketingNav />
      <Filters list={list} search="Search address" />
      <PagedTable
        name="suppressions"
        label="Addresses that are never contacted"
        list={list}
        fetch={(signal) => api.marketing.suppressions.list(list.query, signal)}
        rowKey={(x) => x.id}
        empty={
          <EmptyState title="Nobody is blocked">
            People who unsubscribe or whose address bounces are added here automatically.
          </EmptyState>
        }
        columns={[
          {
            id: "address",
            header: "Address",
            cell: (x) => <Two top={x.address} sub={MARKETING_CHANNELS[x.channel]} />,
          },
          { id: "reason", header: "Reason", cell: (x) => REASONS[x.reason] },
          { id: "since", header: "Since", from: "sm", cell: (x) => formatTimestampDate(x.created_at, tz) },
          {
            id: "remove",
            header: <span className="sr-only">Remove</span>,
            align: "right",
            cell: (x) => (
              <IconButton
                label={`Remove ${x.address}`}
                icon={Trash2}
                className="-my-1.5"
                onClick={() => setRemoving(x)}
              />
            ),
          },
        ]}
      />
      <Dialog
        open={adding}
        onOpenChange={setAdding}
        title="Add an address"
        description="Campaigns will never contact it again."
      >
        <SuppressionForm onDone={() => setAdding(false)} />
      </Dialog>
      <ConfirmDialog
        open={removing !== null}
        onOpenChange={(o) => !o && setRemoving(null)}
        title={`Allow messages to ${removing?.address ?? ""}?`}
        description="Do this only if the person asked for it. Sending to someone who unsubscribed is against the law and hurts delivery."
        confirmLabel="Allow messages"
        danger
        describeError={errorMessage}
        onConfirm={async () => {
          await api.marketing.suppressions.remove(removing!.id);
          toast.success("Address removed from the list");
          refreshAll();
        }}
      />
    </AppPage>
  );
}

function SuppressionForm({ onDone }: { onDone: () => void }) {
  const state = useApiForm({
    schema: z.object({ channel: z.enum(["email", "sms", "whatsapp"]), address: s.text(320) }).superRefine((v, ctx) => {
      const ok =
        v.channel === "email" ? z.email().safeParse(v.address).success : /^\+?[\d\s()-]{7,20}$/.test(v.address);
      if (!ok)
        ctx.addIssue({
          code: "custom",
          path: ["address"],
          message: v.channel === "email" ? "Enter a valid email address" : "Enter a valid phone number",
        });
    }),
    defaults: { channel: "email", address: "" },
    submit: (v) => api.marketing.suppressions.create({ ...v, reason: "manual" }),
    success: "Address added",
    onDone,
  });
  const channel = useWatch({ control: state.form.control, name: "channel" });
  return (
    <ApiFormView state={state}>
      <SelectField name="channel" label="Channel" options={options(MARKETING_CHANNELS)} />
      <TextField
        name="address"
        label={channel === "email" ? "Email address" : "Phone number"}
        required
        autoComplete="off"
      />
      <DialogActions>
        <SubmitButton state={state}>Add address</SubmitButton>
      </DialogActions>
    </ApiFormView>
  );
}
