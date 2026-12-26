// The SSH login methods, in the order they are tried: a Profile's own, or a shared Login's.

import { ChevronDown, ChevronUp } from "lucide-react";
import { Button } from "@/components/ui/button";
import { LOGINS, loginRows, moveLogin, toggleLogin, type Login } from "./model";

export function LoginMethods({ value, onChange, invalid }: { value: Login[]; onChange: (v: Login[]) => void; invalid?: boolean }) {
  return (
    <ol className="m-0 grid list-none rounded-[var(--radius-sm)] border border-border p-0">
      {loginRows(value).map(({ login, on }, i) => {
        const label = LOGINS.find(([l]) => l === login)![1];
        const pos = value.indexOf(login);
        return (
          <li key={login} className="flex items-center gap-[var(--space-xs)] border-border px-[var(--space-sm)] py-[var(--space-3xs)] not-first:border-t">
            <label className="flex flex-1 items-center gap-[var(--space-xs)]">
              <input
                type="checkbox"
                checked={on}
                onChange={() => onChange(toggleLogin(value, login))}
                aria-invalid={invalid && i === 0 ? true : undefined}
                className="size-4 accent-[var(--color-accent)]"
              />
              <span className={on ? "text-foreground" : "text-muted-foreground"}>{label}</span>
            </label>
            {on && <span className="font-mono text-muted-foreground tabular-nums">{pos + 1}</span>}
            <Button type="button" variant="ghost" size="icon-sm" aria-label={`Try ${label} earlier`} disabled={!on || pos === 0} className={on ? undefined : "invisible"} onClick={() => onChange(moveLogin(value, login, -1))}>
              <ChevronUp aria-hidden />
            </Button>
            <Button type="button" variant="ghost" size="icon-sm" aria-label={`Try ${label} later`} disabled={!on || pos === value.length - 1} className={on ? undefined : "invisible"} onClick={() => onChange(moveLogin(value, login, 1))}>
              <ChevronDown aria-hidden />
            </Button>
          </li>
        );
      })}
    </ol>
  );
}
