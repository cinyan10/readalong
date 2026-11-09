export const MIN_TEXT_SIZE = 70;
export const MAX_TEXT_SIZE = 200;
export const DEFAULT_TEXT_SIZE = 100;

export function normalizeTextSize(value: number) {
  return Number.isFinite(value)
    ? Math.min(MAX_TEXT_SIZE, Math.max(MIN_TEXT_SIZE, Math.round(value / 10) * 10))
    : DEFAULT_TEXT_SIZE;
}

export function textSizeShortcut(event: Pick<KeyboardEvent, "metaKey" | "ctrlKey" | "altKey" | "key" | "code">) {
  if (!(event.metaKey || event.ctrlKey) || event.altKey) return null;
  if (event.key === "+" || event.key === "=" || event.code === "NumpadAdd") return "increase";
  if (event.key === "-" || event.code === "NumpadSubtract") return "decrease";
  if (event.key === "0" || event.code === "Digit0" || event.code === "Numpad0") return "reset";
  return null;
}
