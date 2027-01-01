import type { Meta, StoryObj } from "@storybook/react-vite";
import { useArgs } from "storybook/preview-api";
import { fn } from "storybook/test";
import Switch from "./Switch";

const meta = {
  component: Switch,
  args: {
    label: "Night mode",
    onText: "Enabled",
    offText: "Disabled",
    onChange: fn(),
  },
  render: function Render(args) {
    const [, update] = useArgs();
    return (
      <Switch
        {...args}
        onChange={(checked) => {
          args.onChange(checked);
          update({ checked });
        }}
      />
    );
  },
} satisfies Meta<typeof Switch>;

export default meta;

type Story = StoryObj<typeof meta>;

export const On: Story = { args: { checked: true } };

export const Off: Story = { args: { checked: false } };
