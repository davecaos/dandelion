import type { Locator, Page } from "@playwright/test";
import { expect, test } from "@playwright/test";
import { BURST_MS } from "../src/ui/Flowers";
import {
  calls,
  firstRun,
  openApp,
  openFading,
  openInstaller,
  openLink,
  torrent,
  week,
} from "./fakeBackend";

test("shows an empty list after the loading animation", async ({ page }) => {
  await openApp(page);

  await expect(page.getByRole("status", { name: "Loading" })).toBeHidden();
  await expect(page.getByRole("heading", { name: "Dandelion" })).toBeVisible();
  await expect(page.getByText("No torrents yet.")).toBeVisible();
});

test("fades out the dandelion, and then its background to show the app", async ({
  page,
}) => {
  await page.addInitScript(() =>
    document.addEventListener("animationstart", ({ target }) =>
      (target as Element).getAnimations().forEach((fade) => {
        fade.pause();
      }),
    ),
  );
  const finishFade = async () => {
    const fade = page.locator(".animate-fade-out");
    await expect(fade).toHaveCount(1);
    await expect
      .poll(() => fade.evaluate((it) => it.getAnimations()[0].playState))
      .toBe("paused");
    await fade.evaluate((it) => it.getAnimations()[0].finish());
  };
  const loading = page.getByRole("status", { name: "Loading" });
  const title = page.getByRole("heading", { name: "Dandelion" });
  const dialog = page.getByRole("dialog", { name: "Download folder" });

  await openFading(page, { settings: firstRun() });
  await expect(loading.locator(".animate-fade-out svg")).toBeVisible();
  await expect(title).toBeHidden();

  await finishFade();
  await expect(title).toBeVisible();
  await expect(loading).toBeHidden();
  await expect(dialog).toBeHidden();

  await finishFade();
  await expect(dialog).toBeVisible();
  await expect(page.locator(".animate-fade-out")).toHaveCount(0);
});

test("asks for the download folder the first time, with the keyboard too", async ({
  page,
}) => {
  await openApp(page, { settings: firstRun() });
  const dialog = page.getByRole("dialog", { name: "Download folder" });
  const accept = dialog.getByRole("button", { name: "Use this folder" });
  await expect(dialog).toContainText("/Users/ada/Downloads");

  await page.keyboard.press("Escape");
  await page.keyboard.press("Escape");
  await expect(dialog).toBeVisible();
  await accept.focus();
  await page.keyboard.press("Enter");

  await expect(dialog).toBeHidden();
  expect(await calls(page)).toEqual([
    ["set_download_folder", { folder: "/Users/ada/Downloads" }],
  ]);
});

test("does not ask for the download folder again", async ({ page }) => {
  await openApp(page);

  await expect(page.getByText("No torrents yet.")).toBeVisible();
  await expect(page.getByRole("dialog")).toBeHidden();
});

test("downloads to another folder chosen the first time", async ({ page }) => {
  await openApp(page, {
    settings: firstRun(),
    pickedFolder: "/Users/ada/Movies",
  });
  const dialog = page.getByRole("dialog", { name: "Download folder" });

  await dialog.getByRole("button", { name: "Change folder" }).click();
  await expect(dialog).toContainText("/Users/ada/Movies");
  await dialog.getByRole("button", { name: "Use this folder" }).click();

  await expect(dialog).toBeHidden();
  expect(await calls(page)).toEqual([
    [
      "plugin:dialog|open",
      { options: { directory: true, defaultPath: "/Users/ada/Downloads" } },
    ],
    ["set_download_folder", { folder: "/Users/ada/Movies" }],
  ]);
});

test("keeps asking for the download folder if it could not be saved", async ({
  page,
}) => {
  await openApp(page, { settings: firstRun(), pickedFolder: "/Volumes/gone" });
  const dialog = page.getByRole("dialog", { name: "Download folder" });

  await dialog.getByRole("button", { name: "Change folder" }).click();
  await expect(dialog).toContainText("/Volumes/gone");
  await dialog.getByRole("button", { name: "Use this folder" }).click();

  await expect(dialog.getByRole("alert")).toHaveText("the folder is not there");
  await expect(dialog).toBeVisible();
});

test("changes the download folder in the preferences", async ({ page }) => {
  await openApp(page, { pickedFolder: "/Users/ada/Movies" });
  const dialog = page.getByRole("dialog", { name: "Preferences" });

  await page.getByRole("button", { name: "Preferences" }).click();
  await expect(dialog).toContainText("/Users/ada/Downloads");
  await dialog.getByRole("button", { name: "Change folder" }).click();
  await expect(dialog).toContainText("/Users/ada/Movies");
  await dialog.getByRole("button", { name: "Save" }).click();
  await expect(dialog).toBeHidden();

  await page.getByRole("button", { name: "Preferences" }).click();
  await expect(dialog).toContainText("/Users/ada/Movies");
});

test("keeps the download folder when the system dialog is cancelled", async ({
  page,
}) => {
  await openApp(page, { pickedFolder: null });
  const dialog = page.getByRole("dialog", { name: "Preferences" });

  await page.getByRole("button", { name: "Preferences" }).click();
  await dialog.getByRole("button", { name: "Change folder" }).click();

  await expect.poll(() => calls(page)).toHaveLength(1);
  await expect(dialog).toContainText("/Users/ada/Downloads");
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

test("adds a pasted link with the button, which does not open the file dialog", async ({
  page,
}) => {
  await openApp(page, { linkMs: 5000 });
  const input = page.getByRole("textbox", { name: "Magnet or torrent link" });
  const form = page.locator("form");
  const outline = () =>
    form.evaluate((element) => getComputedStyle(element).outlineStyle);
  const inputBorder = () =>
    input.evaluate((element) => getComputedStyle(element).borderColor);
  expect(await outline()).toBe("none");
  const ownBorder = await inputBorder();

  await input.fill(" magnet:?xt=good ");
  expect(await outline()).toBe("solid");
  await expect(form).toHaveCSS("outline-offset", "4px");
  expect(await inputBorder()).toBe(ownBorder);
  const button = form.getByRole("button", { name: "Add link" });
  const preferences = page.getByRole("button", { name: "Preferences" });
  const outer = (await form.boundingBox())!;
  const reach = outer.x + outer.width + 6;
  expect((await preferences.boundingBox())!.x).toBeGreaterThan(reach);
  await button.click();
  await expect(button).toBeDisabled();
  await input.press("Enter");
  await page.clock.fastForward(5000);

  await expect(page.getByRole("listitem")).toHaveText(/good/);
  await expect(input).toHaveValue("");
  expect(await outline()).toBe("none");
  await expect(page.getByRole("button", { name: "Add torrent" })).toBeEnabled();
  expect(await calls(page)).toEqual([
    ["add_link", { link: "magnet:?xt=good" }],
  ]);
});

test("keeps a link that could not be added, to try it again", async ({
  page,
}) => {
  await openApp(page);
  const input = page.getByRole("textbox", { name: "Magnet or torrent link" });

  await input.press("Enter");
  expect(await calls(page)).toEqual([]);
  await input.fill("https://example.com/a.torrent");
  await input.press("Enter");

  await expect(page.getByRole("alert")).toContainText(
    "there is no torrent file at this address",
  );
  await expect(input).toHaveValue("https://example.com/a.torrent");
  await expect(page.getByRole("button", { name: "Add link" })).toBeEnabled();
  expect(await calls(page)).toEqual([
    ["add_link", { link: "https://example.com/a.torrent" }],
  ]);
});

test("shows a link that was clicked in another app, and adds it only when asked", async ({
  page,
}) => {
  await openApp(page, { openedLink: "magnet:?xt=good" });
  const input = page.getByRole("textbox", { name: "Magnet or torrent link" });

  await expect(input).toHaveValue("magnet:?xt=good");
  await expect(input).toBeFocused();
  await page.clock.runFor(3000);
  expect(await calls(page)).toEqual([]);

  await page.keyboard.press("Enter");
  await expect(page.getByRole("listitem")).toHaveText(/good/);
  await expect(input).toHaveValue("");
  await page.clock.runFor(3000);
  await expect(input).toHaveValue("");
  expect(await calls(page)).toEqual([
    ["add_link", { link: "magnet:?xt=good" }],
  ]);
});

test("does not replace a link that is being added with one that was clicked", async ({
  page,
}) => {
  await openApp(page, { linkMs: 5000 });
  const input = page.getByRole("textbox", { name: "Magnet or torrent link" });
  await input.fill("magnet:?xt=good");
  await input.press("Enter");

  await openLink(page, "magnet:?xt=other");
  await page.clock.runFor(2000);
  await expect(input).toHaveValue("magnet:?xt=good");

  await page.clock.runFor(3000);
  await expect(page.getByRole("listitem")).toHaveText(/good/);
  await expect(input).toHaveValue("magnet:?xt=other");
});

test("shows the button to add torrents to the left of the preferences", async ({
  page,
}) => {
  await page.setViewportSize({ width: 600, height: 400 });
  await openApp(page, {
    automation: { afterDownloads: "sleep", secondsLeft: null, failure: null },
  });
  const boxOf = async (name: string) =>
    (await page.getByRole("button", { name }).boundingBox())!;
  const add = await boxOf("Add torrent");
  const preferences = await boxOf("Preferences");
  const input = (await page.getByRole("textbox").boundingBox())!;

  expect(input.width).toBeGreaterThan(200);
  expect(input.x + input.width).toBeLessThan(add.x);
  expect(add.x + add.width).toBeLessThan(preferences.x);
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

for (const [state, totalBytes] of [
  ["searching", null],
  ["asking", 4096],
] as const) {
  test(`does not offer to remove the files of a torrent that is ${state}`, async ({
    page,
  }) => {
    await openApp(page, {
      torrents: [torrent("one", { state, totalBytes, error: "a reason" })],
    });
    const dialog = page.getByRole("dialog", { name: "Remove torrent" });

    await page.getByRole("button", { name: "Remove" }).click();
    await expect(dialog.getByRole("button")).toHaveText(["Cancel", "Remove"]);
    await dialog.getByRole("button", { name: "Remove" }).click();

    await expect(page.getByText("No torrents yet.")).toBeVisible();
    expect(await calls(page)).toEqual([
      ["remove_torrent", { infoHash: "one", deleteFiles: false }],
    ]);
  });
}

const ASKING = torrent("one", {
  state: "asking",
  error: "movie.mkv is already in /Users/ada/Downloads",
});

test("asks at once about the files of an added torrent that are already there", async ({
  page,
}) => {
  await openApp(page, {
    torrents: [torrent("other", { state: "asking", error: "a reason" })],
    picked: ["/tmp/good.torrent"],
    added: ASKING,
  });
  const dialog = page.getByRole("dialog", { name: "Files already there" });

  await page.getByRole("button", { name: "Add torrent" }).click();
  await expect(dialog).toContainText(ASKING.error!);
  await dialog.getByRole("button", { name: "Reuse" }).click();

  await expect(dialog).toBeHidden();
  await expect(page.getByText("Downloading", { exact: true })).toBeVisible();
  expect((await calls(page)).slice(1)).toEqual([
    ["add_torrent", { path: "/tmp/good.torrent" }],
    ["reuse_files", { infoHash: "one" }],
  ]);
});

test("asks at once about the files of an added link that are already there", async ({
  page,
}) => {
  await openApp(page, { added: ASKING });
  const input = page.getByRole("textbox", { name: "Magnet or torrent link" });

  await input.fill("https://example.com/good.torrent");
  await input.press("Enter");

  const dialog = page.getByRole("dialog", { name: "Files already there" });
  await expect(dialog).toContainText(ASKING.error!);
});

test("does not change the torrent it asks about when another one is added", async ({
  page,
}) => {
  await openApp(page, {
    torrents: [ASKING],
    linkMs: 5000,
    added: torrent("two", { state: "asking", error: "another reason" }),
  });
  const input = page.getByRole("textbox", { name: "Magnet or torrent link" });
  const dialog = page.getByRole("dialog", { name: "Files already there" });
  await input.fill("https://example.com/good.torrent");
  await input.press("Enter");

  await page.getByText("Waiting for your answer").click();
  await page.clock.runFor(5000);
  await expect(page.locator("li")).toHaveCount(2);
  await expect(dialog).toContainText(ASKING.error!);
  await dialog.getByRole("button", { name: "Reuse" }).click();

  await expect.poll(() => calls(page)).toHaveLength(2);
  expect((await calls(page))[1]).toEqual(["reuse_files", { infoHash: "one" }]);
});

for (const answer of ["Reuse", "Change folder", "Remove torrent"]) {
  test(`keeps the failure of another torrent after choosing "${answer}"`, async ({
    page,
  }) => {
    await openApp(page, {
      picked: ["/tmp/bad.torrent", "/tmp/good.torrent"],
      pickedFolder: "/Users/ada/New",
      added: ASKING,
    });
    const dialog = page.getByRole("dialog", { name: "Files already there" });

    await page.getByRole("button", { name: "Add torrent" }).click();
    await dialog.getByRole("button", { name: answer }).click();

    await expect(dialog).toBeHidden();
    await expect(page.getByText("Waiting for your answer")).toBeHidden();
    await expect(page.getByRole("alert")).toContainText(
      "bad.torrent: not a torrent file",
    );
  });
}

test("clears the failure of an answer when asked again", async ({ page }) => {
  await openApp(page, { torrents: [ASKING], pickedFolder: "/Volumes/gone" });
  const dialog = page.getByRole("dialog", { name: "Files already there" });

  await page.getByText("Waiting for your answer").click();
  await dialog.getByRole("button", { name: "Change folder" }).click();
  await expect(page.getByRole("alert")).toContainText(
    "the folder is not there",
  );

  await page.getByText("Waiting for your answer").click();
  await dialog.getByRole("button", { name: "Reuse" }).click();

  await expect(dialog).toBeHidden();
  await expect(page.getByText("Waiting for your answer")).toBeHidden();
  await expect(page.getByRole("alert")).toBeHidden();
});

test("removes a torrent instead of using the files that are there", async ({
  page,
}) => {
  await openApp(page, { torrents: [ASKING] });
  const dialog = page.getByRole("dialog", { name: "Files already there" });

  await page.getByText("Waiting for your answer").click();
  await dialog.getByRole("button", { name: "Remove torrent" }).click();

  await expect(page.getByText("No torrents yet.")).toBeVisible();
  expect(await calls(page)).toEqual([
    ["remove_torrent", { infoHash: "one", deleteFiles: false }],
  ]);
});

test("asks about the files that are already there only when asked, and can wait", async ({
  page,
}) => {
  await openApp(page, { torrents: [ASKING] });
  const row = page.getByRole("button", { name: "one", exact: false }).first();
  const dialog = page.getByRole("dialog", { name: "Files already there" });

  await page.clock.runFor(3000);
  await expect(row).toContainText("Waiting for your answer");
  await expect(dialog).toBeHidden();
  await row.click();
  await expect(dialog).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(dialog).toBeHidden();
  await row.click();
  await dialog.getByRole("button", { name: "Decide later" }).click();

  await page.clock.runFor(3000);
  await expect(dialog).toBeHidden();
  await expect(row).toContainText("Waiting for your answer");
  expect(await calls(page)).toEqual([]);
});

test("asks again if the files are also in the other folder", async ({
  page,
}) => {
  await openApp(page, {
    torrents: [ASKING],
    pickedFolder: "/Users/ada/Movies",
  });
  const dialog = page.getByRole("dialog", { name: "Files already there" });

  await page.getByText("Waiting for your answer").click();
  await dialog.getByRole("button", { name: "Change folder" }).click();

  await expect(dialog).toContainText("already in /Users/ada/Movies");
  expect((await calls(page)).slice(1)).toEqual([
    ["change_folder", { infoHash: "one", folder: "/Users/ada/Movies" }],
  ]);
});

test("downloads to another folder instead of using the files that are there", async ({
  page,
}) => {
  await openApp(page, { torrents: [ASKING], pickedFolder: "/Users/ada/New" });
  const dialog = page.getByRole("dialog", { name: "Files already there" });

  await page.getByText("Waiting for your answer").click();
  await dialog.getByRole("button", { name: "Change folder" }).click();

  await expect(dialog).toBeHidden();
  await expect(page.getByText("Downloading", { exact: true })).toBeVisible();
  expect((await calls(page)).slice(1)).toEqual([
    ["change_folder", { infoHash: "one", folder: "/Users/ada/New" }],
  ]);
});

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
  const pause = (await row
    .getByRole("button", { name: "Pause" })
    .boundingBox())!;
  const remove = (await row
    .getByRole("button", { name: "Remove" })
    .boundingBox())!;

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

/** The names of the torrents, from top to bottom. */
function names(page: Page) {
  return page
    .getByRole("listitem")
    .evaluateAll((rows) =>
      rows.map((row) => row.querySelector("[title] [title]")!.textContent),
    );
}

async function middleOf(locator: Locator) {
  const box = (await locator.boundingBox())!;
  return { x: box.x + box.width / 2, y: box.y + box.height / 2 };
}

function manyTorrents(count: number) {
  return Array.from({ length: count }, (_, index) => torrent(`t${index}`));
}

for (const { from, to, index, order } of [
  { from: "t0", to: "t2", index: 2, order: ["t1", "t2", "t0"] },
  { from: "t2", to: "t0", index: 0, order: ["t2", "t0", "t1"] },
]) {
  test(`drags ${from} to the place of ${to} without opening its folder`, async ({
    page,
  }) => {
    await openApp(page, { torrents: manyTorrents(3) });
    const row = (name: string) =>
      page.getByRole("listitem").filter({ hasText: name });
    const start = await middleOf(row(from));
    const end = await middleOf(row(to));

    await page.mouse.move(start.x, start.y);
    await page.mouse.down();
    await page.mouse.move(end.x, end.y, { steps: 5 });
    await expect
      .poll(async () => Math.abs((await middleOf(row(from))).y - end.y))
      .toBeLessThan(1);
    await page.mouse.up();

    await expect.poll(() => names(page)).toEqual(order);
    expect(await calls(page)).toEqual([
      ["move_torrent", { infoHash: from, index }],
    ]);

    await row(from).getByText(from).click();
    expect((await calls(page)).slice(1)).toEqual([
      ["reveal_torrent", { infoHash: from }],
    ]);
  });
}

test("does not pause a torrent that is dragged by its button", async ({
  page,
}) => {
  await openApp(page, { torrents: manyTorrents(2) });
  const pause = page.getByRole("button", { name: "Pause" });
  const start = await middleOf(pause.first());
  const end = await middleOf(pause.last());

  await page.mouse.move(start.x, start.y);
  await page.mouse.down();
  await page.mouse.move(end.x, end.y, { steps: 5 });
  await page.mouse.up();

  await expect.poll(() => names(page)).toEqual(["t1", "t0"]);
  expect(await calls(page)).toEqual([
    ["move_torrent", { infoHash: "t0", index: 1 }],
  ]);
});

test("scrolls the list while a torrent is held at its edge", async ({
  page,
}) => {
  await openApp(page, { torrents: manyTorrents(20) });
  const start = await middleOf(page.getByRole("listitem").first());
  const { height } = page.viewportSize()!;

  await page.mouse.move(start.x, start.y);
  await page.mouse.down();
  await page.mouse.move(start.x, height - 5, { steps: 5 });
  await expect(page.getByText("t19")).toBeInViewport({ timeout: 15_000 });
  await expect
    .poll(() =>
      page
        .getByRole("main")
        .evaluate(
          (main) => main.scrollHeight - main.clientHeight - main.scrollTop,
        ),
    )
    .toBeLessThan(1);
  await page.mouse.up();

  await expect.poll(async () => (await names(page))[19]).toBe("t0");
  expect(await calls(page)).toEqual([
    ["move_torrent", { infoHash: "t0", index: 19 }],
  ]);
});

test("moves a torrent with the keyboard and keeps the focus on it", async ({
  page,
}) => {
  await openApp(page, { torrents: manyTorrents(3) });
  const row = page.getByRole("button", { name: "t0" });
  await row.focus();

  await page.keyboard.press("Alt+ArrowUp");
  await page.keyboard.press("Alt+ArrowDown");
  await expect.poll(() => names(page)).toEqual(["t1", "t0", "t2"]);
  await page.keyboard.press("Alt+ArrowDown");
  await expect.poll(() => names(page)).toEqual(["t1", "t2", "t0"]);

  await expect(row).toBeFocused();
  expect(await calls(page)).toEqual([
    ["move_torrent", { infoHash: "t0", index: 1 }],
    ["move_torrent", { infoHash: "t0", index: 2 }],
  ]);
});

test("lights up a row like its buttons, also while the pointer is on them", async ({
  page,
}) => {
  await openApp(page, { torrents: [torrent("one")] });
  const background = (locator: Locator) =>
    locator.evaluate((element) => getComputedStyle(element).backgroundColor);
  const row = page.getByRole("button", { name: "one" });
  const pause = page.getByRole("button", { name: "Pause", exact: true });
  const before = await background(row);

  await pause.hover();
  const lit = await background(pause);
  expect(await background(row)).toBe(lit);
  await row.getByText("one").hover();
  expect(await background(row)).toBe(lit);
  expect(lit).not.toBe(before);
});

test("changes the settings of a torrent", async ({ page }) => {
  await openApp(page, {
    torrents: [torrent("show", { kind: "folder" })],
    options: {
      settings: { downloadLimit: null, uploadLimit: null, onlyFiles: null },
      folder: "/Users/ada/Downloads",
      files: [
        { id: 0, path: "show/1.mkv", bytes: 1024, downloadedBytes: 1024 },
        { id: 1, path: "show/2.mkv", bytes: 2048, downloadedBytes: 512 },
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

test("moves a torrent to another folder, and shows it until it is there", async ({
  page,
}) => {
  await openApp(page, {
    torrents: [torrent("show", { kind: "folder", state: "seeding" })],
    pickedFolder: "/Users/ada/Movies",
    moveMs: 5000,
  });
  const settings = page.getByRole("button", { name: "Settings" });
  const dialog = page.getByRole("dialog", { name: "Settings" });

  await settings.click();
  await expect(dialog.getByText("/Users/ada/Downloads")).toBeVisible();
  await dialog.getByRole("button", { name: "Change folder" }).click();
  await expect(dialog.getByText("/Users/ada/Movies")).toBeVisible();
  await dialog.getByRole("button", { name: "Save" }).click();
  await expect(dialog).toBeHidden();

  await page.clock.fastForward(1000);
  await expect(page.getByRole("listitem")).toContainText("Moving files");
  await expect(settings).toBeHidden();
  await page.clock.fastForward(4000);
  await expect(page.getByRole("listitem")).toContainText("Seeding");

  const moves = (await calls(page)).filter(([name]) => name === "move_files");
  expect(moves).toEqual([
    ["move_files", { infoHash: "show", folder: "/Users/ada/Movies" }],
  ]);
});

test("shows why the files of a torrent could not be moved", async ({
  page,
}) => {
  await openApp(page, {
    torrents: [torrent("show", { kind: "folder" })],
    pickedFolder: "/Volumes/gone",
  });
  const dialog = page.getByRole("dialog", { name: "Settings" });

  await page.getByRole("button", { name: "Settings" }).click();
  await dialog.getByRole("button", { name: "Change folder" }).click();
  await dialog.getByRole("button", { name: "Save" }).click();

  await expect(page.getByRole("alert")).toContainText(
    "the folder is not there",
  );
  await expect(page.getByRole("listitem")).toContainText("Downloading");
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
  await dialog
    .getByRole("switch", { name: "Follow a weekly schedule" })
    .click();
  await dialog.getByText("Off", { exact: true }).click();
  await hour("Monday 01:00").hover();
  await page.mouse.down();
  await hour("Monday 02:00").hover();
  await hour("Tuesday 02:00").hover();
  await page.mouse.up();
  await hour("Tuesday 03:00").hover();
  await dialog.getByRole("button", { name: "Save" }).click();

  await expect(dialog).toBeHidden();
  await expect(page.getByRole("banner")).toContainText(
    "Put the computer to sleep",
  );
  const schedule = week("active");
  schedule[0].fill("off", 1, 3);
  schedule[1][2] = "off";
  expect(await calls(page)).toEqual([
    [
      "update_app_settings",
      {
        settings: {
          afterDownloads: "sleep",
          scheduleEnabled: true,
          schedule,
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
        },
      },
    ],
  ]);
});

test("filters torrents by status and search query, and pauses or resumes all", async ({
  page,
}) => {
  await openApp(page, {
    torrents: [
      torrent("ubuntu.iso", {
        state: "downloading",
        downloadSpeed: 4 * 1024 * 1024,
        uploadSpeed: 512 * 1024,
      }),
      torrent("big-buck-bunny.mp4", {
        state: "seeding",
        progressBytes: 4096,
        uploadedBytes: 8192,
        ratio: 2.0,
        uploadSpeed: 256 * 1024,
      }),
      torrent("broken.zip", { state: "error", error: "disk full" }),
    ],
  });

  await expect(page.getByRole("contentinfo")).toContainText("4.0 MiB/s");
  await expect(page.getByRole("contentinfo")).toContainText("768.0 KiB/s");

  await page.getByRole("tab", { name: /Seeding/ }).click();
  await expect(page.getByRole("listitem")).toHaveCount(1);
  await expect(page.getByRole("listitem")).toContainText("big-buck-bunny.mp4");

  await page.getByRole("tab", { name: /All/ }).click();
  await page
    .getByRole("searchbox", { name: "Filter torrents by name" })
    .fill("ubuntu");
  await expect(page.getByRole("listitem")).toHaveCount(1);
  await page.getByRole("button", { name: "Clear filter" }).click();
  await expect(page.getByRole("listitem")).toHaveCount(3);

  await page.getByRole("button", { name: "Pause all" }).click();
  await expect(page.getByRole("button", { name: "Resume all" })).toBeEnabled();
  await page.getByRole("button", { name: "Resume all" }).click();

  expect(await calls(page)).toEqual([
    ["pause_all", {}],
    ["resume_all", {}],
  ]);
});

test("inspects torrent details, tabs, and triggers force recheck", async ({
  page,
}) => {
  await openApp(page, {
    torrents: [
      torrent("archlinux.iso", {
        state: "seeding",
        progressBytes: 4096,
        uploadedBytes: 6144,
        ratio: 1.5,
      }),
    ],
  });

  await page.getByRole("button", { name: "Details" }).click();
  const dialog = page.getByRole("dialog", { name: "Torrent details" });
  await expect(dialog).toContainText("Ratio 1.50");

  await dialog.getByRole("tab", { name: /Files/ }).click();
  await expect(dialog).toContainText("movie.mkv");

  await dialog.getByRole("tab", { name: /Peers & Trackers/ }).click();
  await expect(dialog).toContainText("tracker.opentrackr.org");
  await expect(dialog).toContainText("qBittorrent 5.0");

  await dialog.getByRole("button", { name: "Force recheck" }).click();
  await expect(dialog).toBeHidden();
  await expect(page.getByText("Checking files")).toBeVisible();
  expect(await calls(page)).toContainEqual([
    "recheck_torrent",
    { infoHash: "archlinux.iso" },
  ]);
});

test("opens preferences with keyboard shortcut", async ({ page }) => {
  await openApp(page);
  await page.keyboard.press("Meta+,");
  await expect(
    page.getByRole("dialog", { name: "Preferences (For every torrent)" }),
  ).toBeVisible();
});

test("turns opening at login on and off in the preferences", async ({
  page,
}) => {
  await openApp(page);
  const dialog = page.getByRole("dialog", { name: "Preferences" });
  const toggle = dialog.getByRole("switch", { name: "Open at login" });

  await page.getByRole("button", { name: "Preferences" }).click();
  await expect(toggle).not.toBeChecked();
  await toggle.click();
  await dialog.getByRole("button", { name: "Save" }).click();
  await expect(dialog).toBeHidden();

  await page.getByRole("button", { name: "Preferences" }).click();
  await expect(toggle).toBeChecked();
  await toggle.click();
  await dialog.getByRole("button", { name: "Save" }).click();
  await expect(dialog).toBeHidden();

  await page.getByRole("button", { name: "Preferences" }).click();
  await expect(toggle).not.toBeChecked();
  expect(await calls(page)).toEqual([
    ["update_app_settings", expect.anything()],
    ["set_open_at_login", { enabled: true }],
    ["update_app_settings", expect.anything()],
    ["set_open_at_login", { enabled: false }],
  ]);
});

test("saves the other preferences when the system does not let it open at login", async ({
  page,
}) => {
  await openApp(page, { loginError: "turned off in the system" });
  const dialog = page.getByRole("dialog", { name: "Preferences" });
  const toggle = dialog.getByRole("switch", { name: "Open at login" });
  const action = dialog.getByLabel("When downloads finish");

  await page.getByRole("button", { name: "Preferences" }).click();
  await action.selectOption("quit");
  await toggle.click();
  await dialog.getByRole("button", { name: "Save" }).click();
  await expect(page.getByRole("alert")).toContainText(
    "turned off in the system",
  );

  await page.getByRole("button", { name: "Preferences" }).click();
  await expect(action).toHaveValue("quit");
  await expect(toggle).not.toBeChecked();
});

test("changes the other preferences when the system does not tell whether it opens at login", async ({
  page,
}) => {
  await openApp(page, { loginReadError: "access denied" });
  const dialog = page.getByRole("dialog", { name: "Preferences" });
  const action = dialog.getByLabel("When downloads finish");

  await page.getByRole("button", { name: "Preferences" }).click();
  await expect(page.getByRole("alert")).toContainText("access denied");
  await expect(
    dialog.getByRole("switch", { name: "Open at login" }),
  ).toBeHidden();
  await action.selectOption("quit");
  await dialog.getByRole("button", { name: "Save" }).click();
  await expect(dialog).toBeHidden();

  expect(await calls(page)).toEqual([
    [
      "update_app_settings",
      { settings: expect.objectContaining({ afterDownloads: "quit" }) },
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
  expect(await calls(page)).toEqual([]);
});

test("reports preferences that could not be saved", async ({ page }) => {
  await openApp(page);
  const dialog = page.getByRole("dialog", { name: "Preferences" });

  await page.getByRole("button", { name: "Preferences" }).click();
  await dialog.getByLabel("When downloads finish").selectOption("shutDown");
  await dialog.getByRole("button", { name: "Save" }).click();

  await expect(page.getByRole("alert")).toContainText(
    "not allowed to shut down",
  );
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
    const torrents = Array.from({ length: 30 }, (_, i) =>
      torrent(`torrent-${i}`),
    );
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

test("loses its seeds as the icon is dragged, and gets them back if it is not installed", async ({
  page,
}) => {
  await openInstaller(page, {
    installer: { replaces: true },
    installError: "not allowed to write in Applications",
  });
  const icon = page.getByRole("button", { name: "Install Dandelion" });
  const flower = async () =>
    (await icon.locator("svg").innerHTML())
      .match(/-?[\d.]+(e-?\d+)?/g)!
      .map(Number);
  // lottie skips changes that are too small to see, so the last decimals depend on the way there.
  const looksLike = async (other: number[]) =>
    (await flower()).every(
      (number, index) => Math.abs(number - other[index]) < 0.01,
    );
  await expect(page.getByRole("status")).toContainText("closes and replaces");
  await expect(page.locator('img[src^="blob:"]')).toHaveJSProperty(
    "naturalWidth",
    1,
  );
  const { x, y } = await center(icon);
  const whole = await flower();
  const background = await seeds(page);

  await page.mouse.move(x, y);
  await page.mouse.down();
  await page.mouse.move(x + 100, y);
  await expect.poll(() => center(icon)).toEqual({ x: x + 100, y });
  await expect.poll(() => looksLike(whole)).toBe(false);
  const quarter = await flower();
  await page.mouse.move(x + 200, y + 30);
  await expect.poll(() => looksLike(quarter)).toBe(false);
  expect(await looksLike(whole)).toBe(false);

  await page.mouse.move(x + 100, y);
  await expect.poll(() => looksLike(quarter)).toBe(true);

  await page.mouse.up();
  await expect.poll(() => looksLike(whole)).toBe(true);
  expect(await calls(page)).toEqual([]);
  expect(await seeds(page)).toEqual(background);

  await expect(icon).toBeEnabled();
  expect(await center(icon)).toEqual({ x, y });
  await page.mouse.move(x, y);
  await page.mouse.down();
  await page.mouse.move(x + 380, y + 20);
  await page.mouse.up();
  await expect(page.getByRole("status")).toContainText("not allowed to write");
  expect(await calls(page)).toEqual([["install", {}]]);
  await expect.poll(() => seeds(page)).not.toEqual(background);
  await expect.poll(() => looksLike(whole)).toBe(true);
  expect(await seeds(page)).toEqual(background);
  await expect(icon).toBeEnabled();
});

test("bursts the flowers of the background as soon as the icon is dropped", async ({
  page,
}) => {
  await openInstaller(page, {
    installer: { replaces: true },
    installMs: BURST_MS + 1000,
  });
  const { x, y } = await center(
    page.getByRole("button", { name: "Install Dandelion" }),
  );
  const folder = await center(page.getByText("Applications", { exact: true }));
  const whole = await seeds(page);

  await page.mouse.move(x, y);
  await page.mouse.down();
  await page.mouse.move(folder.x, folder.y);
  expect(await seeds(page)).toEqual(whole);
  await page.mouse.up();

  await expect.poll(() => visibleSeeds(page), { intervals: [100] }).toBe(0);
  expect(await calls(page)).toEqual([["install", {}]]);
  await expect
    .poll(() => calls(page))
    .toEqual([
      ["install", {}],
      ["open_installed", {}],
    ]);
});

test("installs even if the window draws nothing after the icon is grabbed", async ({
  page,
}) => {
  await openInstaller(page, { installer: { replaces: false } });
  const icon = page.getByRole("button", { name: "Install Dandelion" });
  const { x, y } = await center(icon);

  await page.mouse.move(x, y);
  await page.mouse.down();
  await icon.evaluate(
    (button, folder) => {
      window.requestAnimationFrame = () => 0;
      for (const type of ["pointermove", "pointerup"]) {
        button.dispatchEvent(
          new PointerEvent(type, { bubbles: true, ...folder }),
        );
      }
    },
    { clientX: x + 400, clientY: y },
  );

  await expect
    .poll(() => calls(page))
    .toEqual([
      ["install", {}],
      ["open_installed", {}],
    ]);
});

test("does not install with a secondary click", async ({ page }) => {
  await openInstaller(page, { installer: { replaces: false } });
  const icon = page.getByRole("button", { name: "Install Dandelion" });
  const { x, y } = await center(icon);

  const drag = async (button: "left" | "right") => {
    await page.mouse.move(x, y);
    await page.mouse.down({ button });
    await page.mouse.move(x + 400, y);
    await page.mouse.up({ button });
  };

  await drag("right");
  await page.keyboard.down("Control");
  await drag("left");

  await expect(icon).toBeEnabled();
  expect(await center(icon)).toEqual({ x, y });
  expect(await calls(page)).toEqual([]);
});

test("does not let go of the icon while it is installing", async ({ page }) => {
  await openInstaller(page, {
    installer: { replaces: false },
    installMs: BURST_MS,
  });
  const icon = page.getByRole("button", { name: "Install Dandelion" });
  const { x, y } = await center(icon);
  await page.mouse.move(x, y);
  await page.mouse.down();
  await page.mouse.move(x + 400, y);
  await page.mouse.up();

  await page.mouse.down();
  await page.mouse.move(x, y);
  await page.mouse.up();

  await expect(icon).toBeDisabled();
  expect(await center(icon)).toEqual({ x: x + 400, y });
  await expect
    .poll(() => calls(page))
    .toEqual([
      ["install", {}],
      ["open_installed", {}],
    ]);
});

test("installs with the keyboard, and opens the app once the seeds are gone", async ({
  page,
}) => {
  await openInstaller(page, { installer: { replaces: false } });
  const start = Date.now();

  await page.getByRole("button", { name: "Install Dandelion" }).press("Enter");

  await expect.poll(() => calls(page)).toEqual([["install", {}]]);
  expect(await visibleSeeds(page)).toBeGreaterThan(0);
  await expect.poll(() => calls(page)).toContainEqual(["open_installed", {}]);
  expect(Date.now() - start).toBeGreaterThanOrEqual(BURST_MS);
  await expect.poll(() => visibleSeeds(page)).toBe(0);
});

test("puts the icon back and says why if the installed app does not open", async ({
  page,
}) => {
  await openInstaller(page, {
    installer: { replaces: true },
    openError: "Quit the Dandelion that is open and try again",
  });
  const icon = page.getByRole("button", { name: "Install Dandelion" });
  const home = await center(icon);

  await icon.press("Enter");

  await expect(page.getByRole("status")).toContainText("try again");
  await expect(icon).toBeEnabled();
  expect(await center(icon)).toEqual(home);
});

async function center(icon: Locator) {
  const box = (await icon.boundingBox())!;
  return { x: box.x + box.width / 2, y: box.y + box.height / 2 };
}

/** Where each seed of the background is, and how opaque. */
function seeds(page: Page) {
  return page.locator("main > svg path").evaluateAll((paths) =>
    paths.map((path) => {
      const { transform, opacity } = getComputedStyle(path);
      return { transform, opacity };
    }),
  );
}

async function visibleSeeds(page: Page) {
  return (await seeds(page)).filter(({ opacity }) => opacity !== "0").length;
}
