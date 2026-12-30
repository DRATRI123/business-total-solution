// Mocked: the answers of the Rust side are made up. smoke/live.sh drives the real app.
import type { Me } from "@businessos/api-client";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { cleanup, render, screen } from "@testing-library/react";
import { MemoryRouter } from "react-router";
import { afterEach, expect, test } from "vitest";
import { SessionContext } from "./lib/data";
import { refusal } from "./lib/labels";
import type { LocalRecord, SyncStatus } from "./lib/native";
import { SyncBar } from "./shell";

afterEach(() => {
  cleanup();
  clearMocks();
});

const idle: SyncStatus = {
  state: "idle",
  pending: 0,
  rejected: 0,
  affected: 0,
  last_success: "2026-12-01T06:00:00Z",
  last_error: null,
  next_attempt: null,
};
function show(status: Partial<SyncStatus>, waitingDays: number | null) {
  mockIPC((command) => (command === "sync_status" ? { ...idle, ...status } : waitingDays));
  const me = { organization: { timezone: "Asia/Kolkata" }, user: { email: "a@example.test" } } as Me;
  render(
    <QueryClientProvider client={new QueryClient()}>
      <SessionContext value={{ me, device: null, platform: "linux", server: "" }}>
        <MemoryRouter>
          <SyncBar />
        </MemoryRouter>
      </SessionContext>
    </QueryClientProvider>,
  );
}

test("a full reload asked for by the server is not shown as an error", async () => {
  show({ state: "failed", last_error: { code: "SYNC", detail: { error_code: "SYNC_RESET" } } }, null);
  expect((await screen.findByRole("status")).textContent).toBe("Syncing");
  expect(screen.queryByText(/administrator/)).toBeNull();
});

test("other failures are shown", async () => {
  show({ state: "failed", last_error: { code: "SYNC", detail: { error_code: "OTHER" } } }, null);
  expect((await screen.findByRole("status")).textContent).toBe("Sync does not work");
  expect(screen.getByText(/administrator/).textContent).toContain("OTHER");
});

test("unsent work gets a warning after a week", async () => {
  show({ state: "offline", pending: 2 }, 7);
  await screen.findByText(/oldest unsent record is 7 days old/);
  cleanup();
  show({ state: "offline", pending: 2 }, 6);
  await screen.findByText("2 waiting to send");
  expect(screen.queryByText(/days old/)).toBeNull();
});

test("a bill the server cannot place is never to be discarded", () => {
  const record = { kind: "pos_sale.create", affected_by: [], error_code: "VALIDATION_FAILED" };
  const error_message = "offline.invoice_no: is far beyond the last bill of P01, which was number 3";
  expect(refusal({ ...record, error_message } as unknown as LocalRecord).help).toContain("Do not discard it");
});
