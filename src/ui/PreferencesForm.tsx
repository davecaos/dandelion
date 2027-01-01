import { useState } from "react";
import type { ComponentProps, FormEvent } from "react";
import { CaretDownIcon } from "@phosphor-icons/react";
import type { AfterDownloads, AppSettings, SlotMode } from "../api";
import Button from "../components/Button";
import Select from "../components/Select";
import Switch from "../components/Switch";
import TextField from "../components/TextField";
import { AFTER_DOWNLOADS_LABELS } from "./afterDownloads";
import FolderPicker from "./FolderPicker";
import ModePicker from "./ModePicker";
import ScheduleGrid from "./ScheduleGrid";

// The backend keeps the number in 32 bits.
const MAX_DOWNLOADS = 4294967295;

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
  const [schedule, setSchedule] = useState(settings.schedule);
  const [brush, setBrush] = useState<SlotMode>("active");
  const [scheduleEnabled, setScheduleEnabled] = useState(
    settings.scheduleEnabled,
  );
  const [showsSchedule, setShowsSchedule] = useState(settings.scheduleEnabled);

  function save(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const max = new FormData(event.currentTarget).get("maxDownloads");
    onSave(
      {
        afterDownloads,
        scheduleEnabled,
        schedule,
        maxDownloads: max === "" ? null : Number(max),
        downloadFolder,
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
      <h3 className="mb-2">Download folder</h3>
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
        <ScheduleGrid
          brush={brush}
          schedule={schedule}
          onChange={setSchedule}
        />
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
