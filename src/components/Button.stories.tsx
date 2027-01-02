import { FolderIcon } from "@phosphor-icons/react";
import type { Meta, StoryObj } from "@storybook/react-vite";
import { fn } from "storybook/test";
import Button from "./Button";

const meta = {
  component: Button,
  args: { children: "Save", onClick: fn() },
} satisfies Meta<typeof Button>;

export default meta;

type Story = StoryObj<typeof meta>;

export const Default: Story = {};

export const Danger: Story = { args: { danger: true, children: "Delete" } };

export const Disabled: Story = { args: { disabled: true } };

export const WithIcon: Story = {
  // Elements cannot be edited as text.
  argTypes: { children: { control: false } },
  args: {
    children: (
      <>
        <FolderIcon size={20} />
        Open folder
      </>
    ),
  },
};
