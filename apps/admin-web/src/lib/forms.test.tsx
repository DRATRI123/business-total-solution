import { ApiError } from "@businessos/api-client";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it, vi } from "vitest";
import { z } from "zod";
import { ApiFormView, DecimalField, SubmitButton, TextField, useApiForm } from "./forms";
import * as s from "./schema";

const schema = z.object({ name: s.text(50), items: z.array(z.object({ price: s.decimal() })) });

function Form({ submit, onDone }: { submit: (v: unknown, intent: string) => Promise<unknown>; onDone: () => void }) {
  const state = useApiForm({ schema, defaults: { name: "", items: [{ price: "" }] }, submit, onDone });
  return (
    <ApiFormView state={state}>
      <TextField name="name" label="Name" required />
      <DecimalField name="items.0.price" label="Price" required />
      <SubmitButton state={state}>Save</SubmitButton>
    </ApiFormView>
  );
}
const save = () => userEvent.click(screen.getByRole("button", { name: "Save" }));

it("does not send an incomplete form", async () => {
  const submit = vi.fn();
  render(<Form submit={submit} onDone={vi.fn()} />);
  await save();
  expect(submit).not.toHaveBeenCalled();
  expect(screen.getByLabelText(/^Name/)).toBeInvalid();
  expect(screen.getByLabelText(/^Name/)).toHaveFocus();
});

it("shows server problems on their fields, repeats with the same id and takes a new id after success", async () => {
  const submit = vi
    .fn()
    .mockRejectedValueOnce(
      new ApiError(422, "VALIDATION_FAILED", "invalid", {
        "items[0].price": "is too high",
        warehouse_id: "is not active",
      }),
    )
    .mockRejectedValueOnce(new ApiError(0, "NETWORK", "offline"))
    .mockResolvedValue({});
  const onDone = vi.fn();
  render(<Form submit={submit} onDone={onDone} />);
  await userEvent.type(screen.getByLabelText(/^Name/), "Asha");
  await userEvent.type(screen.getByLabelText(/^Price/), "10.50");

  await save();
  expect(screen.getByLabelText(/^Price/)).toHaveAccessibleDescription(/Is too high/);
  expect(screen.getByText("Warehouse id is not active.")).toBeVisible();

  await save();
  expect(onDone).not.toHaveBeenCalled();
  await save();
  expect(onDone).toHaveBeenCalledOnce();
  await save();

  const ids = submit.mock.calls.map((c) => c[1] as string);
  expect(new Set(ids.slice(0, 3)).size).toBe(1);
  expect(ids[3]).not.toBe(ids[0]);
  expect(submit.mock.calls[0]![0]).toEqual({ name: "Asha", items: [{ price: "10.50" }] });
});
