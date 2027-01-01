//! What the SwiftUI app sees of the core
//! (docs/native/adr/0005-swift-bridge.md).
//!
//! Swift gets objects it holds on to and values that are copied to it. It reads
//! a view model by asking for the next update, so the core's own bounded queue
//! is the only one: a window that falls behind gets a fresh whole instead of
//! everything it missed.

mod app_updates;
mod browser;
mod changes;
mod chat;
mod chat_export;
mod code;
mod composer;
mod core;
mod draft;
mod facts;
mod feedback;
mod files;
mod first_setup;
mod fleet;
mod github;
mod launch;
mod library;
mod machine;
mod memories;
mod navigation;
mod other_devices;
mod palette;
mod plugins;
mod routines;
mod running;
mod sessions;
mod settings;
mod side_chat;
mod tasks;
mod terminal;
mod tour;
mod troubles;
mod updates;
mod waiting;
mod workspace;

pub use app_updates::{AppUpdates, AppUpdatesLook};
pub use browser::{
    is_page_address, page_address, page_host, page_pick_modes, page_picker, page_picks,
    page_refusal, page_step, page_target, page_widths, AgentPath, BrowserBook, BrowserPage,
    PageOpened, PageRead, PageStep, PageWidth, PickChoice, SavedPicture,
};
pub use changes::{
    code_columns, searched_parts, ChangeFile, ChangeLine, ChangePaint, ChangeRow, ChangeSide,
    ChangesBook, ChangesFound, ChangesLook, SearchedPart,
};
pub use chat::{
    agent_sign_in::{
        gemini_keys_page, sign_in_done, sign_in_times, SignInCard, SignInCardUpdates, SignInLook,
        SignInTimes,
    },
    cards::{ChatArtifact, ChatCard, OtherAgent, UsageRow, UsageSection, WebPage},
    details::{FileName, StepDetail},
    markdown::{
        diagram_parts, math_font_name, math_look, read_markdown, read_plugin_markdown,
        typeset_math, DiagramPart, DiagramPartKind, MarkdownNode, MathLook,
    },
    messages::{
        AgentRun, ChatMessage, ChatMessageBody, ChatPart, ChatPiece, ChatStep, ChatTurn,
        LiveAnswer, MaybeMention,
    },
    reads::{ChatReads, ChatStyle, ChatView},
    server::{RefusalFix, RefusalLook, ServerChip, ServerChipRow, TurnRefusal},
    spawn::{SpawnCard, SpawnCardUpdates},
    AgentLook, Chat, ChatChange, ChatProgress, ChatState, ChatStatus, ChatUpdate, ChatUpdates,
};
pub use chat_export::{ExportFormat, SessionCopy};
pub use code::{code_language, color_code, CodeRun};
pub use composer::{
    card::PresenceCard,
    hub::{ComposerOnMap, FleetAccess, FleetLast, FleetModeRow, FleetSays},
    servers::{ComposerServer, ComposerServers, ComposerServersNote},
    state::{
        CommandRow, ComposerChoices, ComposerEffect, ComposerEnhanced, ComposerFile,
        ComposerFileKind, ComposerOption, ComposerPermission, ComposerPicking, ComposerQuestion,
        ComposerState, ComposerText, EffortChoice, FileRow, MentionRow, ModeChoice, ModelChoice,
        ModelGroup, OwnAnswer, PickingRows, QueuedMessage, TextRange, WorkBranch, WorkPlace,
    },
    Composer, ComposerUpdates,
};
pub use core::{Core, CoreError};
pub use draft::{
    container::{
        ContainerBrowser, ContainerForm, ContainerImage, ContainerLeave, ContainerMenu,
        ContainerPlaces, ContainerRow, ContainerSource,
    },
    remote::{
        RemoteChoice, RemoteCrumb, RemoteDoing, RemoteEntry, RemoteFolder, RemoteListing,
        RemotePlaces,
    },
    state::{
        AddressCheck, BranchList, BranchRow, ConversationAccount, ConversationList,
        ConversationRow, DraftChip, DraftFolder, DraftNotice, DraftStart, DraftState, Repository,
        RepositoryList,
    },
    DraftUpdates, SessionDraft,
};
pub use facts::{FleetActivity, FleetActivityUpdates, SessionDeletion, SessionFacts};
pub use feedback::{
    feedback_most_pictures, feedback_subjects, FeedbackAbout, FeedbackPicture, FeedbackSubject,
};
pub use first_setup::{
    FirstSetUp, SetUpAgent, SetUpAgentModel, SetUpAsks, SetUpChat, SetUpChoice, SetUpDoes,
    SetUpGitHub, SetUpLine, SetUpMark, SetUpMessage, SetUpOffer, SetUpRow, SetUpSection,
    SetUpSyncQuestion, SetUpWords,
};
pub use fleet::{
    below::{
        FleetBar, FleetBarAct, FleetBarContext, FleetBarDeed, FleetBarFacts, FleetBarHead,
        FleetBarLive, FleetBarLook, FleetBarUse, FleetBarWho, FleetBelow,
    },
    card::{
        FleetCard, FleetChanged, FleetGraphic, FleetLines, FleetNote, FleetPlanStep, FleetRow,
        FleetRowTone, FleetServer, FleetTick, FleetTurn, FleetTurnEnd,
    },
    control::{
        fleet_limit, fleet_rules_hint, fleet_search_hint,
        shown::{
            FleetDesk, FleetDeskAct, FleetDeskAgent, FleetDeskBar, FleetDeskBlock, FleetDeskChip,
            FleetDeskChoice, FleetDeskControls, FleetDeskCount, FleetDeskFact, FleetDeskGroup,
            FleetDeskLabel, FleetDeskOption, FleetDeskPart, FleetDeskRow, FleetDeskServer,
            FleetDeskShare, FleetDeskSign, FleetDeskStat, FleetDeskTab, FleetFoot, FleetFootButton,
            FleetHeld,
        },
        FleetControl, FleetDeskBack, FleetDeskErrand, FleetDeskOutcome,
    },
    dive::{fleet_says, FleetAgent, FleetFront, FleetInside, FleetLook, FleetRunBit},
    fleet_pace,
    open::{FleetCardFacts, FleetDeed},
    panel::{
        asks_to_archive_sessions, asks_to_stop_sessions, fleet_panel_width, fleet_panel_words,
        shown::{
            FleetAnswered, FleetAsked, FleetCalls, FleetFigures, FleetKept, FleetLogKind,
            FleetLogLine, FleetMemory, FleetNamed, FleetNews, FleetOwnBranch, FleetPanelLook,
            FleetPanelPlace, FleetPanelRow, FleetPanelStanding, FleetRemark, FleetRemarkAbout,
            FleetRouterLine, FleetSessionPage, FleetSpent, FleetTask,
        },
        FleetMemoryChange, FleetPanel, FleetPanelWords,
    },
    planner::{
        fleet_plan_highest, FleetPlanAgent, FleetPlanLook, FleetPlanPhase, FleetPlanStanding,
        FleetPlanTask, FleetPlanTrouble, FleetPlanner,
    },
    state::{
        FleetBox, FleetCamera, FleetCardSpot, FleetChip, FleetCursor, FleetDrawing, FleetEdge,
        FleetFold, FleetHand, FleetHead, FleetHub, FleetHubBar, FleetKey, FleetMeanwhile,
        FleetNode, FleetOpening, FleetPiece, FleetPoint, FleetProject, FleetRing, FleetSide,
        FleetSpot, FleetStanding, FleetStation, FleetStir, FleetStroke, FleetWayUp, FleetWiring,
    },
    top::{
        fleet_pointer_hints, FleetFact, FleetFactMark, FleetFeedKind, FleetFeedLine, FleetFilter,
        FleetIsland, FleetKeyRow, FleetLetter, FleetLevel, FleetPassing, FleetRings, FleetStopAll,
        FleetTop, FleetUnread,
    },
    welcome::{FleetGreeting, FleetProgram, FleetWelcome},
    work::{
        FleetAsks, FleetBroke, FleetCame, FleetFile, FleetForm, FleetHelped, FleetHelpedCall,
        FleetHelper, FleetHunk, FleetItem, FleetOption, FleetQuestion, FleetQuickReply, FleetReply,
        FleetStep, FleetStepKind, FleetStepStanding, FleetTodo, FleetWork, FleetWorkTurn,
    },
    FleetMap, FleetPace, FleetRuler,
};
pub use github::{
    GitHubAttempt, GitHubCli, GitHubIdentity, GitHubLook, GitHubMethod, GitHubOrganization,
    GitHubSignIn,
};
pub use launch::{
    boot, prepare_process, welcome_texts, Launch, LaunchFound, LaunchSignIn, SignInEvent,
    WelcomeTerm, WelcomeTexts,
};
pub use library::{
    library_about, library_limits, library_seconds, library_slug, svg_names_no_file, Library,
    LibraryAgent, LibraryForm, LibraryFormLook, LibraryFormat, LibraryHandler, LibraryHookMode,
    LibraryKind, LibraryLimits, LibraryLook, LibraryPart, LibraryPicked, LibraryPlugin, LibraryRow,
    LibraryRulePlace, LibraryScope, LibrarySection, LibraryTrigger, LibraryWriting,
};
pub use machine::{link_to_open, Editor, FolderChanges, LinkToOpen};
pub use memories::{memory_words, MemoryBook, MemoryWords};
pub use navigation::{Navigation, Page, Whereabouts};
pub use palette::{Palette, PaletteDoes, PaletteLook, PaletteRow, PaletteSection};
pub use plugins::{
    plugin_source_name, PluginAbout, PluginAddress, PluginAgent, PluginAgentRow, PluginAmount,
    PluginBackupRow, PluginBrowser, PluginCard, PluginCatalog, PluginChangelog, PluginChanges,
    PluginConnection, PluginFound, PluginInfo, PluginInstallLook, PluginInstalled, PluginKind,
    PluginKindCount, PluginLead, PluginNames, PluginOffer, PluginOfferLook, PluginPage,
    PluginPageLook, PluginPlace, PluginPlaceLink, PluginRelease, PluginRow, PluginRowSignIn,
    PluginScopeRow, PluginSecretField, PluginSecretKept, PluginSecretsSaved, PluginServer,
    PluginServerRow, PluginShelves, PluginSourceRow, PluginUpdateReview, PluginUpdates,
    PluginsLook,
};
pub use routines::{
    RoutineBook, RoutineCard, RoutineChip, RoutineEnhanced, RoutineFact, RoutineForm,
    RoutineFormChanges, RoutineFormLook, RoutineGroup, RoutineLead, RoutineLook, RoutineMode,
    RoutinePersona, RoutinePlace, RoutinePreset, RoutineResumed, RoutineRunLook, RoutineRunMessage,
    RoutineRunPage, RoutineRunPart, RoutineRunRow, RoutineRunShown, RoutineSession,
    RoutineStanding, RoutineStart, RoutineTemplate, RoutineTimeKey, RoutineTimeLook,
    RoutineTimePart, RoutineTint, RoutineTyped, RoutineUpcoming, RoutineWhen, RoutinesLook,
};
pub use sessions::{
    SessionList, SessionListChange, SessionListOptions, SessionListState, SessionListUpdate,
    SessionListUpdates, SessionRemoval,
};
pub use settings::{
    account::{
        AccountDetails, AccountDevices, DeviceAction, DeviceBrowser, DeviceDeed, DeviceDesktop,
        DeviceSession,
    },
    diagnostics::{Outcome, SavePlace},
    general::{AppSettings, AppSwitch, Elsewhere, ElsewhereAgent, ElsewhereSwitch, Sending},
    mcp::{
        McpBundle, McpBundleAnswer, McpBundleReading, McpBundleSetting, McpForm, McpKind,
        McpKindChoice, McpPair, McpServerCard, McpServerEdit, McpServerTool, McpServersState,
        McpServersUpdates, McpSignIn, McpSignInStart,
    },
    providers::{
        accounts::{AccountAddition, AccountDeletion, ProviderAccount},
        agents::{
            AgentKeyProvider, AgentLogin, AgentSignIn, AgentTile, AgentTiles, AgentTilesUpdates,
            FoundPython, SignInPhase,
        },
        default_model::{DefaultModel, DefaultModelState, PickerGroup, PickerModel, PickerSource},
        models::{
            group_models, turn_model_over, OllamaStage, ProviderModel, ProviderModelGroup,
            ProviderTile, ProviderTiles, ProviderTilesUpdates,
        },
        ollama::{
            has_ollama_model, standing_of_ollama, FoundOllama, OllamaKey, OllamaModel, OllamaPull,
            OllamaPullError, OllamaPuller, OllamaPulls, PullableModel,
        },
        ProviderStanding, ProviderTone, ProvidersTab,
    },
    remote::{
        RemoteServer, ServerAgent, ServerAsks, ServerChoices, ServerDeed, ServerFindings,
        ServerForm, ServerMode, ServerModeChoice, ServerPolicy, ServerPolicyChoice, ServerPress,
        ServerQuestion, ServerSource, ServerSourceChoice, ServerStep, ServerTrial,
        ServerTrialOutcome, ServersState, ServersUpdates, SshHost,
    },
    routers::{
        RouterChoice, RouterDraft, RouterMode, RouterModeChoice, RouterRole, RouterRoleSetting,
        RouterSaving, RouterService, RouterServiceRole, RouterServicesUpdates, RouterSettings,
        RouterStanding, RoutingModelChoice, RoutingModelSetting,
    },
    voice::{
        VoiceChoices, VoiceEngine, VoiceEngineChoice, VoiceKeyChange, VoiceLanguage,
        VoiceModelChoice, VoiceProvider, VoiceProviderChoice, VoiceSettings, WhisperModel,
        WhisperModelsUpdates, WhisperState,
    },
    Account, FleetView, ThemeMode,
};

uniffi::setup_scaffolding!();
// Counts and places in a list, as the view models have them.
uniffi::use_remote_type!(fleetify_viewmodel::usize);

/// Exports to Swift, from the static library that calls it, all that this crate
/// and the ones below it offer.
#[macro_export]
macro_rules! export_to_swift {
    () => {
        $crate::uniffi_reexport_scaffolding!();
        $crate::content::uniffi_reexport_scaffolding!();
        $crate::viewmodel::uniffi_reexport_scaffolding!();
    };
}

pub use files::{
    color_file, file_name_problem, file_stem, tree_glyph, tree_width, tree_width_limits, FileBook,
    FileLooks, FilesFound, FilesLook, TreeWidth,
};
pub use side_chat::{side_chat_hint, side_chat_intro, side_chat_suggestions, SideChat};
pub use tasks::{
    task_can_stop, task_folder, task_output_pause, task_said, task_said_nothing, task_time,
    task_word, tasks_shown, TaskList, TaskOutput,
};
pub use terminal::{
    terminal_caret, terminal_sizes, terminal_theme, terminal_title, SessionShells, TerminalButton,
    TerminalEnd, TerminalJob, TerminalLink, TerminalPlace, TerminalPress, TerminalScreen,
    TerminalSize, TerminalTheme,
};
pub use tour::{tour_steps, TourSpot, TourStep};

pub use workspace::{
    workspace_entries, workspace_view_name, Workspace, WorkspaceEntry, WorkspaceLook,
};

#[doc(hidden)]
pub use fleetify_content as content;
#[doc(hidden)]
pub use fleetify_viewmodel as viewmodel;
