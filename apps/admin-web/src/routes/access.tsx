import { PERMISSIONS, type Permission, type Role, type User } from "@businessos/api-client";
import { formatDateTime } from "@businessos/format";
import {
  Badge,
  Button,
  Checkbox,
  DataTable,
  Dialog,
  DialogActions,
  EmptyState,
  IconButton,
  Notice,
} from "@businessos/ui";
import { useQuery } from "@tanstack/react-query";
import { Copy, Eye, Pencil } from "lucide-react";
import { useState } from "react";
import { z } from "zod";
import { api } from "../lib/api";
import {
  ApiFormView,
  CheckField,
  CustomField,
  FormGrid,
  SelectField,
  SubmitButton,
  TextField,
  useApiForm,
} from "../lib/forms";
import { useListState } from "../lib/hooks";
import { PERMISSION_GROUPS } from "../lib/labels";
import { AppPage, Filters, PagedTable, Two } from "../lib/list";
import { idOptions, treeOptions, useTerritories } from "../lib/pickers";
import * as s from "../lib/schema";
import { useCan, useMe, useTimezone } from "../lib/session-store";
import { SettingsNav } from "./settings-nav";

const useRoles = () => useQuery({ queryKey: ["roles"], queryFn: ({ signal }) => api.roles.list(signal) });

export function UsersPage() {
  const can = useCan();
  const tz = useTimezone();
  const me = useMe();
  const list = useListState();
  const territories = useTerritories();
  const [editing, setEditing] = useState<User | "new" | null>(null);
  const manage = can("users.manage");
  return (
    <AppPage
      title="Users"
      actions={
        manage && (
          <Button variant="primary" data-create onClick={() => setEditing("new")}>
            New user
          </Button>
        )
      }
    >
      <SettingsNav />
      <Filters list={list} search="Search name or email" />
      <PagedTable
        name="users"
        label="Users"
        list={list}
        fetch={(signal) => api.users.list(list.query, signal)}
        rowKey={(u) => u.id}
        onOpen={manage ? setEditing : undefined}
        empty={<EmptyState title="No users" />}
        columns={[
          {
            id: "name",
            header: "Name",
            cell: (u) => (
              <Two
                top={
                  <span className="font-[560]">
                    {u.full_name}
                    {u.id === me.user.id && " (you)"}
                  </span>
                }
                sub={u.email}
              />
            ),
          },
          { id: "role", header: "Role", cell: (u) => u.role_name },
          {
            id: "territory",
            header: "Territory",
            from: "lg",
            cell: (u) => territories.data?.find((t) => t.id === u.territory_id)?.name,
          },
          {
            id: "login",
            header: "Last signed in",
            from: "md",
            cell: (u) =>
              u.last_login_at ? formatDateTime(u.last_login_at, tz) : <span className="text-ink-3">Never</span>,
          },
          {
            id: "status",
            header: "Status",
            from: "sm",
            cell: (u) => <Badge tone={u.is_active ? "ok" : "neutral"}>{u.is_active ? "Active" : "Inactive"}</Badge>,
          },
          {
            id: "edit",
            header: <span className="sr-only">Actions</span>,
            align: "right",
            cell: (u) =>
              manage && (
                <IconButton
                  label={`Edit ${u.full_name}`}
                  icon={Pencil}
                  className="-my-1.5"
                  onClick={() => setEditing(u)}
                />
              ),
          },
        ]}
      />
      <Dialog
        open={editing !== null}
        onOpenChange={(o) => !o && setEditing(null)}
        title={editing === "new" ? "New user" : "Edit user"}
      >
        {editing && <UserForm user={editing === "new" ? undefined : editing} onDone={() => setEditing(null)} />}
      </Dialog>
    </AppPage>
  );
}

function UserForm({ user, onDone }: { user?: User; onDone: () => void }) {
  const me = useMe();
  const roles = useRoles();
  const territories = useTerritories();
  const self = user?.id === me.user.id;
  const state = useApiForm({
    schema: z.object({
      full_name: s.text(200),
      email: user ? z.string() : s.email,
      phone: s.optionalPhone,
      role_id: s.id("Choose a role"),
      territory_id: s.optionalId,
      password: user
        ? z.string().refine((v) => !v || s.password.safeParse(v).success, "At least 10 characters")
        : s.password,
      is_active: z.boolean(),
    }),
    defaults: {
      full_name: user?.full_name ?? "",
      email: user?.email ?? "",
      phone: user?.phone ?? "",
      role_id: user?.role_id ?? "",
      territory_id: user?.territory_id ?? "",
      password: "",
      is_active: user?.is_active ?? true,
    },
    submit: ({ email, is_active, password, ...v }) =>
      user
        ? api.users.update(user.id, { ...v, is_active, password: password || null })
        : api.users.create({ ...v, email, password }),
    success: user ? "User saved" : "User created",
    onDone,
  });
  const active = state.form.watch("is_active");
  return (
    <ApiFormView state={state}>
      <TextField name="full_name" label="Full name" required autoFocus />
      <FormGrid>
        <TextField
          name="email"
          label="Email"
          type="email"
          required={!user}
          disabled={!!user}
          hint={user ? "Cannot be changed." : "Used to sign in."}
          autoComplete="off"
        />
        <TextField name="phone" label="Phone" type="tel" autoComplete="off" />
        <SelectField name="role_id" label="Role" required placeholder="Choose a role" options={idOptions(roles.data)} />
        <SelectField name="territory_id" label="Territory" placeholder="None" options={treeOptions(territories.data)} />
      </FormGrid>
      <TextField
        name="password"
        label={user ? "New password" : "Password"}
        type="password"
        autoComplete="new-password"
        required={!user}
        hint={user ? "Leave blank to keep the current one." : "At least 10 characters. Give it to the person yourself."}
      />
      {user && (
        <CheckField
          name="is_active"
          label="Can sign in"
          hint={self ? "You cannot switch yourself off." : undefined}
          disabled={self}
        />
      )}
      {user?.is_active && !active && (
        <Notice tone="wait">
          {user.full_name} is signed out everywhere and cannot sign in until you switch this on again.
        </Notice>
      )}
      <DialogActions>
        <SubmitButton state={state}>{user ? "Save user" : "Create user"}</SubmitButton>
      </DialogActions>
    </ApiFormView>
  );
}

const count = (r: Role) =>
  r.permissions.includes("*") ? "Everything" : `${r.permissions.length} of ${PERMISSIONS.length} permissions`;

export function RolesPage() {
  const can = useCan();
  const roles = useRoles();
  const [editing, setEditing] = useState<{ role?: Role; from?: Role } | null>(null);
  const manage = can("users.manage");
  const readOnly = !!editing?.role && (editing.role.is_system || !manage);
  return (
    <AppPage
      title="Roles"
      actions={
        manage && (
          <Button variant="primary" data-create onClick={() => setEditing({})}>
            New role
          </Button>
        )
      }
    >
      <SettingsNav />
      <DataTable
        label="Roles"
        rows={roles.data}
        pending={roles.isPending}
        error={roles.error}
        onRetry={() => void roles.refetch()}
        rowKey={(r) => r.id}
        onOpen={(role) => setEditing({ role })}
        columns={[
          { id: "name", header: "Role", cell: (r) => <span className="font-[560]">{r.name}</span> },
          { id: "access", header: "Access", cell: count },
          { id: "kind", header: "Kind", from: "sm", cell: (r) => (r.is_system ? "Built in" : "Your own") },
          {
            id: "actions",
            header: <span className="sr-only">Actions</span>,
            align: "right",
            cell: (r) => (
              <span className="-my-1.5 inline-flex">
                <IconButton
                  label={`${r.is_system || !manage ? "See" : "Edit"} ${r.name}`}
                  icon={r.is_system || !manage ? Eye : Pencil}
                  onClick={() => setEditing({ role: r })}
                />
                {manage && <IconButton label={`Copy ${r.name}`} icon={Copy} onClick={() => setEditing({ from: r })} />}
              </span>
            ),
          },
        ]}
      />
      <Dialog
        open={editing !== null}
        onOpenChange={(o) => !o && setEditing(null)}
        kind="sheet"
        size="lg"
        title={editing?.role ? editing.role.name : "New role"}
        description={
          readOnly && editing?.role?.is_system
            ? "Built-in roles cannot be changed. Copy one to make your own."
            : undefined
        }
      >
        {editing && <RoleForm {...editing} readOnly={readOnly} onDone={() => setEditing(null)} />}
      </Dialog>
    </AppPage>
  );
}

function RoleForm({
  role,
  from,
  readOnly,
  onDone,
}: {
  role?: Role;
  from?: Role;
  readOnly: boolean;
  onDone: () => void;
}) {
  const can = useCan();
  const source = role ?? from;
  const everything = source?.permissions.includes("*");
  const state = useApiForm({
    schema: z.object({ name: s.text(100), permissions: z.array(z.string()).min(1, "Choose at least one permission") }),
    defaults: {
      name: role?.name ?? "",
      // Someone can only hand out what they hold.
      permissions: source
        ? (everything ? [...PERMISSIONS] : source.permissions).filter((p) => role || can(p as Permission))
        : [],
    },
    submit: (v) => (role ? api.roles.update(role.id, v) : api.roles.create(v)),
    success: role ? "Role saved" : "Role created",
    onDone,
  });
  return (
    <ApiFormView state={state} className="flex flex-1 flex-col gap-5">
      {!readOnly && <TextField name="name" label="Name" required autoFocus />}
      <CustomField name="permissions" label="Permissions" hideLabel>
        {({ value, onChange }) => {
          const held = value as unknown as string[];
          const toggle = (p: string, on: boolean) => onChange(on ? [...held, p] : held.filter((x) => x !== p));
          return (
            <div className="grid gap-x-8 gap-y-6 sm:grid-cols-2">
              {PERMISSION_GROUPS.map((g) => (
                <fieldset key={g.title}>
                  <legend className="mb-2 font-[620]">{g.title}</legend>
                  <div className="flex flex-col gap-2.5">
                    {g.items.map(([p, label]) => (
                      <Checkbox
                        key={p}
                        label={label}
                        checked={held.includes(p)}
                        disabled={readOnly || !can(p)}
                        hint={!readOnly && !can(p) ? "You do not have this yourself." : undefined}
                        onCheckedChange={(on) => toggle(p, on === true)}
                      />
                    ))}
                  </div>
                </fieldset>
              ))}
            </div>
          );
        }}
      </CustomField>
      {!readOnly && (
        <>
          <p className="text-sm text-ink-2">People with this role get the change on their next request.</p>
          <DialogActions>
            <SubmitButton state={state}>{role ? "Save role" : "Create role"}</SubmitButton>
          </DialogActions>
        </>
      )}
    </ApiFormView>
  );
}
