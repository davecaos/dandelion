import type { SlotMode } from "../api";

export const MODE_LABELS: Record<SlotMode, string> = {
  active: "Active",
  slow: "Slow",
  seeding: "Seeding",
  downloading: "Downloading",
  off: "Off",
};

export const MODE_COLORS: Record<SlotMode, string> = {
  active: "bg-active",
  slow: "bg-slow",
  seeding: "bg-seeding",
  downloading: "bg-accent",
  off: "bg-off",
};
