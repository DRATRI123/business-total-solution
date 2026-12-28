import type { AuditEntry, Organization } from "@businessos/api-client";
import { formatDateTime } from "@businessos/format";
import { Button, DataTable, Dialog, DialogActions, EmptyState, ErrorState, PageSkeleton, Panel } from "@businessos/ui";
import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { Navigate } from "react-router";
import { z } from "zod";
import { api, resumeSession } from "../lib/api";
import { ApiFormView, FormGrid, SelectField, SubmitButton, TextAreaField, TextField, useApiForm } from "../lib/forms";
import { useListState } from "../lib/hooks";
import { humanize } from "../lib/labels";
import { AppPage, Filters, PagedTable, Two } from "../lib/list";
import { StateField, treeOptions, useTerritories } from "../lib/pickers";
import * as s from "../lib/schema";
import { session, useTimezone } from "../lib/session-store";
import { SettingsNav, useSettingsPages } from "./settings-nav";

export function SettingsPage() {
  const first = useSettingsPages().find(([, , show]) => show);
  return first ? (
    <Navigate to={first[0]} replace />
  ) : (
    <EmptyState title="No settings for you">Ask an administrator to change organization settings.</EmptyState>
  );
}

export function OrganizationPage() {
  const org = useQuery({ queryKey: ["organization"], queryFn: ({ signal }) => api.organization.get(signal) });
  return (
    <AppPage title="Organization">
      <SettingsNav />
      {org.data ? (
        <OrganizationForm key={JSON.stringify(org.data)} org={org.data} />
      ) : org.error ? (
        <ErrorState error={org.error} onRetry={() => void org.refetch()} />
      ) : (
        <PageSkeleton />
      )}
    </AppPage>
  );
}

function OrganizationForm({ org }: { org: Organization }) {
  const state = useApiForm({
    schema: z
      .object({
        name: s.text(200),
        legal_name: s.optionalText(200),
        gstin: s.optionalGstin,
        state_code: s.stateCode,
        address: s.optionalText(1000),
        phone: s.optionalPhone,
        email: s.optionalEmail,
      })
      .superRefine((v, ctx) => {
        if (v.gstin && v.state_code && v.gstin.slice(0, 2) !== v.state_code)
          ctx.addIssue({ code: "custom", path: ["state_code"], message: "The GSTIN belongs to a different state" });
      }),
    defaults: {
      name: org.name,
      legal_name: org.legal_name ?? "",
      gstin: org.gstin ?? "",
      state_code: org.state_code,
      address: org.address ?? "",
      phone: org.phone ?? "",
      email: org.email ?? "",
    },
    submit: (v) => api.organization.update(v),
    success: "Organization saved",
    onDone: (organization) => {
      const current = session.get();
      if (current.status === "ready") session.set({ status: "ready", me: { ...current.me, organization } });
      else void resumeSession();
    },
  });
  return (
    <ApiFormView state={state} guard className="flex max-w-3xl flex-col gap-5">
      <Panel title="On your invoices">
        <FormGrid>
          <TextField name="name" label="Business name" required />
          <TextField name="legal_name" label="Legal name" hint="Printed on invoices when it differs." />
          <TextField
            name="gstin"
            label="GSTIN"
            hint="Blank if you are not registered: invoices then carry no GST."
            autoCapitalize="characters"
          />
          <StateField />
          <TextAreaField name="address" label="Address" className="sm:col-span-2" />
          <TextField name="phone" label="Phone" type="tel" />
          <TextField name="email" label="Email" type="email" />
        </FormGrid>
      </Panel>
      <p className="text-sm text-ink-2">
        Changes apply to new invoices. Invoices already issued keep the details they were issued with.
      </p>
      <div>
        <SubmitButton state={state}>Save organization</SubmitButton>
      </div>
    </ApiFormView>
  );
}

export function TerritoriesPage() {
  const territories = useTerritories();
  const [adding, setAdding] = useState(false);
  const paths = treeOptions(territories.data);
  return (
    <AppPage
      title="Territories"
      actions={
        <Button variant="primary" data-create onClick={() => setAdding(true)}>
          New territory
        </Button>
      }
    >
      <SettingsNav />
      <DataTable
        label="Territories"
        rows={territories.data && paths}
        pending={territories.isPending}
        error={territories.error}
        onRetry={() => void territories.refetch()}
        rowKey={([id]) => id}
        empty={
          <EmptyState title="No territories yet">
            Group customers and field staff by region, district or beat.
          </EmptyState>
        }
        columns={[{ id: "name", header: "Territory", cell: ([, path]) => path }]}
      />
      <Dialog open={adding} onOpenChange={setAdding} title="New territory">
        <TerritoryForm onDone={() => setAdding(false)} />
      </Dialog>
    </AppPage>
  );
}

function TerritoryForm({ onDone }: { onDone: () => void }) {
  const territories = useTerritories();
  const state = useApiForm({
    schema: z.object({ name: s.text(100), parent_id: s.optionalId }),
    defaults: { name: "", parent_id: "" },
    submit: (v) => api.territories.create(v),
    success: "Territory created",
    onDone,
  });
  return (
    <ApiFormView state={state}>
      <TextField name="name" label="Name" required autoFocus />
      <SelectField
        name="parent_id"
        label="Part of"
        placeholder="No larger territory"
        options={treeOptions(territories.data)}
      />
      <DialogActions>
        <SubmitButton state={state}>Create territory</SubmitButton>
      </DialogActions>
    </ApiFormView>
  );
}

export function AuditPage() {
  const tz = useTimezone();
  const list = useListState();
  const [open, setOpen] = useState<AuditEntry | null>(null);
  return (
    <AppPage title="Audit log">
      <SettingsNav />
      <Filters list={list} search="Search action or person" />
      <PagedTable
        name="audit"
        label="Audit log"
        list={list}
        fetch={(signal) => api.auditLog(list.query, signal)}
        rowKey={(e) => String(e.id)}
        onOpen={setOpen}
        empty={<EmptyState title="Nothing recorded yet" />}
        columns={[
          { id: "when", header: "When", className: "whitespace-nowrap", cell: (e) => formatDateTime(e.created_at, tz) },
          { id: "who", header: "Person", cell: (e) => e.user_name ?? "System" },
          { id: "what", header: "Action", cell: (e) => humanize(e.action) },
          {
            id: "entity",
            header: "Record",
            from: "md",
            cell: (e) => <Two top={humanize(e.entity)} sub={summary(e.details)} />,
          },
        ]}
      />
      <Dialog
        open={open !== null}
        onOpenChange={(o) => !o && setOpen(null)}
        title={open ? humanize(open.action) : ""}
        description={open ? `${open.user_name ?? "System"}, ${formatDateTime(open.created_at, tz)}` : undefined}
      >
        {open && <Json value={{ record: open.entity, record_id: open.entity_id, ...(open.details as object) }} />}
      </Dialog>
    </AppPage>
  );
}

/** First few plain values, enough to tell entries apart. */
const summary = (details: unknown) =>
  Object.entries((details ?? {}) as Record<string, unknown>)
    .filter(([, v]) => typeof v === "string" || typeof v === "number")
    .slice(0, 2)
    .map(([k, v]) => `${humanize(k)} ${String(v)}`)
    .join(", ");

export const Json = ({ value }: { value: unknown }) => (
  <pre className="max-h-96 overflow-y-auto whitespace-pre-wrap break-words rounded-md bg-sunken p-3 text-xs leading-5">
    {JSON.stringify(value, null, 2)}
  </pre>
);
