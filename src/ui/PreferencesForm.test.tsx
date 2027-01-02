import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ComponentProps } from "react";
import { afterEach, expect, test, vi } from "vitest";
import type { AppSettings, SlotMode } from "../api";
import PreferencesForm from "./PreferencesForm";

afterEach(cleanup);

function week(mode: SlotMode): SlotMode[][] {
  return Array.from({ length: 7 }, () => Array<SlotMode>(24).fill(mode));
}

function defaultSettings(overrides: Partial<AppSettings> = {}): AppSettings {
  return {
    afterDownloads: "nothing",
    scheduleEnabled: true,
    schedule: week("active"),
    maxDownloads: 3,
    downloadFolder: "/Users/ada/Downloads",
    globalDownloadLimit: null,
    globalUploadLimit: null,
    altDownloadLimit: null,
    altUploadLimit: null,
    maxSeedRatio: null,
    maxSeedMinutes: null,
    minimizeToTray: false,
    notifyOnComplete: true,
    listenPort: null,
    enableUpnp: true,
    enableDht: true,
    bindInterface: null,
    ...overrides,
  };
}

function renderForm(
  settings: Partial<AppSettings> = {},
  opensAtLogin: boolean | null = false,
) {
  const onSave = vi.fn<ComponentProps<typeof PreferencesForm>["onSave"]>();
  const onCancel = vi.fn();
  render(
    <PreferencesForm
      settings={defaultSettings(settings)}
      opensAtLogin={opensAtLogin}
      onChooseFolder={(_, onChosen) => onChosen("/Users/ada/Movies")}
      onCancel={onCancel}
      onSave={onSave}
    />,
  );
  const user = userEvent.setup();
  return {
    user,
    onCancel,
    onSave,
    async savedSchedule() {
      await user.click(button("Save"));
      return onSave.mock.lastCall![0].schedule;
    },
  };
}

function button(name: string) {
  return screen.getByRole("button", { name });
}

function cell() {
  return screen.queryByRole("button", { name: /^Monday 00:00/ });
}

test("saves what to do when the downloads finish", async () => {
  const { user, onSave } = renderForm();

  await user.selectOptions(
    screen.getByLabelText("When downloads finish"),
    "Shut down the computer",
  );
  await user.click(button("Save"));

  expect(onSave).toHaveBeenCalledExactlyOnceWith(
    defaultSettings({ afterDownloads: "shutDown" }),
    false,
  );
});

test("saves global speed limits, seeding rules, tray, and network settings", async () => {
  const { user, onSave } = renderForm();

  await user.type(screen.getByLabelText(/Global download limit/), "128");
  await user.type(screen.getByLabelText(/Global upload limit/), "64");
  await user.type(screen.getByLabelText(/Stop seeding at ratio/), "1.5");
  await user.type(screen.getByLabelText(/Stop seeding after/), "90");
  await user.click(
    screen.getByRole("switch", {
      name: "Keep running in the tray when closed",
    }),
  );
  await user.click(button("Network settings"));
  await user.type(screen.getByLabelText("Listen port"), "51413");
  await user.type(screen.getByLabelText("Network interface (VPN)"), "utun4");
  await user.click(
    screen.getByRole("switch", { name: "UPnP port forwarding" }),
  );
  await user.click(button("Save"));

  expect(onSave.mock.lastCall![0]).toMatchObject({
    globalDownloadLimit: 128 * 1024,
    globalUploadLimit: 64 * 1024,
    maxSeedRatio: 1.5,
    maxSeedMinutes: 90,
    minimizeToTray: true,
    listenPort: 51413,
    bindInterface: "utun4",
    enableUpnp: false,
  });
});

test.each([true, false])("changes opening at login from %s", async (before) => {
  const { user, onSave } = renderForm({}, before);
  const toggle = screen.getByRole("switch", { name: "Open at login" });
  expect(toggle.ariaChecked).toBe(String(before));

  await user.click(toggle);
  await user.click(button("Save"));

  expect(onSave.mock.lastCall![1]).toBe(!before);
});

test("does not offer to open at login if it cannot be changed", async () => {
  const { user, onSave } = renderForm({}, null);
  expect(screen.queryByText("Open at login")).toBeNull();

  await user.click(button("Save"));

  expect(onSave.mock.lastCall![1]).toBeNull();
});

test("saves the chosen download folder", async () => {
  const { user, onSave } = renderForm();
  expect(screen.getByText("/Users/ada/Downloads")).not.toBeNull();

  await user.click(button("Change folder"));
  expect(screen.getByText("/Users/ada/Movies")).not.toBeNull();
  await user.click(button("Save"));

  expect(onSave.mock.lastCall![0].downloadFolder).toBe("/Users/ada/Movies");
});

test.each([
  ["1", 1],
  ["", null],
])("saves %j as the limit of downloads", async (text, maxDownloads) => {
  const { user, onSave } = renderForm();
  const field = screen.getByLabelText("Downloads at the same time");

  await user.clear(field);
  await user.type(field, text || "{Tab}");
  await user.click(button("Save"));

  expect(onSave.mock.lastCall![0].maxDownloads).toBe(maxDownloads);
});

test("does not save a limit of no downloads at all", async () => {
  const { user, onSave } = renderForm();
  const field = screen.getByLabelText("Downloads at the same time");

  await user.clear(field);
  await user.type(field, "0");
  await user.click(button("Save"));

  expect(onSave).not.toHaveBeenCalled();
});

test("folds the week without turning the schedule off", async () => {
  const { user, onSave } = renderForm({ schedule: week("off") });
  expect(cell()).not.toBeNull();

  await user.click(button("Follow a weekly schedule"));
  expect(cell()).toBeNull();
  await user.click(button("Save"));

  expect(onSave.mock.lastCall![0].scheduleEnabled).toBe(true);
});

test("turns the schedule on and off, and keeps the hours", async () => {
  const { user, onSave } = renderForm({
    scheduleEnabled: false,
    schedule: week("off"),
  });
  const toggle = screen.getByRole("switch", {
    name: "Follow a weekly schedule",
  });
  expect(cell()).toBeNull();

  await user.click(toggle);
  expect(cell()).not.toBeNull();
  await user.click(button("Save"));
  await user.click(toggle);
  expect(cell()).toBeNull();
  await user.click(button("Save"));

  expect(onSave.mock.calls.map(([settings]) => settings)).toEqual([
    expect.objectContaining({ scheduleEnabled: true, schedule: week("off") }),
    expect.objectContaining({ scheduleEnabled: false, schedule: week("off") }),
  ]);
});

test("paints the whole week", async () => {
  const { user, savedSchedule } = renderForm({ schedule: week("off") });

  await user.click(button("The whole week"));

  expect(await savedSchedule()).toEqual(week("active"));
});

test("paints one hour with the chosen mode including Slow", async () => {
  const { user, savedSchedule } = renderForm();

  await user.click(screen.getByLabelText("Slow"));
  await user.click(button("Tuesday 13:00, Active"));

  const expected = week("active");
  expected[1][13] = "slow";
  expect(await savedSchedule()).toEqual(expected);
});

test("paints a whole day, one hour of every day and every afternoon", async () => {
  const { user, savedSchedule } = renderForm();

  await user.click(screen.getByLabelText("Downloading"));
  await user.click(button("All Sunday"));
  await user.click(screen.getByLabelText("Seeding"));
  await user.click(button("Every day at 05:00"));
  await user.click(screen.getByLabelText("Off"));
  await user.click(button("Every day after noon"));

  const expected = week("active");
  expected[6].fill("downloading");
  expected.forEach((hours) => {
    hours[5] = "seeding";
    hours.fill("off", 12);
  });
  expect(await savedSchedule()).toEqual(expected);
});

test("paints the hours the pointer is dragged over", async () => {
  const { user, savedSchedule } = renderForm();
  await user.click(screen.getByLabelText("Off"));

  fireEvent.pointerDown(button("Monday 01:00, Active"));
  fireEvent.pointerEnter(button("Monday 02:00, Active"), { buttons: 1 });
  fireEvent.pointerEnter(button("Monday 03:00, Active"), { buttons: 0 });

  const expected = week("active");
  expected[0].fill("off", 1, 3);
  expect(await savedSchedule()).toEqual(expected);
});

test("cancels without saving", async () => {
  const { user, onSave, onCancel } = renderForm();

  await user.click(button("Cancel"));

  expect(onCancel).toHaveBeenCalledOnce();
  expect(onSave).not.toHaveBeenCalled();
});
