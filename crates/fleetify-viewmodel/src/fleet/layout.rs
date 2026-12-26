//! The map's shape: which sessions stand in which column, and where every
//! card goes.
//!
//! [`columns`] turns the sessions into one stack per project, [`spill`] cuts
//! the tall ones, and [`place`] lays the stacks out around the hub, given how
//! large each card is. All are pure functions, and a UI may call [`place`]
//! from its own layout pass.

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::collation::Collation;

/// Where a session stands, as the map shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NodeState {
    /// It waits for the user.
    Needs,
    Failed,
    Working,
    Done,
}

impl NodeState {
    /// The state of a session whose status is `status`. A pending permission
    /// or question counts before the status says so, and so does a turn that
    /// streams.
    pub fn of(status: &str, pending: bool, streaming: bool) -> Self {
        match status {
            "waiting" => Self::Needs,
            _ if pending => Self::Needs,
            "error" => Self::Failed,
            "running" | "starting" => Self::Working,
            _ if streaming => Self::Working,
            _ => Self::Done,
        }
    }

    /// How much it asks of the user, 0 first. A failure is flagged as loudly
    /// as a question.
    pub fn rank(self) -> u8 {
        match self {
            Self::Needs | Self::Failed => 0,
            Self::Working => 1,
            Self::Done => 2,
        }
    }

    /// Whether it calls for the user: it waits or failed.
    pub fn is_urgent(self) -> bool {
        matches!(self, Self::Needs | Self::Failed)
    }
}

/// A session, as far as the map's shape goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeSession {
    pub id: String,
    pub project: String,
    pub state: NodeState,
    /// The session that started this one.
    pub parent: Option<String>,
    /// Unix milliseconds. Sessions are ordered by it, and not by their last
    /// activity, which would move cards every few seconds.
    pub created_at: i64,
}

/// A card's place in its stack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeRow {
    pub id: String,
    pub state: NodeState,
    /// 0 hangs off the project's trunk, 1 and deeper off the row that started
    /// it.
    pub depth: usize,
    pub parent: Option<String>,
}

/// A stack of cards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeColumn {
    /// What the stack is drawn under: the project's name, or `project#2`,
    /// `project#3` for the stacks a tall project spills into.
    pub key: String,
    /// The project. All its stacks share it.
    pub project: String,
    /// Whether it carries the project's label.
    pub lead: bool,
    /// Whether it is the project's last stack, where finished sessions fold.
    pub tail: bool,
    pub rows: Vec<TreeRow>,
    /// How many finished sessions are folded into one row.
    pub folded: usize,
}

/// One column per project, in the order the projects started. Inside one,
/// sessions keep the order they started in, each right under the one that
/// started it. Finished sessions fold into a count, unless `expanded` has the
/// project or none of its sessions is live.
///
/// Nothing here moves when a session's state changes: what needs the user is
/// shown by colour and by the camera.
pub fn columns(
    sessions: &[TreeSession],
    expanded: &HashSet<String>,
    collation: &Collation,
) -> Vec<TreeColumn> {
    let mut projects: Vec<(&str, Vec<&TreeSession>)> = Vec::new();
    let mut place: HashMap<&str, usize> = HashMap::new();
    for session in sessions {
        let at = *place.entry(&session.project).or_insert_with(|| {
            projects.push((&session.project, Vec::new()));
            projects.len() - 1
        });
        projects[at].1.push(session);
    }
    for (_, list) in &mut projects {
        list.sort_by(|a, b| {
            let started = a.created_at.cmp(&b.created_at);
            started.then_with(|| collation.compare(&a.id, &b.id))
        });
    }
    // Sorted, so a project started with its first session.
    projects.sort_by(|(a, list_a), (b, list_b)| {
        let started = list_a[0].created_at.cmp(&list_b[0].created_at);
        started.then_with(|| collation.compare(a, b))
    });
    projects
        .into_iter()
        .map(|(project, list)| column(project, &list, expanded.contains(project)))
        .collect()
}

fn column(project: &str, sorted: &[&TreeSession], expanded: bool) -> TreeColumn {
    let ids: HashSet<&str> = sorted.iter().map(|s| s.id.as_str()).collect();
    let parent_here = |s: &TreeSession| s.parent.as_deref().is_some_and(|p| ids.contains(p));
    let mut children: HashMap<&str, Vec<&TreeSession>> = HashMap::new();
    for session in sorted.iter().filter(|s| parent_here(s)) {
        if let Some(parent) = session.parent.as_deref() {
            children.entry(parent).or_default().push(session);
        }
    }
    let live = sorted.iter().any(|s| s.state != NodeState::Done);
    let mut walk = Walk {
        children,
        fold: !expanded && live,
        seen: HashSet::new(),
        rows: Vec::new(),
        folded: 0,
    };
    for session in sorted.iter().filter(|s| !parent_here(s)) {
        walk.visit(session, 0, None);
    }
    // Sessions that started each other in a circle hang off none: they show at
    // the top level.
    for session in sorted {
        walk.visit(session, 0, None);
    }
    TreeColumn {
        key: project.to_owned(),
        project: project.to_owned(),
        lead: true,
        tail: true,
        rows: walk.rows,
        folded: walk.folded,
    }
}

/// The walk down a project's sessions, each once.
struct Walk<'a> {
    children: HashMap<&'a str, Vec<&'a TreeSession>>,
    fold: bool,
    seen: HashSet<&'a str>,
    rows: Vec<TreeRow>,
    folded: usize,
}

impl<'a> Walk<'a> {
    fn visit(&mut self, session: &'a TreeSession, depth: usize, parent: Option<&str>) {
        if !self.seen.insert(&session.id) {
            return;
        }
        let kids = self.children.get(session.id.as_str()).cloned();
        let kids = kids.unwrap_or_default();
        // A finished parent of live sessions stays: it holds them.
        let holds_live = kids.iter().any(|k| k.state != NodeState::Done);
        if self.fold && session.state == NodeState::Done && !holds_live {
            self.folded += 1 + self.count(&kids);
            return;
        }
        self.rows.push(TreeRow {
            id: session.id.clone(),
            state: session.state,
            depth,
            parent: parent.map(str::to_owned),
        });
        for kid in kids {
            self.visit(kid, depth + 1, Some(&session.id));
        }
    }

    /// How many sessions fold away with their parent.
    fn count(&mut self, kids: &[&'a TreeSession]) -> usize {
        let mut count = 0;
        for kid in kids {
            if self.seen.insert(&kid.id) {
                let below = self.children.get(kid.id.as_str()).cloned();
                count += 1 + self.count(&below.unwrap_or_default());
            }
        }
        count
    }
}

/// The same columns with every row at the top level, for a look that keeps a
/// project's cards on one edge.
pub fn flat(mut columns: Vec<TreeColumn>) -> Vec<TreeColumn> {
    for row in columns.iter_mut().flat_map(|c| &mut c.rows) {
        row.depth = 0;
        row.parent = None;
    }
    columns
}

/// Cuts the columns taller than `max_rows`, or than half the fleet once there
/// are a few, into further stacks. A session stays with the one that started
/// it. The first stack keeps the project's label, the last one its folded
/// count. 0 for `max_rows` cuts nothing.
pub fn spill(columns: Vec<TreeColumn>, max_rows: usize) -> Vec<TreeColumn> {
    if max_rows == 0 {
        return columns;
    }
    let total: usize = columns.iter().map(|c| c.rows.len()).sum();
    let cap = max_rows.min(total.div_ceil(2).max(4));
    let mut out = Vec::with_capacity(columns.len());
    for column in columns {
        if column.rows.len() <= cap {
            out.push(column);
            continue;
        }
        let height = column.rows.len();
        let mut families: Vec<Vec<TreeRow>> = Vec::new();
        for row in column.rows {
            match families.last_mut() {
                Some(family) if row.depth > 0 => family.push(row),
                _ => families.push(vec![row]),
            }
        }
        let stacks = families.len().min(height.div_ceil(cap));
        let per_stack = families.len().div_ceil(stacks);
        let count = families.len().div_ceil(per_stack);
        for (k, stack) in families.chunks(per_stack).enumerate() {
            let last = k + 1 == count;
            out.push(TreeColumn {
                key: match k {
                    0 => column.key.clone(),
                    _ => format!("{}#{}", column.key, k + 1),
                },
                project: column.project.clone(),
                lead: k == 0,
                tail: last,
                rows: stack.concat(),
                folded: if last { column.folded } else { 0 },
            });
        }
    }
    out
}

/// The stacks, by their keys, whose one session is named as its project. The
/// card stands for both, and the project's label isn't drawn.
pub fn merged<'a>(
    columns: &[TreeColumn],
    title_of: impl Fn(&str) -> Option<&'a str>,
) -> HashSet<String> {
    let letters = |name: &str| -> String {
        let name = name.to_lowercase();
        name.chars().filter(char::is_ascii_alphanumeric).collect()
    };
    let is_merged = |column: &&TreeColumn| match &column.rows[..] {
        [row] if column.folded == 0 => {
            title_of(&row.id).is_some_and(|title| letters(title) == letters(&column.project))
        }
        _ => false,
    };
    let merged = columns.iter().filter(is_merged);
    merged.map(|column| column.key.clone()).collect()
}

/// How wide a closed card is on Metro's map in a view `w` wide: it takes the
/// room there is on each side of the hub, within limits.
pub fn card_width(w: f64) -> f64 {
    const ELSE: f64 = gap::ROOT + gap::PAD + gap::BRANCH + gap::INDENT + 6.0;
    ((w - 150.0) / 2.0 - ELSE).clamp(400.0, 440.0).round()
}

/// The tree's spacing, px.
mod gap {
    /// Between the hub and the first column on each side.
    pub const ROOT: f64 = 120.0;
    pub const PROJECT: f64 = 34.0;
    /// The most the space between two projects opens up to.
    pub const PROJECT_MAX: f64 = 170.0;
    pub const HEAD: f64 = 12.0;
    pub const ROW: f64 = 10.0;
    /// From a project's trunk to its cards.
    pub const BRANCH: f64 = 30.0;
    /// One more step in, for a session another one started.
    pub const INDENT: f64 = 22.0;
    pub const PAD: f64 = 16.0;
    pub const COLUMN: f64 = 72.0;
    /// The clear band above and below the columns, for the lines that cross
    /// over to the outer ones.
    pub const BAND: f64 = 30.0;
}

/// What a column of cards takes across: the card and the lane its line runs
/// down.
const COLUMN_W: f64 = 370.0;
/// A closed card's height, unless the look says otherwise.
pub const CARD_H: f64 = 82.0;

/// How many cards one stack may hold, for a fleet of `total` cards in a view
/// `w` by `h`: what the view holds at the zoom the whole fleet is shown at.
/// It tries the fleet as 2, 4, … 12 columns and keeps the count that shows it
/// largest.
pub fn stack_rows(total: usize, w: f64, h: f64, card: f64) -> usize {
    const HEAD: f64 = 44.0;
    const HUB_W: f64 = 170.0;
    let row_h = card + gap::ROW;
    let mut best = total.div_ceil(2).max(4);
    let mut best_zoom = 0.0_f64;
    for columns in (2..=12).step_by(2) {
        let rows = total.div_ceil(columns);
        let side = (columns / 2) as f64;
        let need_w =
            2.0 * (gap::PAD + side * COLUMN_W + (side - 1.0) * gap::COLUMN + gap::ROOT) + HUB_W;
        let bands = if columns > 2 { 2.0 * gap::BAND } else { 0.0 };
        let need_h = 2.0 * gap::PAD + bands + HEAD + rows as f64 * row_h;
        let zoom = (w / need_w).min(h / need_h).min(1.25);
        // More columns win when they show the fleet about as large: shorter
        // stacks pack evenly. A fleet at full size keeps its fewer columns.
        if zoom > best_zoom * 1.02 || (zoom >= best_zoom * 0.98 && zoom < 1.25) {
            best_zoom = best_zoom.max(zoom);
            best = rows.max(4);
        }
    }
    best
}

/// A size, px.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Size {
    pub w: f64,
    pub h: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    Left,
    Right,
}

pub const SIDES: [Side; 2] = [Side::Left, Side::Right];

/// A stack of cards to place.
#[derive(Debug, Clone, PartialEq)]
pub struct Stack {
    /// [`TreeColumn::key`].
    pub key: String,
    pub head: Size,
    pub rows: Vec<StackRow>,
    /// The row that stands for the finished sessions, or hides them again.
    pub fold: Option<Size>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StackRow {
    pub id: String,
    pub depth: usize,
    pub size: Size,
}

/// A part's place in the map.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Placed {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// Where everything stands.
#[derive(Debug, Clone, PartialEq)]
pub struct Placement {
    pub hub: Placed,
    /// The projects' labels, by stack.
    pub heads: BTreeMap<String, Placed>,
    /// The cards, by session.
    pub rows: BTreeMap<String, Placed>,
    /// The folded rows, by stack.
    pub folds: BTreeMap<String, Placed>,
    /// Which side of the hub each stack branches to.
    pub sides: BTreeMap<String, Side>,
    /// Which column of its side each stack stands in, 0 nearest the hub.
    pub columns: BTreeMap<String, usize>,
    /// For a stack past the first column, the x its line comes down at.
    pub gutters: BTreeMap<String, f64>,
    /// The y of the clear bands above and below the columns.
    pub band: f64,
    pub band_bottom: f64,
    /// The height the columns were spread to fill.
    pub reach: f64,
    pub width: f64,
    pub height: f64,
}

/// One stack, measured.
#[derive(Clone, Copy)]
struct Item {
    /// Its place among the stacks given.
    at: usize,
    /// Its real height.
    h: f64,
    /// Its height with every card closed. What goes where is decided by it, so
    /// opening a card moves only the cards under it.
    closed: f64,
}

struct Column {
    items: Vec<Item>,
    w: f64,
    closed: f64,
}

impl Column {
    /// The space between two of its projects, for the column to reach `reach`.
    fn gap(&self, reach: f64) -> f64 {
        match self.items.len().saturating_sub(1) {
            0 => gap::PROJECT,
            gaps => (gap::PROJECT + (reach - self.closed) / gaps as f64)
                .clamp(gap::PROJECT, gap::PROJECT_MAX),
        }
    }

    /// Its height once its gaps have opened up.
    fn span(&self, reach: f64) -> f64 {
        let gaps = self.items.len().saturating_sub(1) as f64;
        self.closed + (self.gap(reach) - gap::PROJECT) * gaps
    }
}

/// The stacks dealt to the two sides, each side's columns outward.
struct Deal {
    sides: [Vec<Column>; 2],
    /// How large the map can show.
    score: f64,
    /// How near its shape is to the view's: 1 is the same.
    fit: f64,
    /// How alike its columns are: 1 is every one the same height.
    even: f64,
    w: f64,
}

/// A column being filled.
struct Bin {
    side: Side,
    column: usize,
    used: f64,
    items: Vec<Item>,
}

impl Bin {
    fn pair_up(per_side: usize) -> Vec<Self> {
        let bin = |b: usize| Self {
            side: SIDES[b % 2],
            column: b / 2,
            used: 0.0,
            items: Vec::new(),
        };
        (0..2 * per_side).map(bin).collect()
    }

    fn put(&mut self, item: Item) {
        let gap = if self.items.is_empty() {
            0.0
        } else {
            gap::PROJECT
        };
        self.used += item.closed + gap;
        self.items.push(item);
    }

    /// The emptiest of `bins`: on a tie the inner one, left before right.
    fn shortest(bins: &mut [Self]) -> Option<&mut Self> {
        bins.iter_mut()
            .reduce(|to, bin| if bin.used < to.used { bin } else { to })
    }
}

/// Lays the map out from the middle: the hub in the centre, the stacks
/// branching to its left and right, each one's sessions growing outward. The
/// sides stay even, a side taller than the view wraps into more columns, and
/// every column is centred on the hub. `w` by `h` is the room the map may use
/// and `card` a closed card's height ([`CARD_H`]).
///
/// `keep` is the last placement. A stack it has keeps its side and column, the
/// hub its place and the columns their reach, so a session that comes or goes
/// moves nothing else. The map is dealt afresh only when that shows it clearly
/// larger.
pub fn place(
    w: f64,
    h: f64,
    hub: Size,
    card: f64,
    stacks: &[Stack],
    keep: Option<&Placement>,
) -> Placement {
    let view_h = h.max(200.0);
    let mut tallest_first: Vec<Item> = stacks
        .iter()
        .enumerate()
        .map(|(at, stack)| Item {
            at,
            h: height_of(stack),
            closed: closed_height(stack, card),
        })
        .collect();
    tallest_first.sort_by(|a, b| b.closed.total_cmp(&a.closed));

    let rate = |bins: Vec<Bin>| rate(bins, stacks, hub, w, view_h);
    let mut deals: Vec<Deal> = Vec::new();
    for per_side in 1..=8 {
        let mut bins = Bin::pair_up(per_side);
        for item in &tallest_first {
            if let Some(bin) = Bin::shortest(&mut bins) {
                bin.put(*item);
            }
        }
        // A side's columns run outward from the one with its earliest project.
        bins.sort_by_key(|bin| bin.items.iter().map(|item| item.at).min());
        let deal = rate(bins);
        if per_side > 1 && deal.sides.iter().all(|side| side.len() < per_side) {
            break;
        }
        deals.push(deal);
    }
    // Size comes first. Among the deals that show about as large, the even one
    // wins, then the one shaped like the view.
    let most = deals.iter().map(|d| d.score).fold(f64::MIN, f64::max);
    let mut pick = deals.iter().position(|d| d.score == most).unwrap_or(0);
    for (at, deal) in deals.iter().enumerate() {
        let best = &deals[pick];
        if deal.score >= most * 0.95
            && (deal.even > best.even + 0.04
                || ((deal.even - best.even).abs() <= 0.04 && deal.fit > best.fit))
        {
            pick = at;
        }
    }
    let mut deal = deals.swap_remove(pick);
    if let Some(held) = keep.and_then(|keep| hold(keep, &tallest_first, stacks)) {
        let held = rate(held);
        if held.score >= deal.score * 0.85 {
            deal = held;
        }
    }
    spread(w, view_h, hub, stacks, &deal, keep)
}

fn height_of(stack: &Stack) -> f64 {
    let any = !stack.rows.is_empty() || stack.fold.is_some();
    let rows = stack
        .rows
        .iter()
        .fold(0.0, |sum, row| sum + row.size.h + gap::ROW);
    stack.head.h
        + if any { gap::HEAD } else { 0.0 }
        + rows
        + stack.fold.map_or(0.0, |fold| fold.h + gap::ROW)
        - if any { gap::ROW } else { 0.0 }
}

fn closed_height(stack: &Stack, card: f64) -> f64 {
    const FOLD: f64 = 34.0;
    let rows = stack.rows.len() as f64;
    let fold = if stack.fold.is_some() { FOLD } else { 0.0 };
    stack.head.h + gap::HEAD + rows * (card + gap::ROW) + fold
}

fn width_of(stack: &Stack) -> f64 {
    let fold = stack.fold.map_or(0.0, |fold| gap::BRANCH + fold.w);
    let row = |row: &StackRow| gap::BRANCH + row.depth as f64 * gap::INDENT + row.size.w;
    let widest = stack.head.w.max(fold);
    stack.rows.iter().map(row).fold(widest, f64::max)
}

/// The map as it stood: every stack `keep` has where it was, a new one in the
/// shortest column. `None` when it has none of them.
fn hold(keep: &Placement, tallest_first: &[Item], stacks: &[Stack]) -> Option<Vec<Bin>> {
    let stood = |item: &Item| {
        let key = &stacks[item.at].key;
        Some((*keep.sides.get(key)?, *keep.columns.get(key)?))
    };
    let outermost = tallest_first
        .iter()
        .filter_map(|item| stood(item).map(|(_, column)| column))
        .max()?;
    let mut bins = Bin::pair_up(outermost + 1);
    let (known, new): (Vec<Item>, Vec<Item>) =
        tallest_first.iter().partition(|item| stood(item).is_some());
    for item in known {
        let place = stood(&item);
        let bin = bins
            .iter_mut()
            .find(|bin| place == Some((bin.side, bin.column)));
        if let Some(bin) = bin {
            bin.put(item);
        }
    }
    for item in new {
        if let Some(bin) = Bin::shortest(&mut bins) {
            bin.put(item);
        }
    }
    Some(bins)
}

fn rate(bins: Vec<Bin>, stacks: &[Stack], hub: Size, w: f64, view_h: f64) -> Deal {
    let mut sides = [Vec::new(), Vec::new()];
    for mut bin in bins {
        if bin.items.is_empty() {
            continue;
        }
        // Within a column, projects keep the order they started in.
        bin.items.sort_by_key(|item| item.at);
        let gaps = (bin.items.len() - 1) as f64;
        let widths = bin.items.iter().map(|item| width_of(&stacks[item.at]));
        sides[bin.side as usize].push(Column {
            w: widths.fold(0.0, f64::max),
            closed: bin.items.iter().fold(0.0, |sum, item| sum + item.closed) + gaps * gap::PROJECT,
            items: bin.items,
        });
    }
    let per_side = sides[0].len().max(sides[1].len());
    let across = per_side as f64;
    let need_w =
        2.0 * (gap::PAD + across * COLUMN_W + (across - 1.0) * gap::COLUMN + gap::ROOT) + hub.w;
    let heights: Vec<f64> = sides.iter().flatten().map(|column| column.closed).collect();
    let tallest = heights.iter().copied().fold(f64::MIN, f64::max);
    let bands = if per_side > 1 { gap::BAND } else { 0.0 };
    let need_h = gap::PAD * 2.0 + bands + tallest.max(hub.h + 40.0);
    let (shape, view) = (need_w / need_h, w / view_h);
    let even = if heights.is_empty() {
        1.0
    } else {
        heights.iter().sum::<f64>() / heights.len() as f64 / tallest
    };
    Deal {
        sides,
        score: (w / need_w).min(view_h / need_h).min(1.0),
        fit: shape.min(view) / shape.max(view),
        even,
        w: need_w,
    }
}

/// Gives every part its place.
fn spread(
    w: f64,
    view_h: f64,
    hub: Size,
    stacks: &[Stack],
    deal: &Deal,
    keep: Option<&Placement>,
) -> Placement {
    let side_w = |side: &[Column]| {
        let gaps = side.len().saturating_sub(1) as f64;
        side.iter().fold(0.0, |sum, column| sum + column.w) + gaps * gap::COLUMN
    };
    let wrapped = deal.sides.iter().any(|side| side.len() > 1);
    let band = if wrapped { gap::BAND } else { 0.0 };
    let widest = side_w(&deal.sides[0]).max(side_w(&deal.sides[1]));
    let width = w.max(2.0 * (gap::PAD + widest + gap::ROOT) + hub.w);
    let hub_x = width / 2.0 - hub.w / 2.0;
    let top = gap::PAD + band;
    let columns = || deal.sides.iter().flatten();

    // Every column reaches the same height, the room the view gives at the
    // zoom the map will be shown at: the gaps between a column's projects open
    // up until it does.
    let tallest = columns().map(|column| column.closed).fold(0.0, f64::max);
    let usable = view_h - 2.0 * gap::PAD - 2.0 * band;
    let zoom = ((w - 48.0) / deal.w)
        .min(usable / tallest.max(1.0))
        .clamp(0.3, 1.25);
    let fresh = tallest.max(usable / zoom);
    // The height they had, while they still fit in it and the view asks for
    // about the same.
    let reach = keep
        .map(|keep| keep.reach)
        .filter(|&had| had != 0.0 && tallest <= had && fresh >= had * 0.8 && fresh <= had * 1.25)
        .unwrap_or(fresh);
    let span = columns()
        .map(|column| column.span(reach))
        .fold(0.0, f64::max);
    let hub_cy = top + (span / 2.0).max(40.0 + hub.h / 2.0 - (top - gap::PAD));

    let mut out = Placement {
        hub: Placed {
            x: hub_x,
            y: hub_cy - hub.h / 2.0,
            w: hub.w,
            h: hub.h,
        },
        heads: BTreeMap::new(),
        rows: BTreeMap::new(),
        folds: BTreeMap::new(),
        sides: BTreeMap::new(),
        columns: BTreeMap::new(),
        gutters: BTreeMap::new(),
        band: gap::PAD + gap::BAND / 2.0,
        band_bottom: 0.0,
        reach,
        width,
        height: 0.0,
    };
    let mut bottom = out.hub.y + out.hub.h;
    for side in SIDES {
        let mut off = 0.0;
        for (k, column) in deal.sides[side as usize].iter().enumerate() {
            // The x of a part `w` wide, `inset` from the column's inner edge.
            let x = |inset: f64, w: f64| match side {
                Side::Left => hub_x - gap::ROOT - off - inset - w,
                Side::Right => hub_x + hub.w + gap::ROOT + off + inset,
            };
            let between = column.gap(reach);
            let mut y = top.max(hub_cy - column.span(reach) / 2.0);
            for item in &column.items {
                let stack = &stacks[item.at];
                out.sides.insert(stack.key.clone(), side);
                out.columns.insert(stack.key.clone(), k);
                if k > 0 {
                    let gutter = x(-gap::COLUMN / 2.0, 0.0);
                    out.gutters.insert(stack.key.clone(), gutter);
                }
                let placed = |inset: f64, y: f64, size: Size| Placed {
                    x: x(inset, size.w),
                    y,
                    w: size.w,
                    h: size.h,
                };
                let head = placed(0.0, y, stack.head);
                out.heads.insert(stack.key.clone(), head);
                let mut row_y = y + stack.head.h + gap::HEAD;
                for row in &stack.rows {
                    let inset = gap::BRANCH + row.depth as f64 * gap::INDENT;
                    out.rows
                        .insert(row.id.clone(), placed(inset, row_y, row.size));
                    row_y += row.size.h + gap::ROW;
                }
                if let Some(fold) = stack.fold {
                    let fold = placed(gap::BRANCH, row_y, fold);
                    out.folds.insert(stack.key.clone(), fold);
                }
                y += item.h + between;
            }
            bottom = bottom.max(y - between);
            off += column.w + gap::COLUMN;
        }
    }
    out.band_bottom = bottom + gap::BAND / 2.0;
    out.height = bottom + gap::PAD + band;
    if let Some(keep) = keep {
        out.hold_hub(keep.hub);
    }
    out
}

impl Placement {
    /// Moves everything so the hub stands where it `stood`. A column that
    /// grows then grows up and down about the hub, and nothing else moves.
    /// Parts may come to stand at negative coordinates.
    fn hold_hub(&mut self, stood: Placed) {
        let dx = stood.x + stood.w / 2.0 - (self.hub.x + self.hub.w / 2.0);
        let dy = stood.y + stood.h / 2.0 - (self.hub.y + self.hub.h / 2.0);
        let parts = [&mut self.heads, &mut self.rows, &mut self.folds];
        let parts = parts.into_iter().flat_map(|parts| parts.values_mut());
        for part in parts.chain([&mut self.hub]) {
            part.x += dx;
            part.y += dy;
        }
        for x in self.gutters.values_mut() {
            *x += dx;
        }
        self.band += dy;
        self.band_bottom += dy;
        self.width += dx;
        self.height += dy;
    }
}
