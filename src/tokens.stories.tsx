import type { Meta, StoryObj } from "@storybook/react-vite";
import css from "./App.css?raw";

const COLORS = new Set(
  Array.from(css.matchAll(/--color-([\w-]+):/g), ([, name]) => name),
);

const CORNERS = [
  {
    className: "rounded-sm",
    use: "Small parts, such as a progress bar or an hour",
  },
  { className: "rounded-lg", use: "Controls and boxes" },
  { className: "rounded-xl", use: "Dialogs" },
];

const TEXT = [
  { className: "text-2xl font-bold", use: "Title of the window" },
  { className: "text-lg/6 font-bold", use: "Title of a dialog" },
  { className: "text-base", use: "Everything else" },
  { className: "text-sm opacity-70", use: "Help below a control" },
  { className: "text-xs", use: "Inside a switch or the schedule" },
];

const meta = { title: "Tokens" } satisfies Meta;

export default meta;

type Story = StoryObj<typeof meta>;

export const Colors: Story = {
  render: () => {
    const theme = getComputedStyle(document.documentElement);
    return (
      <ul className="grid grid-cols-[repeat(auto-fill,minmax(11rem,1fr))] gap-4">
        {Array.from(COLORS, (name) => (
          <li key={name}>
            <div
              className="h-16 rounded-lg border border-line"
              style={{ backgroundColor: `var(--color-${name})` }}
            />
            <p className="mt-1 font-medium">{name}</p>
            <p className="text-sm wrap-anywhere opacity-70">
              {theme.getPropertyValue(`--color-${name}`)}
            </p>
          </li>
        ))}
      </ul>
    );
  },
};

export const Corners: Story = {
  render: () => (
    <ul className="flex flex-wrap gap-6">
      {CORNERS.map(({ className, use }) => (
        <li key={className} className="w-44">
          <div className={`h-16 border border-line bg-control ${className}`} />
          <p className="mt-1 font-medium">{className}</p>
          <p className="text-sm opacity-70">{use}</p>
        </li>
      ))}
    </ul>
  ),
};

export const Text: Story = {
  render: () => (
    <ul className="space-y-4">
      {TEXT.map(({ className, use }) => (
        <li key={className}>
          <p className={className}>{use}</p>
          <p className="text-sm opacity-70">{className}</p>
        </li>
      ))}
    </ul>
  ),
};
