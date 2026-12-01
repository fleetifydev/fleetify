import { describe, expect, it } from "vitest";
import { buildColumns, flatColumns, layoutBranches, nodeState, TREE, type BranchInput, type TreeSession } from "../roots-layout";

const s = (id: string, project: string, state: TreeSession["state"], parentId: string | null = null, createdAt = 0): TreeSession =>
  ({ id, project, state, parentId, createdAt });

describe("nodeState", () => {
  it("treats a pending question as needs, whatever the status", () => {
    expect(nodeState("running", true, true)).toBe("needs");
    expect(nodeState("waiting", false, false)).toBe("needs");
  });
  it("flags errors as failed, streaming as working, the rest as done", () => {
    expect(nodeState("error", false, false)).toBe("failed");
    expect(nodeState("idle", false, true)).toBe("working");
    expect(nodeState("idle", false, false)).toBe("done");
  });
});

describe("buildColumns", () => {
  it("keeps a column in the order its sessions started, whatever their state, and folds finished work", () => {
    const [col] = buildColumns([s("d", "api", "done", null, 1), s("w", "api", "working", null, 2), s("n", "api", "needs", null, 3)]);
    expect(col!.rows.map(r => r.id)).toEqual(["w", "n"]);
    expect(col!.doneFolded).toBe(1);
  });

  it("does not reorder a column when a state changes, so nothing jumps", () => {
    const before = buildColumns([s("a", "api", "working", null, 1), s("b", "api", "working", null, 2)])[0]!.rows.map(r => r.id);
    const after = buildColumns([s("a", "api", "working", null, 1), s("b", "api", "needs", null, 2)])[0]!.rows.map(r => r.id);
    expect(after).toEqual(before);
  });

  it("shows finished work when the project is expanded or has nothing live", () => {
    expect(buildColumns([s("d", "api", "done", null, 1), s("w", "api", "working", null, 2)], new Set(["api"]))[0]!.rows.map(r => r.id)).toEqual(["d", "w"]);
    expect(buildColumns([s("d", "blog", "done")])[0]!.rows.map(r => r.id)).toEqual(["d"]);
  });

  it("hangs a started session under the session that started it", () => {
    const [col] = buildColumns([s("child", "api", "working", "par", 2), s("par", "api", "needs", null, 1), s("other", "api", "working", null, 3)]);
    expect(col!.rows).toEqual([
      { id: "par", state: "needs", depth: 0, parent: null },
      { id: "child", state: "working", depth: 1, parent: "par" },
      { id: "other", state: "working", depth: 0, parent: null },
    ]);
  });

  it("keeps a finished parent that still holds live work", () => {
    const [col] = buildColumns([s("par", "api", "done"), s("kid", "api", "working", "par")]);
    expect(col!.rows.map(r => [r.id, r.depth])).toEqual([["par", 0], ["kid", 1]]);
  });

  it("survives a parent_id cycle", () => {
    const [col] = buildColumns([s("a", "api", "working", "b"), s("b", "api", "working", "a")]);
    expect(col!.rows.map(r => r.id).sort()).toEqual(["a", "b"]);
  });

  it("keeps projects in the order they started, whatever needs the user", () => {
    expect(buildColumns([s("x", "docs", "done", null, 1), s("y", "web", "working", null, 2), s("z", "api", "failed", null, 3)]).map(c => c.project)).toEqual(["docs", "web", "api"]);
  });
});

describe("flatColumns", () => {
  it("keeps a started session right under the one that started it, on the same edge", () => {
    const [col] = flatColumns(buildColumns([s("child", "api", "working", "par", 2), s("par", "api", "needs", null, 1), s("other", "api", "working", null, 3)]));
    expect(col!.rows).toEqual([
      { id: "par", state: "needs", depth: 0, parent: null },
      { id: "child", state: "working", depth: 0, parent: null },
      { id: "other", state: "working", depth: 0, parent: null },
    ]);
  });

  it("so every card of a project is laid at the same x", () => {
    const cols = flatColumns(buildColumns([s("par", "api", "needs", null, 1), s("kid", "api", "working", "par", 2), s("grand", "api", "working", "kid", 3)]));
    const box = { w: 330, h: 70 };
    const lay = (cs: typeof cols) => layoutBranches({ W: 1600, H: 900, hub: { w: 200, h: 60 },
      columns: cs.map(c => ({ project: c.project, head: { w: 120, h: 20 }, rows: c.rows.map(r => ({ id: r.id, depth: r.depth, box })) })) });
    const xs = (o: ReturnType<typeof lay>) => new Set(["par", "kid", "grand"].map(id => o.rows[id]!.x));
    expect([...xs(lay(cols))].every(Number.isFinite)).toBe(true);
    expect(xs(lay(cols)).size).toBe(1);
    // nested, each steps in under the one that started it
    expect(xs(lay(buildColumns([s("par", "api", "needs", null, 1), s("kid", "api", "working", "par", 2), s("grand", "api", "working", "kid", 3)]))).size).toBe(3);
  });
});

describe("layoutBranches", () => {
  const box = (w: number, h: number) => ({ w, h });
  const input: BranchInput = {
    W: 1200, H: 800, hub: box(280, 300),
    columns: [
      { project: "client-api", head: box(90, 26), rows: [{ id: "refund", depth: 0, box: box(270, 170) }, { id: "second", depth: 1, box: box(250, 110) }], fold: box(80, 24) },
      { project: "pay-sdk", head: box(70, 26), rows: [{ id: "auth", depth: 0, box: box(270, 130) }, { id: "typed", depth: 0, box: box(270, 110) }] },
      { project: "docs-site", head: box(84, 26), rows: [{ id: "links", depth: 0, box: box(270, 110) }] },
    ],
  };
  const out = layoutBranches(input);
  const hub = out.hub;

  it("keeps a project on its side when its cards change size", () => {
    const grown = layoutBranches({ ...input, columns: input.columns.map(c => c.project === "client-api" ? { ...c, rows: c.rows.map(r => ({ ...r, box: box(400, 900) })) } : c) });
    expect(grown.sides).toEqual(out.sides);
  });

  it("centres the hub and splits projects to both sides in order", () => {
    expect(hub.x + hub.w / 2).toBe(out.width / 2);
    expect(out.sides["client-api"]).toBe("left");
    expect(out.sides["pay-sdk"]).toBe("right");
    // docs-site goes to whichever side is shorter
    expect(out.sides["docs-site"]).toBe("right");
  });

  it("keeps every card off the hub and grows each side outward", () => {
    for (const [id, r] of Object.entries(out.rows)) {
      const side = id === "refund" || id === "second" ? "left" : "right";
      if (side === "left") expect(r.x + r.w).toBeLessThanOrEqual(hub.x - TREE.rootGap);
      else expect(r.x).toBeGreaterThanOrEqual(hub.x + hub.w + TREE.rootGap);
    }
    const p = out.rows.refund!, c = out.rows.second!;
    expect(p.x + p.w - (c.x + c.w)).toBe(TREE.indent);
    expect(c.y).toBe(p.y + p.h + TREE.rowGap);
  });

  it("stacks projects on a side without overlap", () => {
    const typed = out.rows.typed!, docs = out.heads["docs-site"]!;
    expect(typed.y + typed.h).toBeLessThan(docs.y);
    expect(out.height).toBeGreaterThan(out.rows.links!.y + out.rows.links!.h);
  });

  it("keeps the hub and the other side still when a card grows", () => {
    const grown = layoutBranches({ ...input, columns: input.columns.map(c => c.project === "client-api" ? { ...c, rows: c.rows.map(r => r.id === "refund" ? { ...r, box: box(270, 600) } : r) } : c) });
    expect(grown.hub).toEqual(out.hub);
    expect(grown.rows.auth).toEqual(out.rows.auth);
    expect(grown.rows.refund!.y).toBe(out.rows.refund!.y);
    expect(grown.rows.second!.y).toBeGreaterThan(out.rows.second!.y);
  });
});

describe("layoutBranches, wrapping into columns", () => {
  const box = (w: number, h: number) => ({ w, h });
  // eight projects of 3 tall cards each: far more than one column of a 600px view holds
  const columns = Array.from({ length: 8 }, (_, i) => ({
    project: `p${i}`, head: box(90, 26),
    rows: [0, 1, 2].map(j => ({ id: `p${i}r${j}`, depth: 0, box: box(330, 90) })),
  }));
  const out = layoutBranches({ W: 1200, H: 600, hub: box(170, 60), columns });
  const blockOf = (p: string) => {
    const c = columns.find(x => x.project === p)!;
    const bs = [out.heads[p]!, ...c.rows.map(r => out.rows[r.id]!)];
    return { x0: Math.min(...bs.map(b => b.x)), x1: Math.max(...bs.map(b => b.x + b.w)), y0: Math.min(...bs.map(b => b.y)), y1: Math.max(...bs.map(b => b.y + b.h)) };
  };

  it("grows sideways: it wraps, and ends far less tall than one column a side would be", () => {
    expect(Math.max(...Object.values(out.cols))).toBeGreaterThan(0);
    const oneCol = layoutBranches({ W: 100000, H: 100000, hub: box(170, 60), columns });
    expect(Object.values(oneCol.cols).every(k => k === 0)).toBe(true);
    expect(out.height).toBeLessThan(oneCol.height * 0.75);
  });

  it("does not move a project to another column when one of its cards opens", () => {
    const opened = layoutBranches({ W: 1200, H: 600, hub: box(170, 60), columns: columns.map(c => c.project === "p0" ? { ...c, rows: c.rows.map((r, j) => j === 0 ? { ...r, box: box(420, 520) } : r) } : c) });
    expect(opened.cols).toEqual(out.cols);
    expect(opened.sides).toEqual(out.sides);
  });

  it("puts an outer column outside the inner one, with its gutter between them", () => {
    for (const side of ["left", "right"] as const) {
      const ps = columns.map(c => c.project).filter(p => out.sides[p] === side);
      const inner = ps.filter(p => out.cols[p] === 0).map(blockOf), outer = ps.filter(p => (out.cols[p] ?? 0) === 1);
      for (const p of outer) {
        const b = blockOf(p), g = out.gutters[p]!;
        if (side === "right") { for (const i of inner) expect(b.x0).toBeGreaterThan(i.x1); expect(g).toBeGreaterThan(Math.max(...inner.map(i => i.x1))); expect(g).toBeLessThan(b.x0); }
        else { for (const i of inner) expect(b.x1).toBeLessThan(i.x0); expect(g).toBeLessThan(Math.min(...inner.map(i => i.x0))); expect(g).toBeGreaterThan(b.x1); }
      }
    }
  });

  it("keeps a clear band above every column for the lines that cross over", () => {
    for (const c of columns) expect(blockOf(c.project).y0).toBeGreaterThan(out.band);
  });

  it("keeps one column a side when everything fits", () => {
    const small = layoutBranches({ W: 1200, H: 900, hub: box(170, 60), columns: columns.slice(0, 2) });
    expect(Object.values(small.cols).every(k => k === 0)).toBe(true);
    expect(small.gutters).toEqual({});
  });
});

describe("layoutBranches, balanced on the hub", () => {
  const box = (w: number, h: number) => ({ w, h });
  const proj = (p: string, n: number) => ({ project: p, head: box(90, 26), rows: Array.from({ length: n }, (_, j) => ({ id: `${p}${j}`, depth: 0, box: box(340, 124) })) }); // 124: a closed card's height
  // a tall project and a short one: they go to opposite sides
  const input: BranchInput = { W: 1600, H: 2000, hub: box(170, 60), columns: [proj("tall", 6), proj("short", 1)] };
  const out = layoutBranches(input);
  const spanOf = (p: string, n: number) => {
    const bs = [out.heads[p]!, ...Array.from({ length: n }, (_, j) => out.rows[`${p}${j}`]!)];
    return { y0: Math.min(...bs.map(b => b.y)), y1: Math.max(...bs.map(b => b.y + b.h)) };
  };
  const hubMid = out.hub.y + out.hub.h / 2;

  it("sits the hub at the middle of the tallest column", () => {
    const t = spanOf("tall", 6);
    expect(Math.abs((t.y0 + t.y1) / 2 - hubMid)).toBeLessThan(30);
  });

  it("centres a shorter column on the hub instead of hanging it from the top", () => {
    const sh = spanOf("short", 1);
    expect(sh.y0).toBeGreaterThan(spanOf("tall", 6).y0 + 100);
    expect(Math.abs((sh.y0 + sh.y1) / 2 - hubMid)).toBeLessThan(30);
  });

  it("keeps the hub and the columns' starts where they are when a card opens", () => {
    const opened = layoutBranches({ ...input, columns: [{ ...proj("tall", 6), rows: proj("tall", 6).rows.map((r, j) => (j === 2 ? { ...r, box: box(420, 480) } : r)) }, proj("short", 1)] });
    expect(opened.hub).toEqual(out.hub);
    expect(opened.heads.tall).toEqual(out.heads.tall);
    expect(opened.heads.short).toEqual(out.heads.short);
  });

  it("keeps a clear band under every column when it wraps", () => {
    const many = Array.from({ length: 8 }, (_, i) => proj(`p${i}`, 3));
    const w = layoutBranches({ W: 1200, H: 600, hub: box(170, 60), columns: many });
    for (const c of many) for (const r of c.rows) expect(w.rows[r.id]!.y + w.rows[r.id]!.h).toBeLessThan(w.bandBottom);
  });
});
