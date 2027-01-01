import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, test, vi } from "vitest";
import Button from "./Button";
import IconButton from "./IconButton";

afterEach(cleanup);

test("only submits the form when asked to", async () => {
  const onSubmit = vi.fn((event) => event.preventDefault());
  render(
    <form onSubmit={onSubmit}>
      <Button>Cancel</Button>
      <IconButton label="Search">+</IconButton>
      <Button type="submit">Save</Button>
    </form>,
  );

  await userEvent.click(screen.getByRole("button", { name: "Cancel" }));
  await userEvent.click(screen.getByRole("button", { name: "Search" }));
  expect(onSubmit).not.toHaveBeenCalled();

  await userEvent.click(screen.getByRole("button", { name: "Save" }));
  expect(onSubmit).toHaveBeenCalledOnce();
});

test("names a button that only has an icon", () => {
  render(<IconButton label="Search">+</IconButton>);

  const button = screen.getByRole("button", { name: "Search" });
  expect(button.title).toBe("Search");
});
