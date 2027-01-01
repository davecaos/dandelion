import type { Meta, StoryObj } from "@storybook/react-vite";
import Select from "./Select";

const meta = {
  component: Select,
  args: {
    "aria-label": "Size",
    children: (
      <>
        <option>Small</option>
        <option>Medium</option>
        <option>Large</option>
      </>
    ),
  },
} satisfies Meta<typeof Select>;

export default meta;

type Story = StoryObj<typeof meta>;

export const Default: Story = {};

export const WithLabel: Story = {
  args: { "aria-label": undefined, className: "ml-auto" },
  render: (args) => (
    <label className="flex max-w-sm items-center gap-2">
      Size
      <Select {...args} />
    </label>
  ),
};
