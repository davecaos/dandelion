import { FileTextIcon, TrashIcon } from "@phosphor-icons/react";
import type { Meta, StoryObj } from "@storybook/react-vite";
import { fn } from "storybook/test";
import IconButton from "./IconButton";
import Row from "./Row";

const meta = {
  component: Row,
  // Elements cannot be edited as text.
  argTypes: {
    icon: { control: false },
    actions: { control: false },
    children: { control: false },
  },
  args: {
    icon: <FileTextIcon className="shrink-0" size={36} />,
    title: "Letter.txt",
    tooltip: "Open the file",
    children: <span className="text-sm opacity-80">4.0 KiB</span>,
    actions: (
      <IconButton label="Remove">
        <TrashIcon size={18} />
      </IconButton>
    ),
    onClick: fn(),
  },
} satisfies Meta<typeof Row>;

export default meta;

type Story = StoryObj<typeof meta>;

export const Default: Story = {};

export const LongTitle: Story = {
  args: { title: "A title that does not fit in the row, ".repeat(6) },
};
