// A Serial Profile's line settings (M7-02): the port from the system's list (refreshed when
// shown and on demand, any name typed), a common or typed baud rate, framing, flow control and
// what Enter sends.

import { useEffect, useId, useState } from "react";
import { RefreshCw } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { serialPorts, type PortInfo } from "@/lib/ipc";
import { BAUDS, type SerialSpec } from "./model";

export function SerialFields({ spec, error, onChange }: { spec: SerialSpec; error?: string; onChange: (s: SerialSpec) => void }) {
  const id = useId();
  const [ports, setPorts] = useState<PortInfo[] | null>(null);
  const refresh = () => void serialPorts().then(setPorts, () => setPorts([]));
  useEffect(refresh, []);
  const set = <K extends keyof SerialSpec>(k: K, v: SerialSpec[K]) => onChange({ ...spec, [k]: v });
  const sel = (key: keyof SerialSpec, label: string, options: [string, string][], parse: (v: string) => SerialSpec[keyof SerialSpec] = (v) => v as never) => (
    <div className="grid gap-[var(--space-3xs)]">
      <label htmlFor={`${id}-${key}`} className="text-foreground">
        {label}
      </label>
      <Select value={String(spec[key])} onValueChange={(v) => set(key, parse(v) as never)}>
        <SelectTrigger id={`${id}-${key}`} className="w-full">
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          {options.map(([v, l]) => (
            <SelectItem key={v} value={v}>
              {l}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
    </div>
  );

  return (
    <div className="grid gap-[var(--space-sm)]">
      <div className="grid grid-cols-[minmax(0,1fr)_8rem] gap-[var(--space-sm)]">
        <div className="grid gap-[var(--space-3xs)]">
          <label htmlFor={`${id}-port`} className="text-foreground">
            Port
          </label>
          <div className="flex gap-[var(--space-2xs)]">
            <Input
              id={`${id}-port`}
              className="font-mono"
              value={spec.port}
              onChange={(e) => set("port", e.target.value)}
              list={`${id}-ports`}
              placeholder={ports?.[0]?.name ?? "/dev/ttyUSB0 or COM3"}
              spellCheck={false}
              autoComplete="off"
              aria-invalid={error ? true : undefined}
              aria-describedby={`${id}-port-hint`}
            />
            <Button type="button" variant="outline" size="icon" aria-label="Refresh the port list" onClick={refresh}>
              <RefreshCw aria-hidden />
            </Button>
          </div>
          <datalist id={`${id}-ports`}>
            {(ports ?? []).map((p) => (
              <option key={p.name} value={p.name}>
                {p.description}
              </option>
            ))}
          </datalist>
          <p id={`${id}-port-hint`} className={error ? "text-[var(--color-error)]" : "text-muted-foreground"}>
            {error ?? (ports === null ? "Looking for ports…" : ports.length ? `${ports.length} found: ${ports.map((p) => p.name).join(", ")}` : "No ports found. Plug the device in, then Refresh.")}
          </p>
        </div>
        <div className="grid content-start gap-[var(--space-3xs)]">
          <label htmlFor={`${id}-baud`} className="text-foreground">
            Baud rate
          </label>
          <Input id={`${id}-baud`} className="font-mono tabular-nums" inputMode="numeric" list={`${id}-bauds`} value={String(spec.baud)} onChange={(e) => set("baud", Number(e.target.value.replace(/\D/g, "")) || 0)} autoComplete="off" />
          <datalist id={`${id}-bauds`}>
            {BAUDS.map((b) => (
              <option key={b} value={b} />
            ))}
          </datalist>
        </div>
      </div>
      <div className="grid grid-cols-3 gap-[var(--space-sm)]">
        {sel("data_bits", "Data bits", [["8", "8"], ["7", "7"], ["6", "6"], ["5", "5"]], Number)}
        {sel("parity", "Parity", [["none", "None"], ["even", "Even"], ["odd", "Odd"]])}
        {sel("stop_bits", "Stop bits", [["1", "1"], ["2", "2"]], Number)}
      </div>
      <div className="grid grid-cols-2 gap-[var(--space-sm)]">
        {sel("flow", "Flow control", [["none", "None"], ["rts-cts", "RTS/CTS (hardware)"], ["xon-xoff", "XON/XOFF (software)"]])}
        {sel("enter", "Enter sends", [["cr", "CR (most devices)"], ["lf", "LF"], ["cr-lf", "CR LF"]])}
      </div>
    </div>
  );
}
