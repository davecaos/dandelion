import type { Meta, StoryObj } from "@storybook/react-vite";
import { useArgs } from "storybook/preview-api";
import { fn } from "storybook/test";
import SortableList from "./SortableList";

const meta = {
  component: SortableList,
  // Elements cannot be edited as text.
  argTypes: {
    items: { control: false },
  },
  args: {
    items: ["First", "Second", "Third"].map((name) => ({
      id: name,
      content: (
        <div className="rounded-lg border border-line bg-control px-3 py-2">
          {name}
        </div>
      ),
    })),
    onMove: fn(),
  },
  render: function Render(args) {
    const [, update] = useArgs();
    return (
      <SortableList
        {...args}
        onMove={(id, index) => {
          args.onMove(id, index);
          const moved = args.items.filter((item) => item.id === id);
          const others = args.items.filter((item) => item.id !== id);
          update({
            items: [
              ...others.slice(0, index),
              ...moved,
              ...others.slice(index),
            ],
          });
        }}
      />
    );
  },
} satisfies Meta<typeof SortableList>;

export default meta;

type Story = StoryObj<typeof meta>;

export const Default: Story = {};
