import type { Meta, StoryObj } from "@storybook/react-vite";
import TextField from "./TextField";

const meta = {
  component: TextField,
  args: { "aria-label": "Name" },
} satisfies Meta<typeof TextField>;

export default meta;

type Story = StoryObj<typeof meta>;

export const Default: Story = { args: { defaultValue: "Ada" } };

export const Placeholder: Story = { args: { placeholder: "Your name" } };

export const WithLabel: Story = {
  args: {
    "aria-label": undefined,
    className: "ml-auto w-33",
    type: "number",
    placeholder: "No limit",
  },
  render: (args) => (
    <label className="flex max-w-sm items-center gap-2">
      Speed limit
      <TextField {...args} />
      KiB/s
    </label>
  ),
};
