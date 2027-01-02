import { CaretDownIcon } from "@phosphor-icons/react";
import type { ComponentProps, FormEvent } from "react";
import { useState } from "react";
import type { AfterDownloads, AppSettings, SlotMode } from "../api";
import Button from "../components/Button";
import Select from "../components/Select";
import Switch from "../components/Switch";
import TextField from "../components/TextField";
import { AFTER_DOWNLOADS_LABELS } from "./afterDownloads";
import FolderPicker from "./FolderPicker";
import ModePicker from "./ModePicker";
import ScheduleGrid from "./ScheduleGrid";

const KIBIBYTE = 1024;
const MIN_LIMIT_KIB = 16;
const MAX_LIMIT_KIB = 4194303;
// The backend keeps the number in 32 bits.
const MAX_DOWNLOADS = 4294967295;

function limitInKib(limit: number | null) {
  return limit === null ? "" : limit / KIBIBYTE;
}

function readLimit(form: FormData, name: string): number | null {
  const value = form.get(name);
  return value === "" || value === null ? null : Number(value) * KIBIBYTE;
}

function readOptionalNumber(form: FormData, name: string): number | null {
  const value = form.get(name);
  return value === "" || value === null ? null : Number(value);
}

interface Props {
  settings: AppSettings;
  /** `null` to not offer it. */
  opensAtLogin: boolean | null;
  onChooseFolder: ComponentProps<typeof FolderPicker>["onChooseFolder"];
  onCancel: () => void;
  onSave: (settings: AppSettings, opensAtLogin: boolean | null) => void;
}

function PreferencesForm({
  settings,
  opensAtLogin: initialOpensAtLogin,
  onChooseFolder,
  onCancel,
  onSave,
}: Props) {
  const [downloadFolder, setDownloadFolder] = useState(settings.downloadFolder);
  const [afterDownloads, setAfterDownloads] = useState(settings.afterDownloads);
  const [opensAtLogin, setOpensAtLogin] = useState(initialOpensAtLogin);
  const [minimizeToTray, setMinimizeToTray] = useState(settings.minimizeToTray);
  const [notifyOnComplete, setNotifyOnComplete] = useState(
    settings.notifyOnComplete,
  );
  const [enableUpnp, setEnableUpnp] = useState(settings.enableUpnp);
  const [enableDht, setEnableDht] = useState(settings.enableDht);
  const [listenPort, setListenPort] = useState(
    settings.listenPort === null ? "" : String(settings.listenPort),
  );
  const [bindInterface, setBindInterface] = useState(
    settings.bindInterface ?? "",
  );
  const [altDownloadKib, setAltDownloadKib] = useState(
    String(limitInKib(settings.altDownloadLimit)),
  );
  const [altUploadKib, setAltUploadKib] = useState(
    String(limitInKib(settings.altUploadLimit)),
  );
  const [schedule, setSchedule] = useState(settings.schedule);
  const [brush, setBrush] = useState<SlotMode>("active");
  const [scheduleEnabled, setScheduleEnabled] = useState(
    settings.scheduleEnabled,
  );
  const [showsSchedule, setShowsSchedule] = useState(settings.scheduleEnabled);
  const [showsNetwork, setShowsNetwork] = useState(false);

  function save(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const form = new FormData(event.currentTarget);
    const trimmedInterface = bindInterface.trim();
    onSave(
      {
        afterDownloads,
        scheduleEnabled,
        schedule,
        maxDownloads: readOptionalNumber(form, "maxDownloads"),
        downloadFolder,
        globalDownloadLimit: readLimit(form, "globalDownloadLimit"),
        globalUploadLimit: readLimit(form, "globalUploadLimit"),
        altDownloadLimit:
          altDownloadKib === "" ? null : Number(altDownloadKib) * KIBIBYTE,
        altUploadLimit:
          altUploadKib === "" ? null : Number(altUploadKib) * KIBIBYTE,
        maxSeedRatio: readOptionalNumber(form, "maxSeedRatio"),
        maxSeedMinutes: readOptionalNumber(form, "maxSeedMinutes"),
        minimizeToTray,
        notifyOnComplete,
        listenPort: listenPort === "" ? null : Number(listenPort),
        enableUpnp,
        enableDht,
        bindInterface: trimmedInterface === "" ? null : trimmedInterface,
      },
      opensAtLogin,
    );
  }

  function toggleSchedule(enabled: boolean) {
    setScheduleEnabled(enabled);
    setShowsSchedule(enabled);
  }

  return (
    <form onSubmit={save}>
      <h3 className="mb-2 font-medium">Download folder</h3>
      <FolderPicker
        folder={downloadFolder}
        onChange={setDownloadFolder}
        onChooseFolder={onChooseFolder}
      />
      <p className="mb-3 text-sm opacity-70">
        For new torrents. The ones in the list stay where they are.
      </p>

      <label className="mb-2 flex items-center gap-2">
        Downloads at the same time
        <TextField
          className="ml-auto w-33"
          type="number"
          name="maxDownloads"
          min={1}
          max={MAX_DOWNLOADS}
          placeholder="No limit"
          defaultValue={settings.maxDownloads ?? ""}
        />
      </label>
      <p className="mb-3 text-sm opacity-70">
        The torrents at the top of the list go first, and the others wait. One
        that receives nothing for a minute lets the next one start.
      </p>

      <h3 className="mb-2 font-medium">Global speed limits</h3>
      <label className="mb-2 flex items-center gap-2">
        Global download limit
        <TextField
          className="ml-auto w-33"
          type="number"
          name="globalDownloadLimit"
          min={MIN_LIMIT_KIB}
          max={MAX_LIMIT_KIB}
          placeholder="No limit"
          defaultValue={limitInKib(settings.globalDownloadLimit)}
        />
        <span className="w-11 text-sm opacity-70">KiB/s</span>
      </label>
      <label className="mb-3 flex items-center gap-2">
        Global upload limit
        <TextField
          className="ml-auto w-33"
          type="number"
          name="globalUploadLimit"
          min={MIN_LIMIT_KIB}
          max={MAX_LIMIT_KIB}
          placeholder="No limit"
          defaultValue={limitInKib(settings.globalUploadLimit)}
        />
        <span className="w-11 text-sm opacity-70">KiB/s</span>
      </label>

      <h3 className="mb-2 font-medium">Seeding limits</h3>
      <label className="mb-2 flex items-center gap-2">
        Stop seeding at ratio
        <TextField
          className="ml-auto w-33"
          type="number"
          name="maxSeedRatio"
          min={0.1}
          step={0.1}
          placeholder="No limit"
          defaultValue={settings.maxSeedRatio ?? ""}
        />
      </label>
      <label className="mb-3 flex items-center gap-2">
        Stop seeding after
        <TextField
          className="ml-auto w-33"
          type="number"
          name="maxSeedMinutes"
          min={1}
          max={MAX_DOWNLOADS}
          placeholder="No limit"
          defaultValue={settings.maxSeedMinutes ?? ""}
        />
        <span className="w-11 text-sm opacity-70">min</span>
      </label>

      <label className="mb-2 flex items-center gap-2">
        When downloads finish
        <Select
          className="ml-auto"
          value={afterDownloads}
          onChange={(event) =>
            setAfterDownloads(event.target.value as AfterDownloads)
          }
        >
          {Object.entries(AFTER_DOWNLOADS_LABELS).map(([action, label]) => (
            <option key={action} value={action}>
              {label}
            </option>
          ))}
        </Select>
      </label>
      <p className="mb-3 text-sm opacity-70">
        It does not wait for seeding, and you have a minute to cancel it.
      </p>

      <div className="mb-2 flex items-center justify-between">
        Keep running in the tray when closed
        <Switch
          checked={minimizeToTray}
          onChange={setMinimizeToTray}
          label="Keep running in the tray when closed"
          onText="Enabled"
          offText="Disabled"
        />
      </div>
      <div className="mb-3 flex items-center justify-between">
        Notify when a download finishes
        <Switch
          checked={notifyOnComplete}
          onChange={setNotifyOnComplete}
          label="Notify when a download finishes"
          onText="Enabled"
          offText="Disabled"
        />
      </div>

      {opensAtLogin !== null && (
        <>
          <div className="mb-2 flex items-center justify-between">
            Open at login
            <Switch
              checked={opensAtLogin}
              onChange={setOpensAtLogin}
              label="Open at login"
              onText="Enabled"
              offText="Disabled"
            />
          </div>
          <p className="mb-3 text-sm opacity-70">
            After a restart, the downloads and the schedule go on when you log
            in.
          </p>
        </>
      )}

      <div className="mb-2 flex items-center justify-between">
        <button
          type="button"
          className="rounded-sm bg-transparent p-0 font-normal shadow-none"
          onClick={() => setShowsSchedule(!showsSchedule)}
          aria-expanded={showsSchedule}
        >
          Follow a weekly schedule
          <CaretDownIcon
            size={12}
            weight="fill"
            className={showsSchedule ? "rotate-180" : ""}
          />
        </button>
        <Switch
          checked={scheduleEnabled}
          onChange={toggleSchedule}
          label="Follow a weekly schedule"
          onText="Enabled"
          offText="Disabled"
        />
      </div>
      {showsSchedule && (
        <div className="mb-3 space-y-2">
          <div className="rounded-lg border border-line bg-control/50 p-3">
            <p className="mb-2 text-xs font-medium opacity-75">
              Slow hours speed limits
            </p>
            <label className="mb-1.5 flex items-center gap-2 text-sm">
              Slow download limit
              <TextField
                className="ml-auto w-28"
                type="number"
                min={MIN_LIMIT_KIB}
                max={MAX_LIMIT_KIB}
                placeholder="Global"
                value={altDownloadKib}
                onChange={(event) => setAltDownloadKib(event.target.value)}
              />
              <span className="w-11 text-xs opacity-70">KiB/s</span>
            </label>
            <label className="flex items-center gap-2 text-sm">
              Slow upload limit
              <TextField
                className="ml-auto w-28"
                type="number"
                min={MIN_LIMIT_KIB}
                max={MAX_LIMIT_KIB}
                placeholder="Global"
                value={altUploadKib}
                onChange={(event) => setAltUploadKib(event.target.value)}
              />
              <span className="w-11 text-xs opacity-70">KiB/s</span>
            </label>
          </div>
          <ScheduleGrid
            brush={brush}
            schedule={schedule}
            onChange={setSchedule}
          />
        </div>
      )}

      <div className="mb-2">
        <button
          type="button"
          className="rounded-sm bg-transparent p-0 font-normal shadow-none"
          onClick={() => setShowsNetwork(!showsNetwork)}
          aria-expanded={showsNetwork}
        >
          Network settings
          <CaretDownIcon
            size={12}
            weight="fill"
            className={showsNetwork ? "rotate-180" : ""}
          />
        </button>
      </div>
      {showsNetwork && (
        <div className="mb-3 space-y-2 rounded-lg border border-line bg-control/50 p-3">
          <p className="text-xs opacity-70">
            Network changes take effect the next time Dandelion starts.
          </p>
          <label className="flex items-center gap-2 text-sm">
            Listen port
            <TextField
              className="ml-auto w-36"
              type="number"
              min={1024}
              max={65535}
              placeholder="Auto (4240–4259)"
              value={listenPort}
              onChange={(event) => setListenPort(event.target.value)}
            />
          </label>
          <label className="flex items-center gap-2 text-sm">
            Network interface (VPN)
            <TextField
              className="ml-auto w-36"
              type="text"
              placeholder="Any (e.g. utun4)"
              value={bindInterface}
              onChange={(event) => setBindInterface(event.target.value)}
            />
          </label>
          <div className="flex items-center justify-between text-sm">
            UPnP port forwarding
            <Switch
              checked={enableUpnp}
              onChange={setEnableUpnp}
              label="UPnP port forwarding"
              onText="Enabled"
              offText="Disabled"
            />
          </div>
          <div className="flex items-center justify-between text-sm">
            DHT peer discovery
            <Switch
              checked={enableDht}
              onChange={setEnableDht}
              label="DHT peer discovery"
              onText="Enabled"
              offText="Disabled"
            />
          </div>
        </div>
      )}

      <div className="sticky -bottom-5 -mx-6 -mb-5 bg-page px-6 pt-3 pb-5">
        {showsSchedule && <ModePicker mode={brush} onChange={setBrush} />}
        <div className="flex justify-end gap-2">
          <Button onClick={onCancel}>Cancel</Button>
          <Button type="submit">Save</Button>
        </div>
      </div>
    </form>
  );
}

export default PreferencesForm;
