# The Dandelion UI

This folder is the window you see: a React 19 app in TypeScript, styled with Tailwind CSS 4 and built with Vite. Torrents are downloaded by the Rust code in [`src-tauri/`](../src-tauri/), and the UI only shows their state and sends commands.

## How it fits together

```
main.tsx                    App, or ui/Installer.tsx when it runs from the disk image
App.tsx                     state, errors, and what each action does
├── ui/Splash.tsx           loading animation
├── components/Header.tsx
├── ui/AddForm.tsx          a link to paste, and the button that adds it or opens the file dialog
├── ui/TorrentList.tsx      one Row per torrent
│   ├── components/SortableList.tsx  dragging a row to another place
│   └── components/Row.tsx
└── components/Dialog.tsx
    ├── ui/FolderForm.tsx   where to download, asked the first time
    │   └── ui/FolderPicker.tsx  a folder, and the button to change it
    ├── ui/RemoveForm.tsx   whether to delete the downloaded files too
    ├── ui/ExistingFilesForm.tsx  what to do with the files that are already there
    ├── ui/SettingsForm.tsx speed limits, folder and files of a torrent
    │   └── ui/FolderPicker.tsx
    ├── ui/PreferencesForm.tsx  the folder, the queue, the end of the downloads, opening at login and the schedule
    │   ├── ui/FolderPicker.tsx
    │   ├── components/Switch.tsx
    │   ├── ui/ScheduleGrid.tsx the weekly schedule
    │   └── ui/ModePicker.tsx   the mode to paint the hours with
    └── ui/Countdown.tsx    the minute to cancel before that is done
```

| File                 | What it is for                                                              |
| -------------------- | --------------------------------------------------------------------------- |
| `main.tsx`           | Mounts `App`, or `Installer` when the app runs from the disk image.         |
| `api.ts`             | Every call to Rust, and the types of the data. No other file uses `invoke`. |
| `format.ts`          | Turns bytes into text such as `1.5 GiB`.                                    |
| `App.css`            | Loads Tailwind, and sets the theme colors and the look of every button.     |
| `tokens.stories.tsx` | Shows the colors, corners and text sizes in Storybook.                      |
| `components/`        | Generic components, which know nothing about torrents.                      |
| `ui/`                | The parts of this app, such as the torrent list and the loading animation.  |
| `assets/`            | The logo, the loading animation and the images of the installer.            |

Data goes one way:

1. `App` asks Rust for the list, and for the countdown if there is one, once a second and keeps them in state.
2. It passes the torrents down as props, along with callbacks such as `onPause`.
3. A click runs a callback. `App` calls the matching function in `api.ts` through `run()`, which shows any error and then refreshes the list.

The header stays in place and the list scrolls below it, so the window itself never scrolls. Rows take the full width of the window.

`SortableList` follows the pointer itself instead of using HTML drag and drop, which Tauri can take over to receive files. It only tells where a row was dropped: `App` shows the new order at once, and Rust saves it.

The loading animation ends in two steps: the dandelion fades out once it has lost its seeds, and then its background does, with the app already behind it. A dialog would be drawn over that background, so the one that asks for the folder waits until it is gone.

`Installer` places the loading animation at the frame that matches how far the icon was dragged, so the seeds go back when the icon does. When the icon is dropped on the folder, the flowers of the background burst (`ui/Flowers.tsx`) while Rust copies the app, and then the installed app opens. Their stems are part of `installer-background.svg`, so change both together.

There is no router and no state library. `main.tsx` chooses the screen once, and `useState` is enough for each one.

## Adding a component

First decide where it goes:

- **`src/components/`** if it would make sense in an app that has nothing to do with torrents, like `Button`, `Header`, `Row`, `SortableList`, `Dialog` and `Switch`. It must not import from `api.ts` or have "torrent" in its name, props or styles.
- **`src/ui/`** if it only makes sense in Dandelion, like `TorrentList`, `SettingsForm` and `Splash`. Build it from the generic components when they fit.

Extract a component when a second place needs it, or when a file is doing two jobs. Until then, keep the markup where it is used.

Then write it like the others:

- One component per file, named like the file, as a function with a default export.
- An `interface Props` above it. Name callbacks `onSomething`.
- Pass content in as `children` or a `ReactNode` prop, as `Header` and `Row` do with `icon` and `actions`, instead of adding a flag for each variant.
- Let `App` call Rust. Components receive data and callbacks as props.
- If it is in `components/`, add a `Name.stories.tsx` next to it with a story for each state.

For example, `src/components/Badge.tsx`:

```tsx
import type { ReactNode } from "react";

interface Props {
  icon: ReactNode;
  label: string;
}

function Badge({ icon, label }: Props) {
  return (
    <span className="inline-flex items-center gap-1 text-sm">
      {icon}
      {label}
    </span>
  );
}

export default Badge;
```

### Styles

Style with [Tailwind](https://tailwindcss.com/docs) classes in the component. There is no `tailwind.config.js`: Tailwind 4 is configured in `App.css`.

- Use the theme colors, such as `text-accent`, `border-danger` and `bg-page`. They change by themselves in dark mode, so they need no `dark:` variant.
- To add a color, declare it in the `@theme` block of `App.css`, and give it a dark value in the `@variant dark` block if it needs one. Storybook shows it by itself.
- Use `Button`, `IconButton`, `TextField` and `Select` instead of the plain elements. Their `className` is for what depends on the place, such as the width or the margins.
- Write a plain `<button>` only for something that does not look like one, such as an hour of the schedule. It starts with the look of every button, from `App.css`, so remove what it does not need.
- Corners are `rounded-sm` for small parts, `rounded-lg` for controls and boxes, and `rounded-xl` for dialogs.
- Borders are `border-line`.
- Write class names in full. Tailwind finds them by reading the source, so `` `text-${state}` `` produces no CSS. Use a map from value to class, like `STATE_COLORS` in `ui/TorrentList.tsx`.
- Check light and dark mode.

### Icons and accessibility

- Icons come from [Phosphor](https://phosphoricons.com), imported from `@phosphor-icons/react` with the `Icon` suffix: `TrashIcon`.
- Use a real `<button>` for anything that can be clicked, and never put one button inside another. `Row` shows how to lay buttons over a clickable area.
- Use `IconButton` for a button with only an icon. Its `label` is the tooltip and the name for screen readers.

### Storybook

```sh
npm run storybook
```

It opens the tokens and every generic component at <http://localhost:6006>, without Rust. The button in the toolbar changes between light and dark mode. The parts in `ui/` have no stories: the tests cover them.

The configuration is in [`.storybook/`](../.storybook/). Its `preview.css` loads `App.css` and makes the `dark` variant follow the toolbar instead of the system, so write dark styles with that variant and not with `prefers-color-scheme`.

## Calling something new in Rust

1. Write the command in Rust. [The backend README](../src-tauri/README.md#adding-a-command) has the steps.
2. Add a typed function for it in `api.ts`. Tauri turns `infoHash` in TypeScript into `info_hash` in Rust. Add what it sends to `api.calls.json` and `api.test.ts`, so that the Rust tests check it too.
3. Call it from `App.tsx` inside `run()`, and pass it down as a callback.

## Checking your changes

From the root of the project:

```sh
npm run tauri dev   # the app, reloading as you edit
npm run storybook   # the generic components
npm run build       # type check and production build
npm test            # unit tests
npm run test:e2e    # Playwright tests
```

TypeScript runs in strict mode and fails on unused variables. The tests do not check how things look, so try your change in the app too, in light and dark mode and in a narrow window.

Where to put a test:

- **Next to the file, as `Name.test.tsx`,** for what one component or function does with its data. These run in jsdom, which has no layout and no `<dialog>` support.
- **In [`e2e/`](../e2e/)** for what needs a real browser: layout, scrolling, dialogs, and actions that go through `App`. `openApp` in `fakeBackend.ts` opens the app with a fake Rust side. Add new commands there, and check what the UI sent with `calls`.
