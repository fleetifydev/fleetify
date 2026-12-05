import type { SessionStatus } from "@/types/session";

/** Where a session stands, as Fleet's root tree shows it. A pending
 *  permission or question counts as `needs` even before the backend flips the
 *  status; a streaming session counts as `working`. */
export type NodeState = "needs" | "failed" | "working" | "done";

/** How much a state asks of the user: 0 first. Failed sits with `needs`, so an
 *  error is flagged as loudly as a question. */
export const STATE_RANK: Record<NodeState, number> = { needs: 0, failed: 0, working: 1, done: 2 };

export function nodeState(status: SessionStatus, hasPending: boolean, isStreaming: boolean): NodeState {
  if (status === "waiting" || hasPending) return "needs";
  if (status === "error") return "failed";
  if (status === "running" || status === "starting" || isStreaming) return "working";
  return "done";
}

export interface TreeSession {
  id: string;
  project: string;
  state: NodeState;
  /** The session that started this one (session.parent_id), if any. */
  parentId: string | null;
  /** When the session was created, epoch millis. A stable sort key: ordering by
   *  last activity reshuffled cards every few seconds as sessions ticked. */
  createdAt: number;
}

export interface TreeRow {
  id: string;
  state: NodeState;
  /** 0 hangs off the project's trunk; 1 and deeper hang off the row above it
   *  that started it. */
  depth: number;
  /** The row this one branches from (depth > 0). */
  parent: string | null;
}

export interface TreeColumn {
  /** This stack's own id, and the key every part of the map is drawn under. It is the project's name, unless
   *  the project was too tall for the view and spilled into further stacks: then `project#2`, `project#3`. */
  project: string;
  /** The project this stack belongs to. Every stack of one project shares it; use it for anything the user
   *  reads or acts on (the label, the fold, what counts as "this project"), never for geometry. */
  name: string;
  /** The stack that carries the project's label. A spill stack has none; its cards simply go on. */
  lead: boolean;
  /** The project's last stack, where its finished sessions fold (or the row that hides them again). */
  tail: boolean;
  rows: TreeRow[];
  /** Finished sessions folded into one "N done" row (0 when shown). */
  doneFolded: number;
}


/** Turn sessions into one column per project. Inside a column, what needs the
 *  user comes first, then what is working, then what is done; a session that
 *  another one started sits right under it, one step in. Finished sessions fold
 *  into a count unless `expanded` holds the project. Columns are ordered by
 *  how much they need the user. */
export function buildColumns(sessions: TreeSession[], expanded: ReadonlySet<string> = new Set()): TreeColumn[] {
  const byProject = new Map<string, TreeSession[]>();
  for (const s of sessions) {
    const list = byProject.get(s.project);
    if (list) list.push(s); else byProject.set(s.project, [s]);
  }
  const cols: (TreeColumn & { key: number[] })[] = [];
  for (const [project, list] of byProject) {
    // the order sessions started in, never their state: a change of state moves nothing, a new one joins at the end
    const sorted = [...list].sort((a, b) => a.createdAt - b.createdAt || a.id.localeCompare(b.id));
    const ids = new Set(sorted.map(s => s.id));
    const children = new Map<string, TreeSession[]>();
    for (const s of sorted) if (s.parentId && ids.has(s.parentId)) {
      const c = children.get(s.parentId);
      if (c) c.push(s); else children.set(s.parentId, [s]);
    }
    const live = sorted.filter(s => s.state !== "done");
    const fold = !expanded.has(project) && live.length > 0;
    const rows: TreeRow[] = [];
    let folded = 0;
    const visit = (s: TreeSession, depth: number, parent: string | null, guard: Set<string>) => {
      if (guard.has(s.id)) return;
      guard.add(s.id);
      // a finished leaf folds away; a finished parent with live children stays, it holds them
      const kids = children.get(s.id) ?? [];
      const liveKids = kids.some(k => k.state !== "done");
      if (fold && s.state === "done" && !liveKids) { folded += 1 + countDone(kids, children, guard); return; }
      rows.push({ id: s.id, state: s.state, depth, parent });
      for (const k of kids) visit(k, depth + 1, s.id, guard);
    };
    const guard = new Set<string>();
    for (const s of sorted) if (!s.parentId || !ids.has(s.parentId)) visit(s, 0, null, guard);
    // a cycle in parent_id would leave sessions unvisited: show them at the top level
    for (const s of sorted) if (!guard.has(s.id)) visit(s, 0, null, guard);
    cols.push({ project, name: project, lead: true, tail: true, rows, doneFolded: folded, key: [Math.min(...list.map(s => s.createdAt))] });
  }
  // projects in the order they started, so the map keeps its shape: what needs the user is shown by colour and the camera, not by moving it
  cols.sort((a, b) => a.key[0]! - b.key[0]! || a.project.localeCompare(b.project));
  return cols.map(({ project, name, lead, tail, rows, doneFolded }) => ({ project, name, lead, tail, rows, doneFolded }));
}

/** The same columns with every row at the top level: a session another one started keeps its place right under
 *  it, at the same indent, on the project's own line. For a look that keeps a project's cards on one edge (the
 *  card says who started it). */
export function flatColumns(cols: TreeColumn[]): TreeColumn[] {
  return cols.map(c => ({ ...c, rows: c.rows.map(r => (r.depth || r.parent ? { ...r, depth: 0, parent: null } : r)) }));
}

/** A busy project spills into further stacks, so the fleet spreads over the page instead of running down one
 *  side of it. No stack holds more cards than the view can show (`maxRows`), nor, once there are a few, more
 *  than half the fleet: one project of seven sessions becomes two stacks, one each side of the hub, rather
 *  than one long column with the other half of the page empty. The split falls between families — a session
 *  that another one started stays with it — the first stack keeps the project's label and the last one its
 *  folded count. Every stack is a column of its own from here on, with its own line in from the hub. */
export function spillColumns(cols: TreeColumn[], maxRows: number): TreeColumn[] {
  if (!(maxRows > 0)) return cols;
  const total = cols.reduce((a, c) => a + c.rows.length, 0);
  const cap = Math.min(maxRows, Math.max(4, Math.ceil(total / 2)));
  const out: TreeColumn[] = [];
  for (const c of cols) {
    if (c.rows.length <= cap) { out.push(c); continue; }
    const fam: TreeRow[][] = [];
    for (const r of c.rows) { if (r.depth === 0 || !fam.length) fam.push([r]); else fam[fam.length - 1]!.push(r); }
    const stacks = Math.min(fam.length, Math.ceil(c.rows.length / cap));
    const per = Math.ceil(fam.length / stacks);
    for (let k = 0, taken = 0; k < stacks && taken < fam.length; k++, taken += per) {
      const rows = fam.slice(taken, taken + per).flat();
      if (!rows.length) continue;
      const last = taken + per >= fam.length;
      out.push({ project: k ? `${c.project}#${k + 1}` : c.project, name: c.name, lead: k === 0, tail: last, rows, doneFolded: last ? c.doneFolded : 0 });
    }
  }
  return out;
}

/** How many cards one stack may hold before a busy project spills into another, for a fleet of `total` cards
 *  shown in a view of `W`×`H` px. A stack is cut to what the view holds at the zoom the whole fleet will be
 *  shown at, not at full size: a big fleet is shown zoomed out, where the view holds twice the rows, and cutting
 *  it at full size made many short stacks that could only line up as a wide, low band across the middle of the
 *  page. This tries the fleet as 2, 4, 6… columns of cards and keeps the count that shows it largest. */
export function stackRows(total: number, W: number, H: number, card = TREE.card): number {
  const rowH = card + TREE.rowGap, HEAD = 44, HUB_W = 170;
  let best = Math.max(4, Math.ceil(total / 2)), bestZ = 0;
  for (let c = 2; c <= 12; c += 2) {
    const rows = Math.ceil(total / c), perSide = c / 2;
    const w = 2 * (TREE.pad + perSide * COL_W + (perSide - 1) * TREE.colGap + TREE.rootGap) + HUB_W;
    const h = 2 * TREE.pad + (c > 2 ? 2 * TREE.band : 0) + HEAD + rows * rowH;
    const z = Math.min(1.25, W / w, H / h);
    // more columns win when they show the fleet about as large: shorter stacks pack into even columns, where a
    // tall one sets the height of the whole map. A fleet already shown at full size keeps its fewer columns.
    if (z > bestZ * 1.02 || (z >= bestZ * 0.98 && z < 1.25)) { bestZ = Math.max(bestZ, z); best = Math.max(4, rows); }
  }
  return best;
}

function countDone(kids: TreeSession[], children: Map<string, TreeSession[]>, guard: Set<string>): number {
  let n = 0;
  for (const k of kids) { if (guard.has(k.id)) continue; guard.add(k.id); n += 1 + countDone(children.get(k.id) ?? [], children, guard); }
  return n;
}

export interface Box { w: number; h: number }

export type Side = "left" | "right";

export interface BranchInput {
  /** Width and height the tree may use, px. */
  W: number;
  H: number;
  hub: Box;
  /** A closed card's height, px, which every estimate reads; `TREE.card` when not given. */
  card?: number;
  /** Where each stack stood the last time the map was laid out: that output's `sides` and `cols`. A stack the map
   *  has placed before keeps its side and its column, and only a new one is dealt, to the shortest column, so a
   *  session that starts, finishes or comes along moves nothing else on the map. The map is dealt afresh only
   *  when keeping would show it clearly smaller than a fresh deal would (a much larger fleet, another view).
   *  Its `reach` and `hub` hold the rest still the same way: the columns keep the height they were spread to and
   *  the hub its place, so one column that grows or shrinks does not slide every card on the map. */
  keep?: Pick<BranchOutput, "sides" | "cols"> & Partial<Pick<BranchOutput, "reach" | "hub">>;
  /** One stack of cards each, keyed by `TreeColumn.project`: the sides are balanced by their closed heights. */
  columns: { project: string; head: Box; rows: { id: string; depth: number; box: Box }[]; fold?: Box }[];
}

export interface Placed { x: number; y: number; w: number; h: number }

export interface BranchOutput {
  hub: Placed;
  heads: Record<string, Placed>;
  rows: Record<string, Placed>;
  folds: Record<string, Placed>;
  /** Which side of the hub each project branches to. */
  sides: Record<string, Side>;
  /** Which column of its side each project stands in, 0 nearest the hub: a side taller than the view wraps
   *  into more columns, outward, so the map grows sideways instead of far down. */
  cols: Record<string, number>;
  /** For a project past the first column: the x of the gap between its column and the one inside it, where
   *  its line can come down without passing behind the cards of the inner column. */
  gutters: Record<string, number>;
  /** The y of the clear band above every column, where lines to the outer columns cross over. */
  band: number;
  /** The y of the clear band below every column: a line to an outer column below the hub crosses there. */
  bandBottom: number;
  /** The height the columns were spread to fill, px (`keep` holds it). */
  reach: number;
  width: number;
  height: number;
}

/** Spacing of the tree, px. */
/** Room one column of cards takes across, px: the card and the lane its line runs down. */
const COL_W = 370;

export const TREE = { rootGap: 120, projGap: 34, headGap: 12, rowGap: 10, branch: 30, indent: 22, pad: 16, colGap: 72, band: 30, maxGap: 170, card: 82 };

/** Lay the tree out from the middle: Fleetify's hub in the centre, projects
 *  branching to its left and right, each project's sessions hanging off its
 *  trunk and growing outward, a session started by another one step further
 *  out under it. Projects alternate sides by height, so both sides stay even,
 *  and the most urgent project sits at the top of the first side. The hub sits
 *  near the top and never moves with the branches, so the tree stays still. */
export function layoutBranches(input: BranchInput): BranchOutput {
  const { pad, rootGap, projGap, headGap, rowGap, branch, indent } = TREE;
  const { hub } = input;
  const heightOf = (c: BranchInput["columns"][number]) =>
    c.head.h + (c.rows.length || c.fold ? headGap : 0) + c.rows.reduce((a, r) => a + r.box.h + rowGap, 0) + (c.fold ? c.fold.h + rowGap : 0) - (c.rows.length || c.fold ? rowGap : 0);
  const widthOf = (c: BranchInput["columns"][number]) =>
    Math.max(c.head.w, c.fold ? branch + c.fold.w : 0, ...c.rows.map(r => branch + r.depth * indent + r.box.w));
  const sides: Record<string, Side> = {};
  const { colGap } = TREE;
  const CARD_H = input.card ?? TREE.card;
  /** A project's height with every card closed. Everything that decides where things go reads this and never a
   *  card's real height, so opening, growing or hovering a card never moves anything but the cards under it. */
  const est = (c: BranchInput["columns"][number]) => c.head.h + headGap + c.rows.length * (CARD_H + rowGap) + (c.fold ? 34 : 0);
  type Item = { c: BranchInput["columns"][number]; h: number; i: number; e: number };
  type Col = { items: Item[]; w: number; h: number; e: number };
  const colOf = (items: Item[]): Col => ({
    items, w: Math.max(0, ...items.map(it => widthOf(it.c))),
    e: items.reduce((a, it, i) => a + it.e + (i ? projGap : 0), 0),
    h: items.reduce((a, it, i) => a + it.h + (i ? projGap : 0), 0),
  });
  const byHeight = input.columns.map((c, i) => ({ c, i, e: est(c), h: heightOf(c) })).sort((a, b) => b.e - a.e || a.i - b.i);
  /** The fleet dealt into `n` columns a side, tallest project first, each to whichever column is shortest so far
   *  (on a tie the inner one, left before right). With one column a side that is the two sides balanced by
   *  height; with more, the columns come out about as tall as each other, where cutting each side's projects in
   *  the order they started left one column long and the next one short, a heap beside a gap. Within a column
   *  projects keep the order they started in, and a side's columns run outward from the one holding its
   *  earliest project. Heights are the closed estimates, which change only when sessions come or go, so no
   *  project moves to another column or side as cards open. */
  const deal = (n: number) => {
    const bins = Array.from({ length: 2 * n }, (_, b) => ({ side: (b % 2 ? "right" : "left") as Side, used: 0, items: [] as Item[] }));
    for (const it of byHeight) {
      let to = bins[0]!;
      for (const b of bins) if (b.used < to.used) to = b;
      to.used += it.e + (to.items.length ? projGap : 0);
      to.items.push(it);
    }
    const cs: Record<Side, Col[]> = { left: [], right: [] };
    for (const b of bins) if (b.items.length) cs[b.side].push(colOf(b.items.sort((x, y) => x.i - y.i)));
    for (const sd of ["left", "right"] as Side[]) cs[sd].sort((x, y) => x.items[0]!.i - y.items[0]!.i);
    return cs;
  };
  // Each side may wrap into columns, outward. How many is chosen for the map to show as large as the view
  // allows; among the counts that do about as well, the one whose columns come out most alike wins, then the
  // one shaped most like the view.
  // the view's own shape, to lay the map out like the page it has to fill
  const viewAspect = input.W / Math.max(200, input.H);
  const rate = (cs: Record<Side, Col[]>) => {
    const nCols = Math.max(cs.left.length, cs.right.length);
    const wEst = 2 * (pad + nCols * COL_W + (nCols - 1) * colGap + rootGap) + hub.w;
    const all = [...cs.left, ...cs.right].map(col => col.e);
    const hEst = pad * 2 + (nCols > 1 ? TREE.band : 0) + Math.max(...all, hub.h + 40);
    // how large the map can show: size comes first
    const score = Math.min(1, input.W / wEst, Math.max(200, input.H) / hEst);
    // how near the map's own shape is to the view's (1 is the same shape), and how alike its columns are
    // (1 is every column the same height): between layouts that show about as large, the even one wins, then
    // the one shaped like the window, so a big fleet reads as a grid and fills the page instead of piling up
    const aspect = wEst / hEst;
    const fit = Math.min(aspect, viewAspect) / Math.max(aspect, viewAspect);
    const even = all.length ? all.reduce((a, e) => a + e, 0) / all.length / Math.max(...all) : 1;
    return { cs, score, fit, even, w: wEst };
  };
  const cands: ReturnType<typeof rate>[] = [];
  for (let n = 1; n <= 8; n++) {
    const cs = deal(n);
    if (n > 1 && Math.max(cs.left.length, cs.right.length) < n) break;
    cands.push(rate(cs));
  }
  const most = Math.max(...cands.map(c => c.score));
  let pick = cands.find(c => c.score === most)!;
  for (const c of cands) if (c.score >= most * 0.95 && (c.even > pick.even + 0.04 || (Math.abs(c.even - pick.even) <= 0.04 && c.fit > pick.fit))) pick = c;
  // The map as it stood: every stack it has placed before where it was, a new one in the shortest column (on a
  // tie the inner one, left before right), a column emptied out closed up. A fresh deal reshuffles the whole map
  // when one project gains or loses a card, so it is taken only when it shows the map clearly larger.
  if (input.keep) {
    const { sides: ks, cols: kc } = input.keep;
    const known = new Set(byHeight.filter(it => ks[it.c.project] && kc[it.c.project] !== undefined).map(it => it.c.project));
    if (known.size) {
      const n = 1 + Math.max(...[...known].map(p => kc[p]!));
      const bins = Array.from({ length: 2 * n }, (_, b) => ({ side: (b % 2 ? "right" : "left") as Side, k: b >> 1, used: 0, items: [] as Item[] }));
      const put = (b: (typeof bins)[number], it: Item) => { b.used += it.e + (b.items.length ? projGap : 0); b.items.push(it); };
      for (const it of byHeight) if (known.has(it.c.project)) put(bins.find(b => b.side === ks[it.c.project] && b.k === kc[it.c.project])!, it);
      for (const it of byHeight) if (!known.has(it.c.project)) { let to = bins[0]!; for (const b of bins) if (b.used < to.used) to = b; put(to, it); }
      const cs: Record<Side, Col[]> = { left: [], right: [] };
      for (const b of bins) if (b.items.length) cs[b.side].push(colOf(b.items.sort((x, y) => x.i - y.i)));
      const held = rate(cs);
      if (held.score >= pick.score * 0.85) pick = held;
    }
  }
  const colsOf = pick.cs, bestW = pick.w;
  for (const sd of ["left", "right"] as Side[]) for (const col of colsOf[sd]) for (const it of col.items) sides[it.c.project] = sd;
  const sideW = (s: Side) => colsOf[s].reduce((a, col, i) => a + col.w + (i ? colGap : 0), 0);
  const wrapped = colsOf.left.length > 1 || colsOf.right.length > 1;
  const reach = Math.max(sideW("left"), sideW("right"));
  const width = Math.max(input.W, 2 * (pad + reach + rootGap) + hub.w);
  const hubX = width / 2 - hub.w / 2;
  // balanced on the hub: the hub sits at the middle of the tallest column, and every column is centred on it,
  // so the map spreads evenly above and below it instead of hanging down from the top. Both read the columns'
  // closed sizes, so a card that opens, closes or fills in never moves the hub or a column's start: it only
  // moves the cards under it. With outer columns, clear bands run above and below them all, for the lines
  // that cross over to them.
  const top = pad + (wrapped ? TREE.band : 0);
  const maxEst = Math.max(0, ...(["left", "right"] as Side[]).flatMap(sd => colsOf[sd].map(col => col.e)));
  // Every column reaches the same height, and that height is the room the view gives: the gaps between a
  // column's projects open up until it does. Only the gaps BETWEEN projects grow — a project stays one block —
  // and never past `maxGap`, so a small fleet keeps its shape instead of being pulled apart across the page.
  // A column holding a single project cannot spread, so it stays centred on the hub.
  const usable = Math.max(200, input.H) - 2 * pad - (wrapped ? 2 * TREE.band : 0);
  // near enough to the zoom the map will be shown at: one that has to be zoomed out has that much more room
  // of its own to fill, so the columns spread by what the viewer will really see, not by raw pixels
  const zEst = Math.max(0.3, Math.min(1.25, (input.W - 48) / bestW, usable / Math.max(1, maxEst)));
  const fresh = Math.max(maxEst, usable / zEst), kr = input.keep?.reach;
  // the height the columns were spread to before, while every column still fits in it and the view would ask for
  // about the same: a column that changes then moves only its own projects, and the rest of the map stays put
  const reachFor = kr && maxEst <= kr && fresh >= kr * 0.8 && fresh <= kr * 1.25 ? kr : fresh;
  const gapIn = (col: { items: unknown[]; e: number }) => {
    const n = col.items.length - 1;
    return n < 1 ? projGap : Math.min(TREE.maxGap, Math.max(projGap, projGap + (reachFor - col.e) / n));
  };
  /** a column's height once its gaps have opened up */
  const spanOf = (col: { items: unknown[]; e: number }) => col.e + (gapIn(col) - projGap) * Math.max(0, col.items.length - 1);
  const maxSpan = Math.max(0, ...(["left", "right"] as Side[]).flatMap(sd => colsOf[sd].map(spanOf)));
  const hubCY = top + Math.max(maxSpan / 2, 40 + hub.h / 2 - (top - pad));
  const out: BranchOutput = { hub: { x: hubX, y: hubCY - hub.h / 2, w: hub.w, h: hub.h }, heads: {}, rows: {}, folds: {}, sides, cols: {}, gutters: {}, band: pad + TREE.band / 2, bandBottom: 0, reach: reachFor, width, height: 0 };
  let bottom = out.hub.y + hub.h;
  for (const side of ["left", "right"] as Side[]) {
    const edge = side === "left" ? hubX - rootGap : hubX + hub.w + rootGap;
    let off = 0;
    colsOf[side].forEach((col, k) => {
      const at = (o: number, w: number) => (side === "left" ? edge - off - o - w : edge + off + o);
      const gap = gapIn(col);
      let y = Math.max(top, hubCY - spanOf(col) / 2);
      for (const { c, h } of col.items) {
        out.cols[c.project] = k;
        if (k > 0) out.gutters[c.project] = side === "left" ? edge - off + colGap / 2 : edge + off - colGap / 2;
        out.heads[c.project] = { x: at(0, c.head.w), y, w: c.head.w, h: c.head.h };
        let ry = y + c.head.h + headGap;
        for (const r of c.rows) {
          out.rows[r.id] = { x: at(branch + r.depth * indent, r.box.w), y: ry, w: r.box.w, h: r.box.h };
          ry += r.box.h + rowGap;
        }
        if (c.fold) out.folds[c.project] = { x: at(branch, c.fold.w), y: ry, w: c.fold.w, h: c.fold.h };
        y += h + gap;
      }
      bottom = Math.max(bottom, y - gap);
      off += col.w + colGap;
    });
  }
  out.bandBottom = bottom + TREE.band / 2;
  out.height = bottom + pad + (wrapped ? TREE.band : 0);
  // The hub holds its place: everything moves with it to where it stood. Otherwise a column that grows pushes
  // the hub down by half a card to keep it in the middle, and every other column, centred on the hub, with it;
  // held, the column grows up and down about the hub and nothing else moves. Anything above or left of the map's
  // first corner then stands at negative coordinates, which the stage and its lines draw all the same.
  const kh = input.keep?.hub;
  const dx = kh ? kh.x + kh.w / 2 - (out.hub.x + out.hub.w / 2) : 0, dy = kh ? kh.y + kh.h / 2 - (out.hub.y + out.hub.h / 2) : 0;
  if (dx || dy) {
    const mv = (b: Placed) => { b.x += dx; b.y += dy; };
    mv(out.hub);
    for (const set of [out.heads, out.rows, out.folds]) Object.values(set).forEach(mv);
    for (const k of Object.keys(out.gutters)) out.gutters[k]! += dx;
    out.band += dy; out.bandBottom += dy; out.width += dx; out.height += dy;
  }
  return out;
}
