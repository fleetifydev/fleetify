/**
 * A block that opens and closes by easing its height, as macOS disclosure
 * views do: the grid-rows trick (0fr ↔ 1fr) animates to the content's own
 * height without measuring it. The content mounts when first opened and
 * unmounts once the closing ease has finished. Styles: globals.css .ui-collapse.
 */
import { useEffect, useRef, useState } from "react";

const CLOSE_MS = 300;

export function Collapse({ open, children, className }: { open: boolean; children: React.ReactNode; className?: string }) {
  const [mounted, setMounted] = useState(open);
  const [shown, setShown] = useState(open);
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (open) {
      setMounted(true);
      // a moment closed first, so the opening has somewhere to ease from (a timer, not a frame callback:
      // it also runs in a window that is out of view)
      const t = window.setTimeout(() => {
        // have the browser lay out the closed block first: without a style to ease from, it jumps open
        void box.current?.offsetHeight;
        setShown(true);
      }, 20);
      return () => window.clearTimeout(t);
    }
    setShown(false);
    const t = window.setTimeout(() => setMounted(false), CLOSE_MS);
    return () => window.clearTimeout(t);
  }, [open]);
  if (!mounted) return null;
  return (
    <div ref={box} className={`ui-collapse${shown ? " is-open" : ""}${className ? ` ${className}` : ""}`} aria-hidden={!shown}>
      <div className="ui-collapse__inner">{children}</div>
    </div>
  );
}
