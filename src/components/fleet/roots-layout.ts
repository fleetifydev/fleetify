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
  project: string;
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
    cols.push({ project, rows, doneFolded: folded, key: [Math.min(...list.map(s => s.createdAt))] });
  }
  // projects in the order they started, so the map keeps its shape: what needs the user is shown by colour and the camera, not by moving it
  cols.sort((a, b) => a.key[0]! - b.key[0]! || a.project.localeCompare(b.project));
  return cols.map(({ project, rows, doneFolded }) => ({ project, rows, doneFolded }));
}

/** The same columns with every row at the top level: a session another one started keeps its place right under
 *  it, at the same indent, on the project's own line. For a look that keeps a project's cards on one edge (the
 *  card says who started it). */
export function flatColumns(cols: TreeColumn[]): TreeColumn[] {
  return cols.map(c => ({ ...c, rows: c.rows.map(r => (r.depth || r.parent ? { ...r, depth: 0, parent: null } : r)) }));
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
  /** `weight` balances the sides: give it something that changes only when sessions come or go (their count), so no project crosses sides when a card folds or a sub-agent shows */
  columns: { project: string; head: Box; rows: { id: string; depth: number; box: Box }[]; fold?: Box; weight?: number }[];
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
  width: number;
  height: number;
}

/** Spacing of the tree, px. */
export const TREE = { rootGap: 120, projGap: 34, headGap: 12, rowGap: 10, branch: 30, indent: 22, pad: 16, colGap: 72, band: 30 };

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
  const stack: Record<Side, { c: BranchInput["columns"][number]; h: number }[]> = { left: [], right: [] };
  const used: Record<Side, number> = { left: 0, right: 0 };
  // sides are balanced by how many rows a project has, not by their pixel heights,
  // so a card that opens, grows or shows its hover tools never sends a project across
  for (const c of input.columns) {
    const side: Side = used.left <= used.right ? "left" : "right";
    sides[c.project] = side;
    stack[side].push({ c, h: heightOf(c) });
    used[side] += c.weight ?? 1 + c.rows.length + (c.fold ? 1 : 0);
  }
  // each side may wrap into columns, outward. How many is chosen for the map to show as large as the view
  // allows; when more columns do about as well, the wider map wins, since a view is wider than it is tall and
  // a map that runs down out of sight is the one to avoid: a tall single column zooms far out. The
  // choice and who goes where read each project's closed size (by its rows), never a card that opened or grew,
  // so opening a card never sends a project to another column.
  const { colGap } = TREE;
  const CARD_H = 124, COL_W = 370;
  const est = (c: BranchInput["columns"][number]) => c.head.h + headGap + c.rows.length * (CARD_H + rowGap) + (c.fold ? 34 : 0);
  const pack = (limit: number) => {
    const cs: Record<Side, { items: { c: BranchInput["columns"][number]; h: number }[]; w: number; h: number; e: number }[]> = { left: [], right: [] };
    for (const side of ["left", "right"] as Side[]) for (const it of stack[side]) {
      let col = cs[side][cs[side].length - 1];
      const e = est(it.c);
      if (!col || (col.items.length && col.e + projGap + e > limit)) cs[side].push(col = { items: [], w: 0, h: 0, e: 0 });
      col.e += (col.items.length ? projGap : 0) + e;
      col.h += (col.items.length ? projGap : 0) + it.h;
      col.items.push(it);
      col.w = Math.max(col.w, widthOf(it.c));
    }
    return cs;
  };
  const sideEst = Math.max(...(["left", "right"] as Side[]).map(sd => stack[sd].reduce((a, it, i) => a + est(it.c) + (i ? projGap : 0), 0)), 1);
  let colsOf = pack(Infinity), best = -1;
  const tallest = Math.max(...(["left", "right"] as Side[]).flatMap(sd => stack[sd].map(it => est(it.c))), 1);
  /** the shortest column height that still packs every side into n columns or fewer */
  const limitFor = (n: number) => {
    let lo = tallest, hi = sideEst;
    for (let i = 0; i < 24 && hi - lo > 1; i++) {
      const mid = (lo + hi) / 2, cs = pack(mid);
      if (Math.max(cs.left.length, cs.right.length) <= n) hi = mid; else lo = mid;
    }
    return hi;
  };
  for (let n = 1; n <= 5; n++) {
    const cs = pack(n === 1 ? Infinity : limitFor(n));
    const nCols = Math.max(cs.left.length, cs.right.length);
    if (n > 1 && nCols < n) break;
    const wEst = 2 * (pad + nCols * COL_W + (nCols - 1) * colGap + rootGap) + hub.w;
    const hEst = pad * 2 + (nCols > 1 ? TREE.band : 0) + Math.max(...(["left", "right"] as Side[]).flatMap(sd => cs[sd].map(col => col.e)), hub.h + 40);
    const score = Math.min(1, input.W / wEst, Math.max(200, input.H) / hEst);
    // a map that fits at full size stays as narrow as it is; one that must zoom out takes the wider of two near-equals
    if (score > best * 1.04 || (best < 1 && score >= best * 0.96)) { best = Math.max(best, score); colsOf = cs; }
  }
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
  const hubCY = top + Math.max(maxEst / 2, 40 + hub.h / 2 - (top - pad));
  const out: BranchOutput = { hub: { x: hubX, y: hubCY - hub.h / 2, w: hub.w, h: hub.h }, heads: {}, rows: {}, folds: {}, sides, cols: {}, gutters: {}, band: pad + TREE.band / 2, bandBottom: 0, width, height: 0 };
  let bottom = out.hub.y + hub.h;
  for (const side of ["left", "right"] as Side[]) {
    const edge = side === "left" ? hubX - rootGap : hubX + hub.w + rootGap;
    let off = 0;
    colsOf[side].forEach((col, k) => {
      const at = (o: number, w: number) => (side === "left" ? edge - off - o - w : edge + off + o);
      let y = Math.max(top, hubCY - col.e / 2);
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
        y += h + projGap;
      }
      bottom = Math.max(bottom, y - projGap);
      off += col.w + colGap;
    });
  }
  out.bandBottom = bottom + TREE.band / 2;
  out.height = bottom + pad + (wrapped ? TREE.band : 0);
  return out;
}
