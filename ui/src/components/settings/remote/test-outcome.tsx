/**
 * What "Test connection" found, under the add/edit dialog's form: the
 * system it reached, or why it couldn't connect with ssh's output under
 * "Details".
 */
import { Check } from "lucide-react";
import type { TestResult } from "@/lib/remote-api";
import { ErrorDetails } from "./error-details";
import { systemLabel } from "./labels";

export function TestOutcome({ result }: { result: TestResult }) {
  const box: React.CSSProperties = { margin: "-8px 0 14px", fontSize: 12, lineHeight: 1.5 };
  if (result.ok) {
    const system = systemLabel(result.probe);
    return (
      <div role="status" style={{ ...box, display: "flex", alignItems: "center", gap: 6, color: "rgb(64,180,120)" }}>
        <Check size={13} aria-hidden />
        {system ? `Connected — ${system}` : "Connected"}
      </div>
    );
  }
  return (
    <div role="status" style={box}>
      <div style={{ color: "var(--c-err)" }}>{result.error.message}</div>
      <ErrorDetails detail={result.error.detail} />
    </div>
  );
}
