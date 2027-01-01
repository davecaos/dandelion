import type { Meta, StoryObj } from "@storybook/react-vite";
import { fn } from "storybook/test";
import Button from "./Button";
import Dialog from "./Dialog";

const meta = {
  component: Dialog,
  // Elements cannot be edited as text.
  argTypes: {
    children: { control: false },
  },
  args: {
    title: "Remove file",
    subtitle: "Letter.txt",
    onClose: fn(),
    children: (
      <>
        <p className="mb-4">Do you want to delete it for good?</p>
        <div className="flex justify-end gap-2">
          <Button>Cancel</Button>
          <Button danger>Delete</Button>
        </div>
      </>
    ),
  },
  // In a frame of its own, because an open dialog blocks the rest of the page.
  parameters: { docs: { story: { inline: false, height: "18rem" } } },
} satisfies Meta<typeof Dialog>;

export default meta;

type Story = StoryObj<typeof meta>;

export const Default: Story = {};

export const Wide: Story = { args: { wide: true } };
