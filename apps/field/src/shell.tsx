import type { Permission } from "@businessos/api-client";
import { formatDateTime } from "@businessos/format";
import { Badge, Button, ConfirmDialog, Dialog, DialogActions, Field, Input, Menu, Notice, cn } from "@businessos/ui";
import {
  CircleAlert,
  CircleUserRound,
  ClipboardList,
  CloudOff,
  CloudUpload,
  LogOut,
  Moon,
  RefreshCw,
  ShoppingCart,
  Store,
  Sun,
  TriangleAlert,
  Users,
  type LucideIcon,
} from "lucide-react";
import { useState } from "react";
import { Link, NavLink, Outlet } from "react-router";
import { APP, queryClient, refresh, useCan, useSession, useSyncStatus, useTimezone, useWaitingDays } from "./lib/data";
import { Problem, tell, useForm } from "./lib/form";
import { explain } from "./lib/labels";
import { native, type SyncStatus } from "./lib/native";
import { toggleTheme, useTheme } from "./lib/theme";

const NAV: { to: string; label: string; icon: LucideIcon; needs?: Permission }[] = [
  { to: "/sale", label: "Counter", icon: ShoppingCart, needs: "pos.sell" },
  { to: "/customers", label: "Customers", icon: Users, needs: "customers.read" },
  { to: "/new/order", label: "Order", icon: ClipboardList, needs: "orders.create" },
  { to: "/records", label: "My records", icon: CloudUpload },
];

function Nav({ className, itemClass }: { className: string; itemClass: string }) {
  const can = useCan();
  return (
    <nav aria-label="Main" className={className}>
      {NAV.filter((n) => !n.needs || can(n.needs)).map(({ to, label, icon: Icon }) => (
        <NavLink
          key={to}
          to={to}
          className={({ isActive }) =>
            cn(
              "flex items-center text-nav-ink-2 hover:text-nav-ink focus-visible:-outline-offset-2 focus-visible:outline-haldi",
              itemClass,
              isActive && "font-[620] text-nav-ink shadow-[inset_0_-3px_0_var(--haldi)]",
            )
          }
        >
          <Icon aria-hidden className="size-[1.15rem]" strokeWidth={1.8} />
          {label}
        </NavLink>
      ))}
    </nav>
  );
}

export function Shell() {
  const { me } = useSession();
  return (
    <div className="flex min-h-dvh flex-col print:block">
      <a
        href="#main"
        onClick={(e) => {
          // The address after # belongs to the router.
          e.preventDefault();
          document.getElementById("main")?.focus();
        }}
        className="sr-only z-50 rounded-md bg-surface px-3 py-2 focus:not-sr-only focus:fixed focus:top-2 focus:left-2"
      >
        Skip to content
      </a>
      <div className="sticky top-0 z-30 pt-[env(safe-area-inset-top)] bg-nav print:hidden">
        <header className="flex h-13 items-center gap-2 bg-nav pr-2 pl-4 text-nav-ink">
          <span className="title-type min-w-0 truncate text-lg md:mr-4">{me.organization.name}</span>
          <Nav className="hidden h-full flex-1 md:flex" itemClass="h-full gap-2 px-3" />
          <span className="flex-1 md:hidden" />
          <Account />
        </header>
        <SyncBar />
      </div>
      <main
        id="main"
        tabIndex={-1}
        className="mx-auto w-full max-w-[84rem] flex-1 px-4 py-5 outline-none sm:px-6 print:max-w-none print:p-0"
      >
        <FirstSync />
        <Outlet />
      </main>
      <Nav
        className="sticky bottom-0 z-30 grid auto-cols-fr grid-flow-col bg-nav pb-[env(safe-area-inset-bottom)] md:hidden print:hidden"
        itemClass="h-14 flex-col justify-center gap-0.5 text-xs"
      />
    </div>
  );
}

/** Until the first download there is nothing to sell or to look up. */
function FirstSync() {
  const { data } = useSyncStatus();
  if (!data || data.last_success) return null;
  return (
    <Notice tone="wait" title="Getting your products and customers" className="mb-4 print:hidden">
      Stay connected until the first sync has finished.
    </Notice>
  );
}

const STATES: Record<SyncStatus["state"], [text: string, icon: LucideIcon]> = {
  idle: ["Online", RefreshCw],
  syncing: ["Syncing", RefreshCw],
  offline: ["Offline. You can keep working", CloudOff],
  unauthorized: ["Your session has ended. You can keep working", TriangleAlert],
  server_error: ["The server has a problem. Trying again", TriangleAlert],
  failed: ["Sync does not work", CircleAlert],
};

/** Days after which unsent work gets a warning. */
const OLD = 7;

export function SyncBar() {
  const { data: s } = useSyncStatus();
  const { data: waiting } = useWaitingDays();
  const tz = useTimezone();
  const [signingIn, setSigningIn] = useState(false);
  if (!s) return null;
  // The server asks for a fresh copy after a restore or a change of role; the next run fetches it.
  const reloading = s.state === "failed" && s.last_error?.detail?.error_code === "SYNC_RESET";
  const state = reloading ? "syncing" : s.state;
  const [text, Icon] = STATES[state];
  const fine = state === "idle" || state === "syncing";
  return (
    <section
      aria-label="Sync"
      className={cn(
        "flex min-h-10 flex-wrap items-center gap-x-3 gap-y-1 border-b px-4 py-1 text-sm",
        fine ? "border-line bg-surface text-ink-2" : "border-haldi/40 bg-haldi-soft text-haldi-ink",
      )}
    >
      <span role="status" className="flex items-center gap-1.5 font-[600]">
        <Icon aria-hidden className={cn("size-4", state === "syncing" && "animate-spin")} />
        {text}
      </span>
      {s.pending > 0 && (
        <Link to="/records?status=pending" className="underline underline-offset-3">
          {s.pending} waiting to send
        </Link>
      )}
      {s.rejected > 0 && (
        <Link to="/refused">
          <Badge tone="bad" className="underline underline-offset-3">
            {s.rejected} refused
          </Badge>
        </Link>
      )}
      <span className="ml-auto text-xs">
        {s.last_success ? `Last sync ${formatDateTime(s.last_success, tz)}` : "Not synced yet"}
      </span>
      {s.state === "unauthorized" ? (
        <Button size="sm" variant="primary" onClick={() => setSigningIn(true)}>
          Sign in again
        </Button>
      ) : (
        <Button
          size="sm"
          icon={RefreshCw}
          disabled={s.state === "syncing"}
          onClick={() => void native.syncNow().catch((e) => tell(explain(e), "error"))}
        >
          Sync now
        </Button>
      )}
      {waiting != null && waiting >= OLD && (
        <p className="w-full pb-1 font-[560] text-haldi-ink">
          The oldest unsent record is {waiting} days old. Send your records soon: the server can refuse bills and
          payments that are more than 31 days old.
        </p>
      )}
      {state === "failed" && s.last_error && (
        <p className="w-full">
          {/* The status carries the error without its text; the code is what support needs. */}
          Tell your administrator: {s.last_error.code}
          {typeof s.last_error.detail === "object" && ` ${JSON.stringify(s.last_error.detail)}`}
        </p>
      )}
      <Dialog open={signingIn} onOpenChange={setSigningIn} title="Sign in again" size="sm">
        <SignInAgain onDone={() => setSigningIn(false)} />
      </Dialog>
    </section>
  );
}

function SignInAgain({ onDone }: { onDone: () => void }) {
  const { me, server } = useSession();
  const f = useForm({ password: "" }, async (v) => {
    queryClient.setQueryData(APP, await native.signIn(server, me.user.email, v.password).catch(wrongPassword));
    refresh();
    onDone();
  });
  return (
    <form {...f.form} className="flex flex-col gap-4">
      <p className="text-ink-2">Your records are safe on this device. They are sent after you sign in.</p>
      <Problem>{f.problem}</Problem>
      <Field label={`Password of ${me.user.email}`} required>
        <Input type="password" autoFocus autoComplete="current-password" {...f.bind("password")} />
      </Field>
      <DialogActions>
        <Button type="submit" variant="primary" pending={f.pending}>
          Sign in
        </Button>
      </DialogActions>
    </form>
  );
}

/** While signing in, "unauthorized" is about what was typed. */
export function wrongPassword(e: unknown): never {
  const kind = (e as { detail?: { kind?: string } }).detail?.kind;
  throw kind === "unauthorized" ? new Error("The email or password is not right.") : e;
}

function Account() {
  const { me, device } = useSession();
  const theme = useTheme();
  const { data: status } = useSyncStatus();
  const [leaving, setLeaving] = useState(false);
  const [releasing, setReleasing] = useState(false);
  const unsent = (status?.pending ?? 0) + (status?.rejected ?? 0);
  return (
    <>
      <Menu
        label="Account"
        trigger={
          <button
            type="button"
            className="flex h-9 items-center gap-2 rounded-md px-2 text-nav-ink-2 hover:bg-nav-active hover:text-nav-ink pointer-coarse:h-11"
          >
            <CircleUserRound aria-hidden className="size-5" />
            <span className="max-w-40 truncate max-xs:sr-only">{me.user.full_name}</span>
          </button>
        }
        items={[
          {
            label: theme === "dark" ? "Light theme" : "Dark theme",
            icon: theme === "dark" ? Sun : Moon,
            onSelect: toggleTheme,
          },
          ...(device
            ? [{ label: `Give up till ${device.code}`, icon: Store, onSelect: () => setReleasing(true) }]
            : []),
          { label: "Sign out", icon: LogOut, onSelect: () => setLeaving(true) },
        ]}
      />
      <ConfirmDialog
        open={leaving}
        onOpenChange={setLeaving}
        title={unsent ? "Sign out with unsent records?" : "Sign out?"}
        description={
          unsent ? (
            <>
              <strong>
                {unsent} {unsent === 1 ? "record has" : "records have"} not reached the server.
              </strong>{" "}
              Nothing is lost: they stay on this device and are sent when {me.user.full_name} signs in here again. Until
              then the office does not see them.
            </>
          ) : (
            "You need an internet connection to sign in again."
          )
        }
        confirmLabel="Sign out"
        cancelLabel="Stay signed in"
        danger={unsent > 0}
        describeError={explain}
        onConfirm={async () => {
          try {
            const state = await native.signOut();
            queryClient.removeQueries({ predicate: (q) => q.queryKey[0] !== APP[0] });
            queryClient.setQueryData(APP, state);
          } catch (e) {
            queryClient.setQueryData(APP, await native.start());
            throw e;
          }
        }}
      />
      <ConfirmDialog
        open={releasing}
        onOpenChange={setReleasing}
        title={`Stop billing as till ${device?.code ?? ""}?`}
        description="Another account on this computer can then take the till over. Its bill numbers continue where they are."
        confirmLabel="Give up till"
        describeError={explain}
        onConfirm={async () => {
          await native.releaseTill();
          refresh();
        }}
      />
    </>
  );
}
