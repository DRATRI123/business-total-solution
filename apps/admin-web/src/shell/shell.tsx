import { Dialog, IconButton, Kbd, Menu, PageSkeleton, Toaster, cn, toast } from "@businessos/ui";
import { Keyboard, LogOut, Menu as MenuIcon, Moon, Search, Sun, X } from "lucide-react";
import { Dialog as Drawer } from "radix-ui";
import { Suspense, lazy, useEffect, useState } from "react";
import { Link, Outlet, ScrollRestoration, useLocation, useNavigate, useNavigation } from "react-router";
import { errorMessage, signOut } from "../lib/api";
import { useCan, useMe } from "../lib/session-store";
import { NAV, homeFor, isActive } from "./nav";
import { toggleTheme, useTheme } from "./theme";

const Palette = lazy(() => import("./palette"));
const isMac = /Mac|iPhone|iPad/.test(navigator.userAgent);
const MOD = isMac ? "⌘" : "Ctrl";

function Sidebar({
  onSearch,
  onHelp,
  onNavigate,
}: {
  onSearch: () => void;
  onHelp: () => void;
  onNavigate?: () => void;
}) {
  const can = useCan();
  const me = useMe();
  const { pathname } = useLocation();
  const theme = useTheme();
  return (
    <div className="flex h-full flex-col bg-nav text-nav-ink [&_:focus-visible]:outline-haldi">
      <div className="px-4 pt-5 pb-3">
        <Link to={homeFor(can) ?? "/"} onClick={onNavigate} className="flex items-center gap-2.5 rounded-sm">
          <img src="/icon.svg" alt="" className="size-8 rounded-md ring-1 ring-nav-active" />
          <span className="title-type line-clamp-2 min-w-0 text-lg leading-tight">{me.organization.name}</span>
        </Link>
        <button
          type="button"
          onClick={() => {
            onNavigate?.();
            onSearch();
          }}
          className="mt-4 flex h-9 w-full items-center gap-2 rounded-md bg-nav-active px-2.5 text-nav-ink-2 transition-colors hover:text-nav-ink pointer-coarse:h-11"
        >
          <Search aria-hidden className="size-4" />
          <span className="flex-1 text-left">Search</span>
          <span className="text-xs pointer-coarse:hidden">{MOD} K</span>
        </button>
      </div>
      <nav aria-label="Main" className="min-h-0 flex-1 overflow-y-auto px-2 pb-4">
        {NAV.map((group, i) => {
          const items = group.items.filter((item) => can(...item.any));
          if (items.length === 0) return null;
          return (
            <div key={group.heading ?? i} className="mt-3">
              {group.heading && <h2 className="px-2.5 pb-1 text-xs text-nav-ink-2">{group.heading}</h2>}
              <ul>
                {items.map((item) => {
                  const active = isActive(item, pathname);
                  return (
                    <li key={item.to}>
                      <Link
                        to={item.to}
                        onClick={onNavigate}
                        aria-current={active ? "page" : undefined}
                        className={cn(
                          "relative flex h-8.5 items-center gap-2.5 rounded-md px-2.5 text-nav-ink-2 transition-colors hover:bg-nav-active hover:text-nav-ink focus-visible:-outline-offset-2 pointer-coarse:h-11",
                          active &&
                            "bg-nav-active font-[600] text-nav-ink before:absolute before:inset-y-2 before:left-0 before:w-[3px] before:rounded-r-sm before:bg-haldi",
                        )}
                      >
                        <item.icon aria-hidden className="size-[1.1rem] shrink-0" strokeWidth={1.8} />
                        {item.label}
                      </Link>
                    </li>
                  );
                })}
              </ul>
            </div>
          );
        })}
      </nav>
      <div className="flex items-center gap-1 border-t border-nav-active px-3 py-2.5">
        <div className="min-w-0 flex-1 px-1.5">
          <p className="truncate font-[560]">{me.user.full_name}</p>
          <p className="truncate text-xs text-nav-ink-2">{me.user.role_name}</p>
        </div>
        <Menu
          label="Account and preferences"
          trigger={
            <button
              type="button"
              aria-label="Account and preferences"
              className="flex size-9 items-center justify-center rounded-md text-nav-ink-2 hover:bg-nav-active hover:text-nav-ink pointer-coarse:size-11"
            >
              <MenuIcon aria-hidden className="size-[1.1rem]" />
            </button>
          }
          items={[
            {
              label: theme === "dark" ? "Light theme" : "Dark theme",
              icon: theme === "dark" ? Sun : Moon,
              onSelect: toggleTheme,
            },
            {
              label: "Keyboard shortcuts",
              icon: Keyboard,
              onSelect: () => {
                onNavigate?.();
                onHelp();
              },
            },
            {
              label: "Sign out",
              icon: LogOut,
              onSelect: () =>
                void signOut().catch((e) => toast.error("You are still signed in", { description: errorMessage(e) })),
            },
          ]}
        />
      </div>
    </div>
  );
}

const typing = (t: EventTarget | null) =>
  t instanceof HTMLElement && !!t.closest("input,textarea,select,[contenteditable]");
const overlayOpen = () => !!document.querySelector('[role="dialog"],[role="alertdialog"],[role="menu"]');

function useShortcuts({ search, help }: { search: () => void; help: () => void }) {
  const navigate = useNavigate();
  const can = useCan();
  useEffect(() => {
    let g = 0;
    const onKey = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        search();
        return;
      }
      if (e.metaKey || e.ctrlKey || e.altKey || typing(e.target) || overlayOpen()) return;
      if (Date.now() - g < 1200) {
        g = 0;
        const item = NAV.flatMap((n) => n.items).find((i) => i.key === e.key.toLowerCase());
        if (item && can(...item.any)) {
          e.preventDefault();
          void navigate(item.to);
        }
      } else if (e.key === "g") g = Date.now();
      else if (e.key === "?") help();
      else if (e.key === "/") {
        const box = document.querySelector<HTMLInputElement>("[data-page-search]");
        if (box) {
          e.preventDefault();
          box.focus();
        }
      } else if (e.key === "n") {
        const create = document.querySelector<HTMLElement>("[data-create]");
        if (create) {
          e.preventDefault();
          create.click();
        }
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [navigate, can, search, help]);
}

function Shortcuts() {
  const can = useCan();
  const rows: [string[], string][] = [
    [[MOD, "K"], "Search and go anywhere"],
    [["/"], "Search the current list"],
    [["N"], "New record on a list page"],
    [["↑", "↓", "Enter"], "Move through a table and open a row"],
    ...NAV.flatMap((g) => g.items)
      .filter((i) => i.key && can(...i.any))
      .map((i): [string[], string] => [["G", i.key!.toUpperCase()], i.label]),
  ];
  return (
    <dl className="grid gap-x-8 gap-y-2 sm:grid-cols-2">
      {rows.map(([keys, text]) => (
        <div key={text} className="flex items-center justify-between gap-3">
          <dt>{text}</dt>
          <dd className="flex gap-1">
            {keys.map((k) => (
              <Kbd key={k}>{k}</Kbd>
            ))}
          </dd>
        </div>
      ))}
    </dl>
  );
}

export function Shell() {
  const [drawer, setDrawer] = useState(false);
  const [palette, setPalette] = useState<"closed" | "open" | "never">("never");
  const [help, setHelp] = useState(false);
  const { pathname } = useLocation();
  const navigation = useNavigation();
  const theme = useTheme();
  const [openSearch] = useState(() => () => setPalette("open"));
  const [openHelp] = useState(() => () => setHelp(true));
  useShortcuts({ search: openSearch, help: openHelp });
  const wide = pathname === "/pos";

  return (
    <div className="lg:grid lg:min-h-dvh lg:grid-cols-[15rem_minmax(0,1fr)] print:block">
      <a
        href="#main"
        className="sr-only z-50 rounded-md bg-surface px-3 py-2 focus:not-sr-only focus:fixed focus:top-2 focus:left-2"
      >
        Skip to content
      </a>
      <aside className="sticky top-0 hidden h-dvh lg:block print:hidden">
        <Sidebar onSearch={openSearch} onHelp={openHelp} />
      </aside>

      <div className="sticky top-0 z-30 flex h-13 items-center gap-1 bg-nav px-2 text-nav-ink lg:hidden print:hidden">
        <Drawer.Root open={drawer} onOpenChange={setDrawer}>
          <Drawer.Trigger asChild>
            <IconButton
              label="Open menu"
              icon={MenuIcon}
              className="text-nav-ink hover:bg-nav-active hover:text-nav-ink"
            />
          </Drawer.Trigger>
          <Drawer.Portal>
            <Drawer.Overlay className="fixed inset-0 z-40 animate-[ui-fade_.15s_ease-out] bg-[#1a0d1e]/55" />
            <Drawer.Content
              aria-describedby={undefined}
              className="fixed inset-y-0 left-0 z-50 w-72 max-w-[85vw] animate-[ui-side-left_.2s_cubic-bezier(.2,.8,.2,1)] outline-none"
            >
              <Drawer.Title className="sr-only">Menu</Drawer.Title>
              <Drawer.Close asChild>
                <IconButton
                  label="Close menu"
                  icon={X}
                  className="absolute top-3 right-2 z-10 text-nav-ink-2 hover:bg-nav-active hover:text-nav-ink"
                />
              </Drawer.Close>
              <Sidebar onSearch={openSearch} onHelp={openHelp} onNavigate={() => setDrawer(false)} />
            </Drawer.Content>
          </Drawer.Portal>
        </Drawer.Root>
        <OrgName />
        <IconButton
          label="Search"
          icon={Search}
          onClick={openSearch}
          className="text-nav-ink hover:bg-nav-active hover:text-nav-ink"
        />
      </div>

      <main id="main" tabIndex={-1} className="min-w-0 outline-none">
        {navigation.state === "loading" && (
          <div
            role="progressbar"
            aria-label="Loading page"
            className="fixed inset-x-0 top-0 z-50 h-0.5 animate-pulse bg-haldi"
          />
        )}
        <div
          className={cn(
            "mx-auto w-full px-4 py-5 sm:px-7 sm:py-7 print:max-w-none print:p-0",
            wide ? "max-w-none" : "max-w-[88rem]",
          )}
        >
          <Suspense fallback={<PageSkeleton />}>
            <Outlet />
          </Suspense>
        </div>
      </main>

      {palette !== "never" && (
        <Suspense>
          <Palette open={palette === "open"} onOpenChange={(o) => setPalette(o ? "open" : "closed")} />
        </Suspense>
      )}
      <Dialog open={help} onOpenChange={setHelp} title="Keyboard shortcuts" size="lg">
        <Shortcuts />
      </Dialog>
      <Toaster theme={theme} />
      <ScrollRestoration />
    </div>
  );
}

const OrgName = () => <span className="title-type min-w-0 flex-1 truncate text-lg">{useMe().organization.name}</span>;
