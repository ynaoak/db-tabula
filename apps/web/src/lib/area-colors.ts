/** Colours offered for new subject areas, in order. */
const PALETTE = [
  "#3b82f6", // blue
  "#10b981", // emerald
  "#f59e0b", // amber
  "#ef4444", // red
  "#8b5cf6", // violet
  "#ec4899", // pink
  "#06b6d4", // cyan
  "#84cc16", // lime
];

export function nextColor(usedColors: string[]): string {
  return PALETTE.find((c) => !usedColors.includes(c)) ?? PALETTE[0];
}
