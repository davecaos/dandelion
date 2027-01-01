import { useEffect, useState } from "react";
import {
  FileArrowDownIcon,
  GearSixIcon,
  WarningCircleIcon,
  XIcon,
} from "@phosphor-icons/react";
import { downloadDir } from "@tauri-apps/api/path";
import { open } from "@tauri-apps/plugin-dialog";
import {
  addLink,
  addTorrent,
  appSettings,
  automationStatus,
  cancelAfterDownloads,
  changeFolder,
  listTorrents,
  moveFiles,
  moveTorrent,
  openAtLogin,
  pauseTorrent,
  removeTorrent,
  resumeTorrent,
  reuseFiles,
  revealTorrent,
  setDownloadFolder,
  setOpenAtLogin,
  takeLink,
  torrentOptions,
  updateAppSettings,
  updateTorrentSettings,
} from "./api";
import type {
  AppSettings,
  AutomationStatus,
  Torrent,
  TorrentOptions,
} from "./api";
import Button from "./components/Button";
import Dialog from "./components/Dialog";
import Header from "./components/Header";
import IconButton from "./components/IconButton";
import { AFTER_DOWNLOADS_LABELS } from "./ui/afterDownloads";
import AddForm from "./ui/AddForm";
import Countdown from "./ui/Countdown";
import ExistingFilesForm from "./ui/ExistingFilesForm";
import FolderForm from "./ui/FolderForm";
import PreferencesForm from "./ui/PreferencesForm";
import RemoveForm from "./ui/RemoveForm";
import SettingsForm from "./ui/SettingsForm";
import Splash from "./ui/Splash";
import TorrentList from "./ui/TorrentList";
import dandelionIcon from "./assets/dandelion.svg";
import "./App.css";

const REFRESH_INTERVAL_MS = 1000;
/** When the dandelion has lost its seeds. The animation ends while it fades out. */
const SPLASH_MIN_MS = 2500;

function fileName(path: string) {
  return path.split(/[\\/]/).pop();
}

function App() {
  const [torrents, setTorrents] = useState<Torrent[]>([]);
  const [automation, setAutomation] = useState<AutomationStatus | null>(null);
  const [error, setError] = useState<string | null>(null);
  /** The dandelion fades out first, and then its background, which shows the app. */
  const [splash, setSplash] = useState<
    "playing" | "fading" | "background" | "gone"
  >("playing");
  const [editing, setEditing] = useState<{
    torrent: Torrent;
    options: TorrentOptions;
  } | null>(null);
  const [preferences, setPreferences] = useState<{
    settings: AppSettings;
    /** `null` if it cannot be changed from here. */
    opensAtLogin: boolean | null;
  } | null>(null);
  /** The folder to suggest, until the user chooses where to download. */
  const [suggestedFolder, setSuggestedFolder] = useState<string | null>(null);
  const [openedLink, setOpenedLink] = useState<string | null>(null);
  const [removing, setRemoving] = useState<Torrent | null>(null);
  /** The torrent whose files were already there, while the user is asked about it. */
  const [asking, setAsking] = useState<Torrent | null>(null);

  async function refresh() {
    try {
      const link = await takeLink();
      if (link !== null) {
        setOpenedLink(link);
      }
      const [list, status] = await Promise.all([
        listTorrents(),
        automationStatus(),
      ]);
      setTorrents(list);
      setAutomation(status);
      if (status.failure !== null) {
        setError(status.failure);
      }
    } catch (cause) {
      setError(String(cause));
    }
  }

  async function suggestFolder() {
    try {
      const { downloadFolder } = await appSettings();
      if (downloadFolder === null) {
        setSuggestedFolder(await downloadDir());
      }
    } catch (cause) {
      setError(String(cause));
    }
  }

  useEffect(() => {
    const splashTime = new Promise((resolve) =>
      setTimeout(resolve, SPLASH_MIN_MS),
    );
    Promise.all([refresh(), suggestFolder(), splashTime]).then(() =>
      setSplash("fading"),
    );
    const timer = setInterval(refresh, REFRESH_INTERVAL_MS);
    return () => clearInterval(timer);
  }, []);

  async function chooseTorrents() {
    const paths = await open({
      multiple: true,
      filters: [{ name: "Torrent", extensions: ["torrent"] }],
    });
    if (paths === null) {
      return;
    }
    const results = await Promise.allSettled(paths.map(addTorrent));
    const failures = results.flatMap((result, index) =>
      result.status === "rejected"
        ? [`${fileName(paths[index])}: ${result.reason}`]
        : [],
    );
    if (failures.length > 0) {
      setError(failures.join("\n"));
    }
  }

  /** Tells whether the action worked. Keeps the error that is shown, unless it fails too. */
  async function attempt(action: () => Promise<void>) {
    let worked = true;
    try {
      await action();
    } catch (cause) {
      worked = false;
      setError(String(cause));
    }
    await refresh();
    return worked;
  }

  function run(action: () => Promise<void>) {
    setError(null);
    return attempt(action);
  }

  /** Asks about the files of a torrent that waits for it, unless it is already asking about one. */
  async function ask(concerns: (torrent: Torrent) => boolean) {
    const waiting = (await listTorrents()).find(
      (torrent) => torrent.state === "asking" && concerns(torrent),
    );
    if (waiting !== undefined) {
      setAsking((current) => current ?? waiting);
    }
  }

  function add(action: () => Promise<void>) {
    return run(async () => {
      await action();
      await ask(({ infoHash }) =>
        torrents.every((known) => known.infoHash !== infoHash),
      );
    });
  }

  async function downloadElsewhere({ infoHash }: Torrent) {
    const folder = await open({ directory: true });
    if (folder !== null) {
      setAsking(null);
      await changeFolder(infoHash, folder);
      await ask((torrent) => torrent.infoHash === infoHash);
    }
  }

  function chooseFolder(
    current: string | null,
    onChosen: (folder: string) => void,
  ) {
    run(async () => {
      const folder = await open({
        directory: true,
        defaultPath: current ?? undefined,
      });
      if (folder !== null) {
        onChosen(folder);
      }
    });
  }

  function move(torrent: Torrent, index: number) {
    const others = torrents.filter((other) => other !== torrent);
    // Shown at once, because Rust takes a moment to pause and resume torrents.
    setTorrents([...others.slice(0, index), torrent, ...others.slice(index)]);
    run(() => moveTorrent(torrent.infoHash, index));
  }

  async function openSettings(torrent: Torrent) {
    setEditing({ torrent, options: await torrentOptions(torrent.infoHash) });
  }

  async function openPreferences() {
    const settings = await appSettings();
    let opensAtLogin: boolean | null = null;
    // The other preferences can still be changed if this one cannot be read.
    try {
      opensAtLogin = await openAtLogin();
    } catch (cause) {
      setError(String(cause));
    }
    setPreferences({ settings, opensAtLogin });
  }

  if (splash === "playing" || splash === "fading") {
    return (
      <Splash
        fading={splash === "fading"}
        onFaded={() => setSplash("background")}
      />
    );
  }

  return (
    <div className="flex h-screen flex-col">
      <Header
        icon={<img src={dandelionIcon} alt="" width={40} height={40} />}
        title="Dandelion"
        actions={
          <div className="flex min-w-0 flex-1 flex-wrap items-center justify-end gap-2 pl-4">
            {automation !== null && automation.afterDownloads !== "nothing" && (
              <p className="mr-2 text-right text-sm opacity-70">
                When downloads finish:{" "}
                <span className="inline-block">
                  {AFTER_DOWNLOADS_LABELS[automation.afterDownloads]}
                </span>
              </p>
            )}
            <div className="flex max-w-lg min-w-0 flex-1 basis-72 items-center gap-4">
              <AddForm
                openedLink={openedLink}
                onLinkShown={() => setOpenedLink(null)}
                onChooseFiles={() => add(chooseTorrents)}
                onAddLink={(link) => add(() => addLink(link))}
              />
              <IconButton
                label="Preferences"
                onClick={() => run(openPreferences)}
              >
                <GearSixIcon size={20} weight="bold" />
              </IconButton>
            </div>
          </div>
        }
      />
      {error !== null && (
        <div
          className="mx-8 mt-4 flex items-start gap-2 rounded-lg border border-danger px-3 py-2.5 wrap-anywhere whitespace-pre-line text-danger"
          role="alert"
        >
          <WarningCircleIcon className="shrink-0" size={24} />
          <span className="max-h-32 overflow-y-auto">{error}</span>
          <Button
            className="ml-auto shrink-0 px-3 py-1 text-sm"
            onClick={() => setError(null)}
          >
            <XIcon />
            Dismiss
          </Button>
        </div>
      )}
      <main className="flex-1 overflow-y-auto px-8 py-4">
        {torrents.length === 0 ? (
          <div className="mt-16 text-center opacity-70">
            <FileArrowDownIcon className="mx-auto" size={48} />
            <p className="mt-4">
              No torrents yet. Add a .torrent file or paste a link to start
              downloading.
            </p>
          </div>
        ) : (
          <TorrentList
            torrents={torrents}
            onReveal={({ infoHash }) => run(() => revealTorrent(infoHash))}
            onAsk={(torrent) => {
              setError(null);
              setAsking(torrent);
            }}
            onPause={({ infoHash }) => run(() => pauseTorrent(infoHash))}
            onResume={({ infoHash }) => run(() => resumeTorrent(infoHash))}
            onRemove={setRemoving}
            onSettings={(torrent) => run(() => openSettings(torrent))}
            onMove={move}
          />
        )}
      </main>
      {splash === "background" && (
        <div
          className="pointer-events-none fixed inset-0 animate-fade-out bg-linear-to-b/srgb from-dusk to-dawn"
          onAnimationEnd={() => setSplash("gone")}
        />
      )}
      {splash === "gone" && suggestedFolder !== null && (
        <Dialog
          title="Download folder"
          subtitle="Where do you want to save your torrents?"
          wide
        >
          <FolderForm
            defaultFolder={suggestedFolder}
            onChooseFolder={chooseFolder}
            onSave={async (folder) => {
              await setDownloadFolder(folder);
              setSuggestedFolder(null);
            }}
          />
        </Dialog>
      )}
      {removing !== null && (
        <Dialog
          title="Remove torrent"
          subtitle={removing.name}
          onClose={() => setRemoving(null)}
        >
          <RemoveForm
            hasFiles={
              removing.totalBytes !== null && removing.state !== "asking"
            }
            onCancel={() => setRemoving(null)}
            onRemove={(deleteFiles) => {
              setRemoving(null);
              run(() => removeTorrent(removing.infoHash, deleteFiles));
            }}
          />
        </Dialog>
      )}
      {asking !== null && (
        <Dialog
          title="Files already there"
          subtitle={asking.name}
          onClose={() => setAsking(null)}
          wide
        >
          <ExistingFilesForm
            reason={asking.error!}
            onCancel={() => setAsking(null)}
            onRemove={() => {
              setAsking(null);
              attempt(() => removeTorrent(asking.infoHash, false));
            }}
            onChooseFolder={() => attempt(() => downloadElsewhere(asking))}
            onReuse={() => {
              setAsking(null);
              attempt(() => reuseFiles(asking.infoHash));
            }}
          />
        </Dialog>
      )}
      {editing !== null && (
        <Dialog
          title="Settings"
          subtitle={editing.torrent.name}
          onClose={() => setEditing(null)}
        >
          <SettingsForm
            options={editing.options}
            onChooseFolder={chooseFolder}
            onCancel={() => setEditing(null)}
            onSave={(settings, folder) => {
              const { infoHash } = editing.torrent;
              setEditing(null);
              run(async () => {
                await updateTorrentSettings(infoHash, settings);
                if (folder !== editing.options.folder) {
                  await moveFiles(infoHash, folder);
                }
              });
            }}
          />
        </Dialog>
      )}
      {preferences !== null && (
        <Dialog
          title="Preferences (For every torrent)"
          onClose={() => setPreferences(null)}
        >
          <PreferencesForm
            settings={preferences.settings}
            opensAtLogin={preferences.opensAtLogin}
            onChooseFolder={chooseFolder}
            onCancel={() => setPreferences(null)}
            onSave={(settings, opensAtLogin) => {
              setPreferences(null);
              run(async () => {
                await updateAppSettings(settings);
                if (
                  opensAtLogin !== null &&
                  opensAtLogin !== preferences.opensAtLogin
                ) {
                  await setOpenAtLogin(opensAtLogin);
                }
              });
            }}
          />
        </Dialog>
      )}
      {automation !== null && automation.secondsLeft !== null && (
        <Dialog
          title="Downloads finished"
          subtitle="There is nothing left to download"
          ignoresKeyboard
        >
          <Countdown
            action={automation.afterDownloads}
            secondsLeft={automation.secondsLeft}
            onCancel={() => run(cancelAfterDownloads)}
          />
        </Dialog>
      )}
    </div>
  );
}

export default App;
