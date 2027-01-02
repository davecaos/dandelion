import { GearSixIcon, LeafIcon } from "@phosphor-icons/react";
import type { Meta, StoryObj } from "@storybook/react-vite";
import Header from "./Header";
import IconButton from "./IconButton";

const meta = {
  component: Header,
  // Elements cannot be edited as text.
  argTypes: {
    icon: { control: false },
    actions: { control: false },
  },
  args: {
    icon: <LeafIcon size={40} />,
    title: "Garden",
    actions: (
      <IconButton label="Preferences">
        <GearSixIcon size={20} weight="bold" />
      </IconButton>
    ),
  },
} satisfies Meta<typeof Header>;

export default meta;

type Story = StoryObj<typeof meta>;

export const Default: Story = {};
