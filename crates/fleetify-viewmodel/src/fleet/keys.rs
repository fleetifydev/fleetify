//! The sheet of the map's keys (`.fr-help` in `fleet-roots.tsx`). An app leaves
//! out those that do nothing in it so far.

/// What can be done with the pointer, under the keys.
pub const POINTER: &str = "Double-click Fleetify to close every card · double-click a project to \
                           open or close its cards · shift-click to pick several · right-click a \
                           card for more";

/// The keys of a row, and what they do.
pub type Row = (&'static str, &'static str);

/// Writes to the selected agent.
pub const REPLY: &str = "R";

/// The rows of the sheet. `find` is what searches, as the system writes it. What
/// two of them do depends on whether a card and the activity feed are open.
pub fn rows(find: &'static str, has_open_card: bool, has_feed: bool) -> [Row; 20] {
    let cards = if has_open_card {
        "Close every card"
    } else {
        "Open the cards that need you"
    };
    let feed = if has_feed {
        "Hide the activity feed"
    } else {
        "Show the activity feed"
    };
    [
        (find, "Find a session or run any command"),
        ("Tab", "Next one that needs you"),
        ("⇧Tab", "Previous one that needs you"),
        ("⌫", "Back to the last selected"),
        ("H", "Back to Fleetify"),
        ("C", cards),
        ("L", feed),
        ("0", "Fit everything"),
        ("Z", "Zoom to the selection, or back out"),
        ("+", "Zoom in"),
        ("−", "Zoom out"),
        ("?", "Keyboard shortcuts"),
        ("← ↑ → ↓ j k", "Move; left and right cross over the hub"),
        ("↵", "Dive into the selected agent (Esc comes back)"),
        (REPLY, "Talk to it from here"),
        ("⇧O", "Go to its own page"),
        ("A D", "Allow or deny its request"),
        ("1–9", "Pick an answer, or jump to a numbered card"),
        ("Space", "Open or close the card"),
        ("Esc", "Back out"),
    ]
}
