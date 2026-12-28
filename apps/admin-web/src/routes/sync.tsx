import { useWatch } from "react-hook-form";
import { Pencil } from "lucide-react";
import type { Device, RejectedMutation } from "@businessos/api-client";
import { formatDateTime, inr } from "@businessos/format";
import { Badge, Button, DataTable, Dialog, DialogActions, EmptyState, Facts, IconButton, Notice } from "@businessos/ui";
import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { z } from "zod";
import { api, sentence } from "../lib/api";
import { ApiFormView, SubmitButton, TextAreaField, useApiForm, CheckField, SelectField, TextField } from "../lib/forms";
import { useListState } from "../lib/hooks";
import { MUTATIONS } from "../lib/labels";
import { AppPage, Filters, PagedTable, Two } from "../lib/list";
import { useWarehouses, idOptions } from "../lib/pickers";
import * as s from "../lib/schema";
import { useCan, useTimezone } from "../lib/session-store";
import { Json } from "./settings";
import { SettingsNav } from "./settings-nav";

export function SyncPage() {
  const can = useCan();
  const tz = useTimezone();
  const list = useListState();
  const [open, setOpen] = useState<RejectedMutation | null>(null);
  return (
    <AppPage title="Sync issues">
      <SettingsNav />
      <p className="mb-4 max-w-prose text-ink-2">
        Work done offline that the server could not accept. Enter it again correctly where needed, then mark it as
        resolved with a note.
      </p>
      <Filters list={list} search="Search person or problem" />
      <PagedTable
        name="rejected"
        label="Rejected offline work"
        list={list}
        fetch={(signal) => api.sync.rejected(list.query, signal)}
        rowKey={(m) => m.mutation_id}
        onOpen={setOpen}
        empty={<EmptyState title="No sync issues">All offline work has been accepted.</EmptyState>}
        columns={[
          {
            id: "when",
            header: "When",
            from: "sm",
            className: "whitespace-nowrap",
            cell: (m) => formatDateTime(m.processed_at, tz),
          },
          { id: "what", header: "Entry", cell: (m) => <Two top={MUTATIONS[m.kind]} sub={m.user_name} /> },
          { id: "why", header: "Problem", cell: (m) => sentence(m.error_message ?? m.error_code ?? "Unknown problem") },
          {
            id: "act",
            header: <span className="sr-only">Actions</span>,
            align: "right",
            cell: (m) => (
              <Button size="sm" onClick={() => setOpen(m)}>
                Resolve
              </Button>
            ),
          },
        ]}
      />
      {can("pos.sell") && <Tills />}
      <Dialog
        open={open !== null}
        onOpenChange={(o) => !o && setOpen(null)}
        title={open ? `${MUTATIONS[open.kind]} by ${open.user_name}` : ""}
        size="lg"
      >
        {open && <Resolve mutation={open} onDone={() => setOpen(null)} />}
      </Dialog>
    </AppPage>
  );
}

/** The payload is stored as the device sent it, so nothing about its shape is taken for granted. */
function headline(payload: unknown) {
  const p = (payload ?? {}) as Record<string, unknown>;
  const offline = (p.offline ?? {}) as Record<string, unknown>;
  const text = (v: unknown) => (typeof v === "string" ? v : null);
  const amount = text(offline.grand_total) ?? text(p.amount);
  return [
    ["Bill number", text(offline.invoice_no)],
    ["Amount", amount && /^-?\d+(\.\d+)?$/.test(amount) ? inr(amount) : null],
    ["Customer name", text(p.name)],
    ["Purpose", text(p.purpose)],
    ["Lines", Array.isArray(p.items) ? String(p.items.length) : null],
  ] as const;
}

function Resolve({ mutation: m, onDone }: { mutation: RejectedMutation; onDone: () => void }) {
  const tz = useTimezone();
  const state = useApiForm({
    schema: z.object({ note: s.text(1000) }),
    defaults: { note: "" },
    submit: (v) => api.sync.resolveRejected(m.mutation_id, v.note),
    success: "Marked as resolved",
    onDone,
  });
  return (
    <ApiFormView state={state}>
      <Facts
        items={[
          ["Problem", sentence(m.error_message ?? m.error_code ?? "Unknown problem")],
          ["Received", formatDateTime(m.processed_at, tz)],
          ...headline(m.payload),
        ]}
      />
      <details>
        <summary className="w-fit cursor-pointer text-ink-2 hover:text-ink">Show everything the device sent</summary>
        <div className="mt-2">
          <Json value={m.payload} />
        </div>
      </details>
      <TextAreaField name="note" label="How was it solved?" required placeholder="Entered again as POS/26-27/000112" />
      <p className="text-sm text-ink-2">This only closes the issue. It does not save the entry.</p>
      <DialogActions>
        <SubmitButton state={state}>Mark as resolved</SubmitButton>
      </DialogActions>
    </ApiFormView>
  );
}

function Tills() {
  const can = useCan();
  const [editing, setEditing] = useState<Device | null>(null);
  const devices = useQuery({ queryKey: ["devices"], queryFn: ({ signal }) => api.sync.devices(signal) });
  const warehouses = useWarehouses();
  return (
    <section className="mt-8">
      <h2 className="title-type mb-2 text-lg">Offline tills</h2>
      <DataTable
        label="Offline tills"
        rows={devices.data}
        pending={devices.isPending}
        error={devices.error}
        onRetry={() => void devices.refetch()}
        rowKey={(d) => d.id}
        empty={
          <EmptyState title="No tills registered">
            The desktop and Android apps register themselves when someone first signs in to sell.
          </EmptyState>
        }
        columns={[
          { id: "name", header: "Till", cell: (d) => <Two top={d.name} sub={`Bill series ${d.code}`} /> },
          {
            id: "warehouse",
            header: "Warehouse",
            from: "sm",
            cell: (d) => warehouses.data?.find((w) => w.id === d.warehouse_id)?.name ?? "Default",
          },
          {
            id: "serial",
            header: "Last bill",
            align: "right",
            from: "sm",
            cell: (d) =>
              d.last_invoice_serial
                ? `${d.code}/${d.fiscal_year}/${String(d.last_invoice_serial).padStart(6, "0")}`
                : null,
          },
          {
            id: "status",
            header: "Status",
            cell: (d) => <Badge tone={d.is_active ? "ok" : "neutral"}>{d.is_active ? "Active" : "Inactive"}</Badge>,
          },
          {
            id: "edit",
            header: <span className="sr-only">Actions</span>,
            align: "right",
            cell: (d) =>
              can("sync.manage") && (
                <IconButton label={`Edit ${d.name}`} icon={Pencil} className="-my-1.5" onClick={() => setEditing(d)} />
              ),
          },
        ]}
      />
      <Dialog
        open={editing !== null}
        onOpenChange={(o) => !o && setEditing(null)}
        title={`Till ${editing?.code ?? ""}`}
      >
        {editing && <TillForm device={editing} onDone={() => setEditing(null)} />}
      </Dialog>
    </section>
  );
}

function TillForm({ device: d, onDone }: { device: Device; onDone: () => void }) {
  const warehouses = useWarehouses();
  const state = useApiForm({
    schema: z.object({ name: s.text(100), warehouse_id: s.optionalId, is_active: z.boolean() }),
    defaults: { name: d.name, warehouse_id: d.warehouse_id ?? "", is_active: d.is_active },
    submit: (v) => api.sync.updateDevice(d.id, v),
    success: "Till saved",
    onDone,
  });
  const active = useWatch({ control: state.form.control, name: "is_active" });
  return (
    <ApiFormView state={state}>
      <TextField name="name" label="Name" required autoFocus />
      <SelectField
        name="warehouse_id"
        label="Sells from"
        options={[
          ["", "Default warehouse"],
          ...idOptions(warehouses.data?.filter((w) => w.is_active || w.id === d.warehouse_id)),
        ]}
      />
      <CheckField name="is_active" label="Active" />
      {d.is_active && !active && (
        <Notice tone="wait">
          Bills this till made offline and has not sent yet will be refused until it is active again.
        </Notice>
      )}
      <DialogActions>
        <SubmitButton state={state}>Save till</SubmitButton>
      </DialogActions>
    </ApiFormView>
  );
}
