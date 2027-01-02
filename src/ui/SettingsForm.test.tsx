import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, test, vi } from "vitest";
import type { TorrentFile, TorrentSettings } from "../api";
import SettingsForm from "./SettingsForm";

const FILES: TorrentFile[] = [
  { id: 0, path: "show/1.mkv", bytes: 1024, downloadedBytes: 1024 },
  { id: 1, path: "show/2.mkv", bytes: 2048, downloadedBytes: 1024 },
  { id: 2, path: "show/3.mkv", bytes: 4096, downloadedBytes: 0 },
];

afterEach(cleanup);

function renderForm(
  settings: Partial<TorrentSettings> = {},
  files: TorrentFile[] = FILES,
) {
  const onSave = vi.fn();
  const onCancel = vi.fn();
  render(
    <SettingsForm
      options={{
        settings: {
          downloadLimit: null,
          uploadLimit: null,
          onlyFiles: null,
          ...settings,
        },
        folder: "/Users/ada/Downloads",
        files,
      }}
      onChooseFolder={(_, onChosen) => onChosen("/Users/ada/Movies")}
      onCancel={onCancel}
      onSave={onSave}
    />,
  );
  return { user: userEvent.setup(), onSave, onCancel };
}

function limit(label: string) {
  return screen.getByLabelText<HTMLInputElement>(label, { exact: false });
}

function file(name: string) {
  return screen.getByRole<HTMLInputElement>("checkbox", {
    name: new RegExp(name),
  });
}

function save() {
  return screen.getByRole<HTMLButtonElement>("button", { name: "Save" });
}

test("shows limits in KiB/s and saves them in bytes per second", async () => {
  const { user, onSave } = renderForm({ downloadLimit: 64 * 1024 });
  expect(limit("Download limit").value).toBe("64");
  expect(limit("Upload limit").value).toBe("");

  await user.clear(limit("Download limit"));
  await user.type(limit("Upload limit"), "32");
  await user.click(save());

  expect(onSave).toHaveBeenCalledExactlyOnceWith(
    {
      downloadLimit: null,
      uploadLimit: 32 * 1024,
      onlyFiles: null,
    },
    "/Users/ada/Downloads",
  );
});

test("saves the chosen folder", async () => {
  const { user, onSave } = renderForm();

  await user.click(screen.getByRole("button", { name: "Change folder" }));
  expect(screen.getByText("/Users/ada/Movies")).toBeDefined();
  await user.click(save());

  expect(onSave.mock.lastCall?.[1]).toBe("/Users/ada/Movies");
});

test("does not save a limit lower than 16 KiB/s", async () => {
  const { user, onSave } = renderForm();

  await user.type(limit("Download limit"), "15");
  await user.click(save());

  expect(onSave).not.toHaveBeenCalled();
});

test("saves the ids of the chosen files in order", async () => {
  const { user, onSave } = renderForm({ onlyFiles: [2] });
  expect(file("1.mkv").checked).toBe(false);
  expect(file("3.mkv").checked).toBe(true);

  await user.click(file("1.mkv"));
  await user.click(save());

  expect(onSave.mock.lastCall?.[0].onlyFiles).toEqual([0, 2]);
});

test("saves no file list when every file is chosen", async () => {
  const { user, onSave } = renderForm({ onlyFiles: [1] });

  await user.click(file("All files"));
  await user.click(save());

  expect(onSave.mock.lastCall?.[0].onlyFiles).toBeNull();
});

test("needs at least one file to save", async () => {
  const { user } = renderForm();

  await user.click(file("All files"));
  expect(save().disabled).toBe(true);

  await user.click(file("2.mkv"));
  expect(save().disabled).toBe(false);
});

test("does not offer to choose files when there is only one", () => {
  renderForm({}, FILES.slice(0, 1));

  expect(screen.queryAllByRole("checkbox")).toEqual([]);
});

test("cancels without saving", async () => {
  const { user, onSave, onCancel } = renderForm();

  await user.click(screen.getByRole("button", { name: "Cancel" }));

  expect(onCancel).toHaveBeenCalledOnce();
  expect(onSave).not.toHaveBeenCalled();
});
