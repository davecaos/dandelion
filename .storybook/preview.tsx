import type { Preview } from "@storybook/react-vite";
import "./preview.css";

const preview: Preview = {
  tags: ["autodocs"],
  parameters: { layout: "fullscreen" },
  initialGlobals: { theme: "light" },
  globalTypes: {
    theme: {
      description: "Light or dark mode",
      toolbar: {
        icon: "mirror",
        items: [
          { value: "light", title: "Light" },
          { value: "dark", title: "Dark" },
        ],
        dynamicTitle: true,
      },
    },
  },
  decorators: [
    (Story, { globals }) => {
      document.documentElement.dataset.theme = globals.theme;
      return (
        <div className="bg-page p-6 text-ink">
          <Story />
        </div>
      );
    },
  ],
};

export default preview;
