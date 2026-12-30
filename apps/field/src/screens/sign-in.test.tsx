// Mocked: the answers of the Rust side are made up. smoke/live.sh drives the real app.
import { QueryClientProvider } from "@tanstack/react-query";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, test } from "vitest";
import { queryClient } from "../lib/data";
import { SignIn } from "./sign-in";

afterEach(() => {
  cleanup();
  clearMocks();
});

function signIn(server: string, kind: string) {
  mockIPC(() => Promise.reject(Object.assign(new Error("failed"), { code: "SYNC", detail: { kind } })));
  render(
    <QueryClientProvider client={queryClient}>
      <SignIn server={server} />
    </QueryClientProvider>,
  );
  fireEvent.click(screen.getByRole("button", { name: "Sign in" }));
}

test.each(["http://127.0.0.1:8765", "localhost:8765", " 127.0.0.1 "])(
  "the PC's own address %s is explained",
  async (server) => {
    signIn(server, "offline");
    await screen.findByText(/always means this device itself/);
  },
);

test("other failures keep their own message", async () => {
  signIn("https://localhost.example.com", "offline");
  await screen.findByText(/Check the internet connection/);
  cleanup();
  signIn("http://127.0.0.1:8765", "unauthorized");
  await screen.findByText(/password is not right/);
});
