import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, test, vi } from "vitest";
import Switch from "./Switch";

afterEach(cleanup);

test.each([true, false])("asks for the opposite of %s", async (checked) => {
  const onChange = vi.fn();
  render(
    <Switch
      checked={checked}
      onChange={onChange}
      label="Night mode"
      onText="Yes"
      offText="No"
    />,
  );
  const toggle = screen.getByRole("switch", { name: "Night mode", checked });

  await userEvent.click(toggle);
  await userEvent.keyboard(" ");

  expect(onChange.mock.calls).toEqual([[!checked], [!checked]]);
});
