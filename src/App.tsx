import {
  FileArrowDownIcon,
  GearSixIcon,
  WarningCircleIcon,
  XIcon,
} from "@phosphor-icons/react";
import { downloadDir } from "@tauri-apps/api/path";
import { open } from "@tauri-apps/plugin-dialog";
import { useEffect, useEffectEvent, useRef, useState } from "react";
import type {
  AppSettings,
  AutomationStatus,
  Torrent,
  TorrentDetails,
  TorrentOptions,
} from "./api";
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
  pauseAll,
  pauseTorrent,
  recheckTorrent,
  removeTorrent,
  resumeAll,
  resumeTorrent,
  reuseFiles,
  revealTorrent,
  setDownloadFolder,
  setOpenAtLogin,
  takeLink,
  torrentDetails,
  torrentOptions,
  updateAppSettings,
  updateTorrentSettings,
} from "./api";
import dandelionIcon from "./assets/dandelion.svg";
import Button from "./components/Button";
import Dialog from "./components/Dialog";
import Header from "./components/Header";
import IconButton from "./components/IconButton";
import { onDeepLink, onFileDrop, onStateUpdated } from "./events";
import AddForm from "./ui/AddForm";
import { AFTER_DOWNLOADS_LABELS } from "./ui/afterDownloads";
import Countdown from "./ui/Countdown";
import ExistingFilesForm from "./ui/ExistingFilesForm";
import type { TorrentFilter } from "./ui/FilterBar";
import FilterBar, { matchesFilter } from "./ui/FilterBar";
import FolderForm from "./ui/FolderForm";
import PreferencesForm from "./ui/PreferencesForm";
import RemoveForm from "./ui/RemoveForm";
import SettingsForm from "./ui/SettingsForm";
import Splash from "./ui/Splash";
import StatusBar from "./ui/StatusBar";
import TorrentDetailsModal from "./ui/TorrentDetailsModal";
import TorrentList from "./ui/TorrentList";
import "./App.css";

const REFRESH_INTERVAL_MS = 1000;
/** When the dandelion has lost its seeds. The animation ends while it fades out. */
const SPLASH_MIN_MS = 2500;

function fileName(path: string) {
  return path.split(/[\\/]/).pop();
}

function looksLikeTorrentLink(text: string) {
  const trimmed = text.trim();
  return (
    trimmed.startsWith("magnet:") ||
    /^[0-9a-fA-F]{40}$/.test(trimmed) ||
    (/^https?:\/\//.test(trimmed) && /\.torrent(\?|$)/i.test(trimmed))
  );
}

function isEditableElement(target: EventTarget | null) {
  if (!(target instanceof HTMLElement)) {
    return false;
  }
  return (
    target.tagName === "INPUT" ||
    target.tagName === "TEXTAREA" ||
    target.tagName === "SELECT" ||
    target.isContentEditable
  );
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
  const [inspecting, setInspecting] = useState<TorrentDetails | null>(null);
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
  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState<TorrentFilter>("all");
  const [droppingFiles, setDroppingFiles] = useState(false);

  const refreshing = useRef(false);
  const reordering = useRef(false);
  const searchInputRef = useRef<HTMLInputElement>(null);

  async function checkDeepLink() {
    try {
      const link = await takeLink();
      if (link !== null) {
        setOpenedLink(link);
      }
    } catch (cause) {
      setError(String(cause));
    }
  }

  async function refresh() {
    if (refreshing.current) {
      return;
    }
    refreshing.current = true;
    try {
      const link = await takeLink();
      if (link !== null) {
        setOpenedLink(link);
      }
      const [list, status] = await Promise.all([
        listTorrents(),
        automationStatus(),
      ]);
      if (!reordering.current) {
        setTorrents(list);
      }
      setAutomation(status);
      if (status.failure !== null) {
        setError(status.failure);
      }
    } catch (cause) {
      setError(String(cause));
    } finally {
      refreshing.current = false;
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

  async function addFiles(paths: string[]) {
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

  const handleInit = useEffectEvent(() => {
    const splashTime = new Promise((resolve) =>
      setTimeout(resolve, SPLASH_MIN_MS),
    );
    Promise.all([refresh(), suggestFolder(), splashTime]).then(() =>
      setSplash("fading"),
    );
  });
  const handleRefresh = useEffectEvent(() => {
    if (!document.hidden) {
      void refresh();
    }
  });
  const handleDeepLink = useEffectEvent(() => {
    void checkDeepLink();
  });
  const handleDroppedFiles = useEffectEvent((paths: string[]) => {
    void add(() => addFiles(paths));
  });

  useEffect(() => {
    handleInit();

    const timer = setInterval(() => {
      handleRefresh();
    }, REFRESH_INTERVAL_MS);

    let active = true;
    const cleanups: (() => void)[] = [];
    void Promise.all([
      onDeepLink(() => handleDeepLink()),
      onStateUpdated(() => handleRefresh()),
      onFileDrop({
        onHover: setDroppingFiles,
        onDrop: (paths) => handleDroppedFiles(paths),
      }),
    ]).then((unsubs) => {
      if (!active) {
        for (const unsub of unsubs) {
          unsub();
        }
      } else {
        cleanups.push(...unsubs);
      }
    });

    const onVisibility = () => {
      if (!document.hidden) {
        handleRefresh();
      }
    };
    document.addEventListener("visibilitychange", onVisibility);

    return () => {
      active = false;
      clearInterval(timer);
      document.removeEventListener("visibilitychange", onVisibility);
      for (const unsub of cleanups) {
        unsub();
      }
    };
  }, []);

  const hasOpenDialog =
    editing !== null ||
    inspecting !== null ||
    preferences !== null ||
    removing !== null ||
    asking !== null ||
    (splash === "gone" && suggestedFolder !== null) ||
    (automation !== null && automation.secondsLeft !== null);

  const handleKeyDown = useEffectEvent((event: KeyboardEvent) => {
    if (splash === "playing" || splash === "fading" || hasOpenDialog) {
      return;
    }
    const mod = event.metaKey || event.ctrlKey;
    if (!mod) {
      return;
    }
    const key = event.key.toLowerCase();
    if (key === "o") {
      event.preventDefault();
      void add(chooseTorrents);
    } else if (key === ",") {
      event.preventDefault();
      void run(openPreferences);
    } else if (key === "f" && torrents.length > 0) {
      event.preventDefault();
      searchInputRef.current?.focus();
    }
  });

  const handlePaste = useEffectEvent((event: ClipboardEvent) => {
    if (
      splash === "playing" ||
      splash === "fading" ||
      hasOpenDialog ||
      isEditableElement(event.target)
    ) {
      return;
    }
    const text = event.clipboardData?.getData("text") ?? "";
    if (looksLikeTorrentLink(text)) {
      event.preventDefault();
      setOpenedLink(text.trim());
    }
  });

  useEffect(() => {
    window.addEventListener("keydown", handleKeyDown);
    window.addEventListener("paste", handlePaste);
    return () => {
      window.removeEventListener("keydown", handleKeyDown);
      window.removeEventListener("paste", handlePaste);
    };
  }, []);

  async function chooseTorrents() {
    const paths = await open({
      multiple: true,
      filters: [{ name: "Torrent", extensions: ["torrent"] }],
    });
    if (paths === null) {
      return;
    }
    await addFiles(paths);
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
    reordering.current = true;
    // Shown at once, because Rust takes a moment to pause and resume torrents.
    setTorrents([...others.slice(0, index), torrent, ...others.slice(index)]);
    run(async () => {
      try {
        await moveTorrent(torrent.infoHash, index);
      } finally {
        reordering.current = false;
      }
    });
  }

  async function openSettings(torrent: Torrent) {
    setEditing({ torrent, options: await torrentOptions(torrent.infoHash) });
  }

  async function openDetails(torrent: Torrent) {
    setInspecting(await torrentDetails(torrent.infoHash));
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

  const normalizedQuery = query.trim().toLowerCase();
  const isFiltered = filter !== "all" || normalizedQuery !== "";
  const visibleTorrents = torrents.filter(
    (torrent) =>
      matchesFilter(torrent, filter) &&
      (normalizedQuery === "" ||
        torrent.name.toLowerCase().includes(normalizedQuery)),
  );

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
              No torrents yet. Add a .torrent file, drop one here, or paste a
              link to start downloading.
            </p>
          </div>
        ) : (
          <>
            <FilterBar
              torrents={torrents}
              query={query}
              filter={filter}
              searchInputRef={searchInputRef}
              onQueryChange={setQuery}
              onFilterChange={setFilter}
            />
            {visibleTorrents.length === 0 ? (
              <div className="mt-12 text-center opacity-70">
                <p>No torrents match your current filter.</p>
                <Button
                  className="mt-3 px-3 py-1 text-sm"
                  onClick={() => {
                    setFilter("all");
                    setQuery("");
                  }}
                >
                  Clear filter
                </Button>
              </div>
            ) : (
              <TorrentList
                torrents={visibleTorrents}
                sortable={!isFiltered}
                onReveal={({ infoHash }) => run(() => revealTorrent(infoHash))}
                onAsk={(torrent) => {
                  setError(null);
                  setAsking(torrent);
                }}
                onPause={({ infoHash }) => run(() => pauseTorrent(infoHash))}
                onResume={({ infoHash }) => run(() => resumeTorrent(infoHash))}
                onRemove={setRemoving}
                onDetails={(torrent) => run(() => openDetails(torrent))}
                onSettings={(torrent) => run(() => openSettings(torrent))}
                onMove={move}
              />
            )}
          </>
        )}
      </main>
      {torrents.length > 0 && (
        <StatusBar
          torrents={torrents}
          onPauseAll={() => run(pauseAll)}
          onResumeAll={() => run(resumeAll)}
        />
      )}
      {droppingFiles && (
        <div
          className="pointer-events-none fixed inset-0 z-50 flex items-center justify-center bg-page/85 backdrop-blur-xs"
          role="status"
          aria-live="polite"
        >
          <div className="flex flex-col items-center gap-3 rounded-2xl border-2 border-dashed border-accent bg-control px-12 py-10 shadow-xl">
            <FileArrowDownIcon size={48} className="text-accent" />
            <p className="text-lg font-semibold">Drop .torrent files to add</p>
          </div>
        </div>
      )}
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
      {inspecting !== null && (
        <Dialog
          title="Torrent details"
          subtitle={inspecting.name}
          onClose={() => setInspecting(null)}
          wide
        >
          <TorrentDetailsModal
            details={inspecting}
            onReveal={() => {
              const { infoHash } = inspecting;
              run(() => revealTorrent(infoHash));
            }}
            onRecheck={() => {
              const { infoHash } = inspecting;
              setInspecting(null);
              run(() => recheckTorrent(infoHash));
            }}
            onClose={() => setInspecting(null)}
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
