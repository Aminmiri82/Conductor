import { Eye, EyeOff } from "lucide-react";
import { Button } from "@/components/ui/button";

export function MaskButton({
  name,
  masked,
  onChange,
}: {
  name: string;
  masked: boolean;
  onChange: (masked: boolean) => void;
}) {
  const label = masked ? "Show value" : "Mask value";
  return (
    <Button
      variant="ghost"
      size="icon"
      className="size-6 shrink-0 text-muted-foreground hover:text-foreground"
      title={label + " on this device"}
      aria-label={label + " for " + name}
      disabled={!name}
      onClick={() => onChange(!masked)}
    >
      {masked ? <EyeOff className="size-4" /> : <Eye className="size-4" />}
    </Button>
  );
}
