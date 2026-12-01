/**
 * The add/edit server dialog's controls: a labelled text field, a choice
 * of a few options (a radio group drawn as a segmented control) and a
 * select drawn by the page itself. A native select in WebKitGTK (Tauri on
 * Linux) ignores CSS `color` and is unreadable in dark mode; with
 * `appearance: none` WebKit draws it with the page's colours.
 */
import { useId, useRef, type ReactNode } from "react";
import { ChevronDown } from "lucide-react";

export const inputStyle: React.CSSProperties = { width: "100%", boxSizing: "border-box" };

const labelStyle: React.CSSProperties = {
  display: "block", marginBottom: 5,
  fontSize: 11.5, fontWeight: 500, color: "var(--c-med)",
};

const hintStyle: React.CSSProperties = { marginTop: 5, fontSize: 11.5, lineHeight: 1.45, color: "var(--c-dim)" };

/** A label over its control, with an optional hint under it. `children`
 *  gets the id that ties the label to the control. */
export function Field({ label, hint, grow, children }: {
  label: string;
  hint?: ReactNode;
  grow?: number;
  children: (id: string) => ReactNode;
}) {
  const id = useId();
  return (
    <div style={{ marginBottom: 14, flex: grow, minWidth: 0 }}>
      <label htmlFor={id} style={labelStyle}>{label}</label>
      {children(id)}
      {hint && <div style={hintStyle}>{hint}</div>}
    </div>
  );
}

export function TextField({ label, value, onChange, placeholder, hint, grow, autoFocus, numeric, onEnter }: {
  label: string;
  value: string;
  onChange(value: string): void;
  placeholder?: string;
  hint?: ReactNode;
  grow?: number;
  autoFocus?: boolean;
  numeric?: boolean;
  /** Enter in the field: the dialog's Save. */
  onEnter(): void;
}) {
  return (
    <Field label={label} hint={hint} grow={grow}>
      {(id) => (
        <input
          id={id}
          className="s-input"
          value={value}
          placeholder={placeholder}
          autoFocus={autoFocus}
          inputMode={numeric ? "numeric" : undefined}
          autoComplete="off"
          spellCheck={false}
          onChange={(e) => onChange(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && !e.nativeEvent.isComposing) {
              e.preventDefault();
              onEnter();
            }
          }}
          style={inputStyle}
        />
      )}
    </Field>
  );
}

/** One of a few options, as a row of buttons; arrow keys move the choice. */
export function Choice<T extends string>({ label, options, value, onChange }: {
  label: string;
  options: { value: T; label: string }[];
  value: T;
  onChange(value: T): void;
}) {
  const id = useId();
  const group = useRef<HTMLDivElement>(null);
  const move = (step: number) => {
    const next = (options.findIndex((o) => o.value === value) + step + options.length) % options.length;
    onChange(options[next]!.value);
    group.current?.querySelectorAll<HTMLElement>("[role='radio']")[next]?.focus();
  };
  return (
    <div style={{ marginBottom: 14 }}>
      <div id={id} style={labelStyle}>{label}</div>
      <div
        ref={group}
        role="radiogroup"
        aria-labelledby={id}
        style={{
          display: "inline-flex", gap: 2, padding: 2,
          borderRadius: 9, background: "var(--c-srf)", border: "1px solid var(--c-brd)",
        }}
        onKeyDown={(e) => {
          if (e.key === "ArrowRight" || e.key === "ArrowDown") move(1);
          else if (e.key === "ArrowLeft" || e.key === "ArrowUp") move(-1);
          else return;
          e.preventDefault();
        }}
      >
        {options.map((o) => {
          const on = o.value === value;
          return (
            <button
              key={o.value}
              type="button"
              role="radio"
              aria-checked={on}
              tabIndex={on ? 0 : -1}
              onClick={() => onChange(o.value)}
              style={{
                padding: "5px 12px", borderRadius: 7, border: "none", cursor: "pointer",
                fontFamily: "inherit", fontSize: 12, fontWeight: on ? 600 : 500,
                background: on ? "var(--card)" : "transparent",
                color: on ? "var(--c-high)" : "var(--c-dim)",
                boxShadow: on ? "0 1px 2px rgba(0,0,0,0.18)" : "none",
                transition: "background 0.12s, color 0.12s",
              }}
            >
              {o.label}
            </button>
          );
        })}
      </div>
    </div>
  );
}

export function SelectField({ label, value, options, placeholder, hint, onChange }: {
  label: string;
  value: string;
  options: string[];
  placeholder: string;
  hint?: ReactNode;
  onChange(value: string): void;
}) {
  const optionStyle = { background: "var(--c-srf)", color: "var(--c-high)" };
  return (
    <Field label={label} hint={hint}>
      {(id) => (
        <div style={{ position: "relative" }}>
          <select
            id={id}
            className="s-input"
            value={value}
            onChange={(e) => onChange(e.target.value)}
            style={{ ...inputStyle, appearance: "none", WebkitAppearance: "none", paddingRight: 30, cursor: "pointer" }}
          >
            <option value="" disabled style={optionStyle}>{placeholder}</option>
            {options.map((o) => <option key={o} value={o} style={optionStyle}>{o}</option>)}
          </select>
          <ChevronDown
            size={14}
            aria-hidden
            style={{
              position: "absolute", right: 10, top: "50%", transform: "translateY(-50%)",
              pointerEvents: "none", color: "var(--c-dim)",
            }}
          />
        </div>
      )}
    </Field>
  );
}
