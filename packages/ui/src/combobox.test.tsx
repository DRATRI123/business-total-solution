import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { expect, it, vi } from "vitest";
import { Combobox } from "./combobox";

const all = ["Anand", "Shree", "Shreeji"];

function Picker({ stale, items, onSelect }: { stale: boolean; items: string[]; onSelect: (v: string) => void }) {
  const [query, setQuery] = useState("");
  return (
    <Combobox
      selected={null}
      onSelect={onSelect}
      query={query}
      onQueryChange={setQuery}
      items={items}
      stale={stale}
      itemKey={(v) => v}
      renderItem={(v) => v}
      placeholder="Choose"
      searchLabel="Search customers"
    />
  );
}
const open = () => userEvent.click(screen.getByRole("button", { name: "Search customers" }));

it("never picks from results of an earlier query, and picks a single match once it arrives", async () => {
  const onSelect = vi.fn();
  const { rerender } = render(<Picker stale items={all} onSelect={onSelect} />);
  await open();
  await userEvent.keyboard("Shree{Enter}");
  expect(onSelect).not.toHaveBeenCalled();
  rerender(<Picker stale={false} items={["Shree"]} onSelect={onSelect} />);
  await vi.waitFor(() => expect(onSelect).toHaveBeenCalledExactlyOnceWith("Shree"));
});

it("leaves the choice open when several match", async () => {
  const onSelect = vi.fn();
  const { rerender } = render(<Picker stale items={all} onSelect={onSelect} />);
  await open();
  await userEvent.keyboard("Shree{Enter}");
  rerender(<Picker stale={false} items={["Shree", "Shreeji"]} onSelect={onSelect} />);
  await new Promise((r) => setTimeout(r, 20));
  expect(onSelect).not.toHaveBeenCalled();
  await userEvent.keyboard("{ArrowDown}{Enter}");
  expect(onSelect).toHaveBeenCalledExactlyOnceWith("Shreeji");
});
