import type { SlotMode } from "../api";

export const MODE_LABELS: Record<SlotMode, string> = {
  active: "Active",
  seeding: "Seeding",
  downloading: "Downloading",
  off: "Off",
};

export const MODE_COLORS: Record<SlotMode, string> = {
  active: "bg-active",
  seeding: "bg-seeding",
  downloading: "bg-accent",
  off: "bg-off",
};
