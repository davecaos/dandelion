import type { AfterDownloads } from "../api";
import { AFTER_DOWNLOADS_LABELS } from "./afterDownloads";

interface Props {
  action: AfterDownloads;
  secondsLeft: number;
  onCancel: () => void;
}

function Countdown({ action, secondsLeft, onCancel }: Props) {
  return (
    <>
      <p className="mb-4 tabular-nums" role="timer">
        {AFTER_DOWNLOADS_LABELS[action]} in {secondsLeft} s
      </p>
      <div className="flex justify-end">
        <button onClick={onCancel}>Cancel</button>
      </div>
    </>
  );
}

export default Countdown;
