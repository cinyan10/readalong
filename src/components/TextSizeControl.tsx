import { MinusIcon, PlusIcon } from "lucide-react";
import { Button } from "@/components/ui/button";
import { useSettings } from "@/lib/settings";
import { DEFAULT_TEXT_SIZE, MAX_TEXT_SIZE, MIN_TEXT_SIZE } from "@/lib/text-size";

export function TextSizeControl() {
  const { textSize, setTextSize } = useSettings();
  return (
    <div className="flex items-center gap-1" role="group" aria-label="Reading text size">
      <Button variant="ghost" size="icon" disabled={textSize <= MIN_TEXT_SIZE} aria-label="Decrease text size" title="Decrease text size (⌘/Ctrl −)" onClick={() => setTextSize(textSize - 10)}>
        <MinusIcon />
      </Button>
      <Button variant="ghost" size="sm" className="min-w-16 tabular-nums" title="Reset text size (⌘/Ctrl 0)" aria-label={`Text size ${textSize}%. Reset to 100%`} onClick={() => setTextSize(DEFAULT_TEXT_SIZE)}>
        {textSize}%
      </Button>
      <Button variant="ghost" size="icon" disabled={textSize >= MAX_TEXT_SIZE} aria-label="Increase text size" title="Increase text size (⌘/Ctrl +)" onClick={() => setTextSize(textSize + 10)}>
        <PlusIcon />
      </Button>
    </div>
  );
}
