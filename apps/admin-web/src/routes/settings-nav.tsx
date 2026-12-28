import { SectionNav } from "../lib/list";
import { useCan } from "../lib/session-store";

export const useSettingsPages = () => {
  const can = useCan();
  return [
    ["/settings/organization", "Organization", can("org.manage")],
    ["/settings/users", "Users", can("users.read")],
    ["/settings/roles", "Roles", can("users.read")],
    ["/settings/territories", "Territories", can("users.manage")],
    ["/settings/sync", "Sync issues", can("sync.manage")],
    ["/settings/audit", "Audit log", can("audit.read")],
  ] as const;
};

export const SettingsNav = () => <SectionNav label="Settings pages" items={useSettingsPages()} />;
