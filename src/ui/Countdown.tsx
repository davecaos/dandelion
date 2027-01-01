import type { AfterDownloads } from "../api";
import Button from "../components/Button";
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
        <Button onClick={onCancel}>Cancel</Button>
      </div>
    </>
  );
}

export default Countdown;
