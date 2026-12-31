import { expect, test } from "@playwright/test";
import { calls, openApp, torrent, week } from "./fakeBackend";

test("shows an empty list after the loading animation", async ({ page }) => {
  await openApp(page);

  await expect(page.getByRole("status", { name: "Loading" })).toBeHidden();
  await expect(page.getByRole("heading", { name: "Dandelion" })).toBeVisible();
  await expect(page.getByText("No torrents yet.")).toBeVisible();
});

test("adds the chosen torrents and reports the ones that fail", async ({
  page,
}) => {
  await openApp(page, { picked: ["/tmp/good.torrent", "/tmp/bad.torrent"] });

  await page.getByRole("button", { name: "Add torrent" }).click();

  await expect(page.getByRole("listitem")).toHaveText(/good/);
  const alert = page.getByRole("alert");
  await expect(alert).toContainText("bad.torrent: not a torrent file");
  await alert.getByRole("button", { name: "Dismiss" }).click();
  await expect(alert).toBeHidden();
});

test("pauses and resumes a torrent without opening its folder", async ({
  page,
}) => {
  await openApp(page, { torrents: [torrent("one"), torrent("two")] });
  const row = page.getByRole("listitem").filter({ hasText: "two" });

  await row.getByRole("button", { name: "Pause" }).click();
  await expect(row).toContainText("Paused");
  await row.getByRole("button", { name: "Resume" }).click();
  await expect(row).toContainText("Downloading");

  expect(await calls(page)).toEqual([
    ["pause_torrent", { infoHash: "two" }],
    ["resume_torrent", { infoHash: "two" }],
  ]);
});

for (const { choice, deleteFiles } of [
  { choice: "Only the torrent", deleteFiles: false },
  { choice: "Torrent and files", deleteFiles: true },
]) {
  test(`removes a torrent after choosing "${choice}"`, async ({ page }) => {
    await openApp(page, { torrents: [torrent("one"), torrent("two")] });
    const row = page.getByRole("listitem").filter({ hasText: "two" });
    const dialog = page.getByRole("dialog", { name: "Remove torrent" });

    await row.getByRole("button", { name: "Remove" }).click();
    await expect(dialog).toContainText("two");
    await dialog.getByRole("button", { name: choice }).click();

    await expect(dialog).toBeHidden();
    await expect(page.getByRole("listitem")).toHaveText(/one/);
    expect(await calls(page)).toEqual([
      ["remove_torrent", { infoHash: "two", deleteFiles }],
    ]);
  });
}

test("keeps the torrent when removing it is cancelled", async ({ page }) => {
  await openApp(page, { torrents: [torrent("one")] });
  const remove = page.getByRole("button", { name: "Remove" });
  const dialog = page.getByRole("dialog", { name: "Remove torrent" });

  await remove.click();
  await expect(dialog.getByRole("button", { name: "Cancel" })).toBeFocused();
  await dialog.getByRole("button", { name: "Cancel" }).click();
  await expect(dialog).toBeHidden();

  await remove.click();
  await page.keyboard.press("Escape");
  await expect(dialog).toBeHidden();

  await expect(page.getByRole("listitem")).toHaveText(/one/);
  expect(await calls(page)).toEqual([]);
});

test("opens the folder from anywhere in the row, even between its buttons", async ({
  page,
}) => {
  await openApp(page, { torrents: [torrent("one")] });
  const row = page.getByRole("listitem");
  const pause = (await row.getByRole("button", { name: "Pause" }).boundingBox())!;
  const remove = (await row.getByRole("button", { name: "Remove" }).boundingBox())!;

  await row.getByText("one").click();
  await page.mouse.click(
    (pause.x + pause.width + remove.x) / 2,
    pause.y + pause.height / 2,
  );

  expect(await calls(page)).toEqual([
    ["reveal_torrent", { infoHash: "one" }],
    ["reveal_torrent", { infoHash: "one" }],
  ]);
});

test("changes the settings of a torrent", async ({ page }) => {
  await openApp(page, {
    torrents: [torrent("show", { kind: "folder" })],
    options: {
      settings: { downloadLimit: null, uploadLimit: null, onlyFiles: null },
      files: [
        { id: 0, path: "show/1.mkv", bytes: 1024 },
        { id: 1, path: "show/2.mkv", bytes: 2048 },
      ],
    },
  });
  const settings = page.getByRole("button", { name: "Settings" });
  const dialog = page.getByRole("dialog", { name: "Settings" });

  await settings.click();
  await page.keyboard.press("Escape");
  await expect(dialog).toBeHidden();

  await settings.click();
  await dialog.getByLabel("Download limit").fill("64");
  await dialog.getByRole("checkbox", { name: "show/1.mkv" }).uncheck();
  await dialog.getByRole("button", { name: "Save" }).click();
  await expect(dialog).toBeHidden();

  expect(await calls(page)).toEqual([
    ["torrent_options", { infoHash: "show" }],
    ["torrent_options", { infoHash: "show" }],
    [
      "update_torrent_settings",
      {
        infoHash: "show",
        settings: { downloadLimit: 65536, uploadLimit: null, onlyFiles: [1] },
      },
    ],
  ]);
});

test("changes the preferences by dragging over the schedule", async ({
  page,
}) => {
  await page.setViewportSize({ width: 600, height: 400 });
  await openApp(page);
  const dialog = page.getByRole("dialog", {
    name: "Preferences (For every torrent)",
  });
  const hour = (name: string) => dialog.getByRole("button", { name });

  await page.getByRole("button", { name: "Preferences" }).click();
  await dialog.getByLabel("When downloads finish").selectOption("sleep");
  await dialog.getByRole("switch", { name: "Follow a weekly schedule" }).click();
  await dialog.getByText("Off", { exact: true }).click();
  await hour("Monday 01:00").hover();
  await page.mouse.down();
  await hour("Monday 02:00").hover();
  await hour("Tuesday 02:00").hover();
  await page.mouse.up();
  await hour("Tuesday 03:00").hover();
  await dialog.getByRole("button", { name: "Save" }).click();

  await expect(dialog).toBeHidden();
  await expect(page.getByRole("banner")).toContainText("Put the computer to sleep");
  const schedule = week("active");
  schedule[0].fill("off", 1, 3);
  schedule[1][2] = "off";
  expect(await calls(page)).toEqual([
    ["app_settings", {}],
    [
      "update_app_settings",
      { settings: { afterDownloads: "sleep", scheduleEnabled: true, schedule } },
    ],
  ]);
});

test("shows the text of the state the switch is in", async ({ page }) => {
  await openApp(page);
  await page.getByRole("button", { name: "Preferences" }).click();
  const toggle = page.getByRole("switch", { name: "Follow a weekly schedule" });
  const on = toggle.getByText("Enabled");
  const off = toggle.getByText("Disabled");

  await expect(off).toHaveCSS("opacity", "1");
  await expect(on).toHaveCSS("opacity", "0");
  await toggle.click();
  await expect(on).toHaveCSS("opacity", "1");
  await expect(off).toHaveCSS("opacity", "0");
});

test("closes the preferences with Escape without saving them", async ({
  page,
}) => {
  await openApp(page);
  const dialog = page.getByRole("dialog", { name: "Preferences" });
  const action = dialog.getByLabel("When downloads finish");

  await page.getByRole("button", { name: "Preferences" }).click();
  await action.selectOption("quit");
  await page.keyboard.press("Escape");
  await expect(dialog).toBeHidden();

  await page.getByRole("button", { name: "Preferences" }).click();
  await expect(action).toHaveValue("nothing");
  expect(await calls(page)).toEqual([
    ["app_settings", {}],
    ["app_settings", {}],
  ]);
});

test("reports preferences that could not be saved", async ({ page }) => {
  await openApp(page);
  const dialog = page.getByRole("dialog", { name: "Preferences" });

  await page.getByRole("button", { name: "Preferences" }).click();
  await dialog.getByLabel("When downloads finish").selectOption("shutDown");
  await dialog.getByRole("button", { name: "Save" }).click();

  await expect(page.getByRole("alert")).toContainText("not allowed to shut down");
  await expect(page.getByRole("banner")).not.toContainText(
    "When downloads finish",
  );
});

test("cancels the countdown with a click and not with the keyboard", async ({
  page,
}) => {
  await openApp(page, {
    automation: { afterDownloads: "shutDown", secondsLeft: 42, failure: null },
  });
  const dialog = page.getByRole("dialog", { name: "Downloads finished" });
  const cancel = dialog.getByRole("button", { name: "Cancel" });
  await expect(dialog).toContainText("Shut down the computer in 42 s");

  for (const key of ["Escape", "Escape", "Space", "Enter"]) {
    await cancel.focus();
    await page.keyboard.press(key);
  }
  await dialog.getByText("There is nothing left to download").click();
  await page.keyboard.press("Escape");
  await page.keyboard.press("Escape");
  await expect(dialog).toBeVisible();
  expect(await calls(page)).toEqual([]);

  await cancel.click();
  await expect(dialog).toBeHidden();
  expect(await calls(page)).toEqual([["cancel_after_downloads", {}]]);
});

test("shows a failure in the background until it is dismissed", async ({
  page,
}) => {
  await openApp(page, {
    automation: {
      afterDownloads: "shutDown",
      secondsLeft: null,
      failure: "not allowed",
    },
  });
  const alert = page.getByRole("alert");

  await expect(alert).toContainText("not allowed");
  await alert.getByRole("button", { name: "Dismiss" }).click();
  await page.clock.fastForward(2000);

  await expect(alert).toBeHidden();
});

for (const viewport of [
  { width: 600, height: 400 },
  { width: 1920, height: 1080 },
]) {
  test(`scrolls the list under a fixed header at ${viewport.width}x${viewport.height}`, async ({
    page,
  }) => {
    await page.setViewportSize(viewport);
    const torrents = Array.from({ length: 30 }, (_, i) => torrent(`torrent-${i}`));
    await openApp(page, { torrents });
    const rows = page.getByRole("listitem");
    await expect(rows.last()).not.toBeInViewport();

    await page.mouse.move(viewport.width / 2, viewport.height / 2);
    await page.mouse.wheel(0, 10_000);

    await expect(rows.last()).toBeInViewport({ ratio: 1 });
    await expect(page.getByRole("banner")).toBeInViewport({ ratio: 1 });
    expect(await page.evaluate(() => window.scrollY)).toBe(0);
    expect((await rows.last().boundingBox())!.width).toBeGreaterThan(
      viewport.width - 100,
    );
  });
}
