/**
 * Marking up the browser panel's page, as Claude's pen / rectangle / text
 * tools do: the page is frozen into a screenshot (the shell's
 * `browser_embed_snapshot`), shown in place of the live page, and the marks
 * are drawn over it. `exportMarked` flattens the frame and the marks into one
 * PNG at the screenshot's own resolution, for the chat or the Downloads
 * folder. Nothing is drawn into the site itself.
 */
import { useEffect, useRef, useState } from "react";

export type MarkTool = "pen" | "rect" | "text";
/** Coordinates are fractions of the frame (0–1), so a mark survives a resize and exports at full size. */
export type Mark =
  | { kind: "pen"; pts: [number, number][] }
  | { kind: "rect"; x: number; y: number; w: number; h: number }
  | { kind: "text"; x: number; y: number; text: string };

const INK = "#ff3b30";
/** Line width and text size as fractions of the frame's width, so they look the same on export. */
const LINE = 3 / 800;
const TEXT = 16 / 800;

function draw(ctx: CanvasRenderingContext2D, marks: Mark[], w: number, h: number) {
  ctx.clearRect(0, 0, w, h);
  ctx.lineJoin = "round"; ctx.lineCap = "round";
  ctx.strokeStyle = INK; ctx.fillStyle = INK;
  ctx.lineWidth = Math.max(2, LINE * w);
  for (const m of marks) {
    if (m.kind === "pen" && m.pts.length) {
      ctx.beginPath();
      m.pts.forEach(([x, y], i) => (i ? ctx.lineTo(x * w, y * h) : ctx.moveTo(x * w, y * h)));
      ctx.stroke();
    } else if (m.kind === "rect") {
      const r = Math.max(4, ctx.lineWidth * 1.5);
      const x = m.x * w, y = m.y * h, rw = m.w * w, rh = m.h * h;
      ctx.beginPath();
      if (typeof ctx.roundRect === "function") ctx.roundRect(Math.min(x, x + rw), Math.min(y, y + rh), Math.abs(rw), Math.abs(rh), r);
      else ctx.rect(Math.min(x, x + rw), Math.min(y, y + rh), Math.abs(rw), Math.abs(rh));
      ctx.stroke();
    } else if (m.kind === "text") {
      const size = Math.max(12, TEXT * w);
      ctx.font = `600 ${size}px -apple-system, BlinkMacSystemFont, "SF Pro Text", sans-serif`;
      ctx.textBaseline = "top";
      // a white halo, so the words read on any page
      ctx.lineWidth = Math.max(3, size / 4); ctx.strokeStyle = "rgba(255,255,255,0.92)";
      ctx.strokeText(m.text, m.x * w, m.y * h);
      ctx.fillText(m.text, m.x * w, m.y * h);
      ctx.strokeStyle = INK; ctx.lineWidth = Math.max(2, LINE * w);
    }
  }
}

/** The frame and its marks as one PNG data URL, at the frame's own size. */
export async function exportMarked(frame: string, marks: Mark[]): Promise<string> {
  const img = new Image();
  img.src = frame;
  await img.decode();
  const c = document.createElement("canvas");
  c.width = img.naturalWidth; c.height = img.naturalHeight;
  const ctx = c.getContext("2d")!;
  ctx.drawImage(img, 0, 0);
  const layer = document.createElement("canvas");
  layer.width = c.width; layer.height = c.height;
  draw(layer.getContext("2d")!, marks, c.width, c.height);
  ctx.drawImage(layer, 0, 0);
  return c.toDataURL("image/png");
}

export function AnnotateLayer({ frame, tool, marks, onMarks }: {
  frame: string; tool: MarkTool; marks: Mark[]; onMarks: (m: Mark[]) => void;
}) {
  const box = useRef<HTMLDivElement>(null);
  const canvas = useRef<HTMLCanvasElement>(null);
  const [drawing, setDrawing] = useState<Mark | null>(null);
  const [typing, setTyping] = useState<{ x: number; y: number; text: string } | null>(null);

  // paint the marks (and the one being drawn) at the screen's pixel density
  useEffect(() => {
    const el = box.current, cv = canvas.current;
    if (!el || !cv) return;
    const paint = () => {
      const dpr = window.devicePixelRatio || 1;
      const r = el.getBoundingClientRect();
      cv.width = Math.round(r.width * dpr); cv.height = Math.round(r.height * dpr);
      draw(cv.getContext("2d")!, drawing ? [...marks, drawing] : marks, cv.width, cv.height);
    };
    paint();
    const ro = new ResizeObserver(paint);
    ro.observe(el);
    return () => ro.disconnect();
  }, [marks, drawing]);

  const at = (e: React.PointerEvent): [number, number] => {
    const r = box.current!.getBoundingClientRect();
    return [Math.min(1, Math.max(0, (e.clientX - r.left) / r.width)), Math.min(1, Math.max(0, (e.clientY - r.top) / r.height))];
  };
  const commitText = () => {
    if (typing && typing.text.trim()) onMarks([...marks, { kind: "text", x: typing.x, y: typing.y, text: typing.text.trim() }]);
    setTyping(null);
  };

  return (
    <div ref={box} className={`bw-mark is-${tool}`}
      onPointerDown={e => {
        if (e.button !== 0) return;
        const [x, y] = at(e);
        if (tool === "text") { commitText(); setTyping({ x, y, text: "" }); return; }
        (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
        setDrawing(tool === "pen" ? { kind: "pen", pts: [[x, y]] } : { kind: "rect", x, y, w: 0, h: 0 });
      }}
      // the mousedown after that pointerdown would move the focus to the layer, blurring the field it just opened,
      // whose blur commits it empty: the Text tool could never place a word
      onMouseDown={e => { if (tool === "text" && e.target === e.currentTarget) e.preventDefault(); }}
      onPointerMove={e => {
        if (!drawing) return;
        const [x, y] = at(e);
        setDrawing(d => (!d ? d : d.kind === "pen" ? { ...d, pts: [...d.pts, [x, y]] } : d.kind === "rect" ? { ...d, w: x - d.x, h: y - d.y } : d));
      }}
      onPointerUp={() => {
        if (!drawing) return;
        const keep = drawing.kind === "pen" ? drawing.pts.length > 1 : drawing.kind === "rect" ? Math.abs(drawing.w) > 0.004 && Math.abs(drawing.h) > 0.004 : true;
        if (keep) onMarks([...marks, drawing]);
        setDrawing(null);
      }}>
      <img src={frame} alt="" className="bw-mark__frame" draggable={false} />
      <canvas ref={canvas} className="bw-mark__ink" />
      {typing && (
        <input autoFocus className="bw-mark__text" value={typing.text} placeholder="Type, then press Return"
          style={{ left: `${typing.x * 100}%`, top: `${typing.y * 100}%` }}
          onPointerDown={e => e.stopPropagation()}
          onChange={e => setTyping({ ...typing, text: e.target.value })}
          onKeyDown={e => { if (e.key === "Enter") { e.preventDefault(); commitText(); } else if (e.key === "Escape") { e.stopPropagation(); setTyping(null); } }}
          onBlur={commitText} />
      )}
    </div>
  );
}
