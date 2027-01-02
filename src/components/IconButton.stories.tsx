import { PlusIcon } from "@phosphor-icons/react";
import type { Meta, StoryObj } from "@storybook/react-vite";
import { fn } from "storybook/test";
import IconButton from "./IconButton";

const meta = {
  component: IconButton,
  // Elements cannot be edited as text.
  argTypes: {
    children: { control: false },
  },
  args: {
    label: "Add",
    children: <PlusIcon size={20} weight="bold" />,
    onClick: fn(),
  },
} satisfies Meta<typeof IconButton>;

export default meta;

type Story = StoryObj<typeof meta>;

export const Default: Story = {};

export const Disabled: Story = { args: { disabled: true } };
