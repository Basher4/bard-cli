use bard_core::{
    AccountInfo, ConversationContext, ConversationDetail, ConversationListPage, GeminiClient, Gem,
    MemoryItem, ModelCatalog, SearchHit, StreamEvent, ThinkingLevel,
};
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub type ReqId = u64;
pub type TurnId = u64;
pub type BlockId = u64;

#[derive(Debug, Clone)]
pub struct TuiOptions {
    pub initial_model: Option<String>,
    pub initial_thinking: Option<ThinkingLevel>,
    pub initial_context: ConversationContext,
    pub initial_title: Option<String>,
    pub initial_gem_query: Option<String>,
    pub temporary: bool,
    pub save_images_dir: Option<PathBuf>,
    pub show_thoughts_override: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionState {
    Connecting { stage: String },
    Connected,
    Failed(String),
}

#[derive(Debug, Clone, Default)]
pub struct ExitSummary {
    pub conversation_id: Option<String>,
    pub title: Option<String>,
    pub temporary_deleted: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThoughtsMode {
    Collapsed,
    Expanded,
    Hidden,
}

impl ThoughtsMode {
    pub fn from_config(s: &str, legacy_show_thoughts: bool, cli_override: Option<bool>) -> Self {
        if let Some(show) = cli_override {
            return if show { Self::Expanded } else { Self::Hidden };
        }
        match s.trim().to_ascii_lowercase().as_str() {
            "expanded" | "show" | "on" => Self::Expanded,
            "hidden" | "off" | "none" => Self::Hidden,
            "collapsed" => {
                if legacy_show_thoughts {
                    Self::Expanded
                } else {
                    Self::Collapsed
                }
            }
            _ => Self::Collapsed,
        }
    }

    pub fn cycle_toggle(self) -> Self {
        match self {
            Self::Hidden | Self::Collapsed => Self::Expanded,
            Self::Expanded => Self::Collapsed,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Focus {
    Composer,
    Transcript,
    Sidebar,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OverlayKind {
    Palette,
    Model,
    Gem,
    Search,
    Memories,
    Attach,
    Help,
    Account,
    Rename,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyTarget {
    FocusedBlock,
    FocusedTurn,
    LastCodeBlock,
    LastReply,
    CodeBlockNumber(u16),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditOp {
    InsertChar(char),
    InsertNewline,
    Backspace,
    Delete,
    MoveLeft,
    MoveRight,
    MoveWordLeft,
    MoveWordRight,
    MoveUp,
    MoveDown,
    MoveLineStart,
    MoveLineEnd,
    KillToLineEnd,
    KillToLineStart,
    KillWordBack,
    Undo,
    Clear,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    // App & focus
    Back,
    Interrupt,
    Quit,
    Suspend,
    Redraw,
    Reconnect,
    RefreshSession,
    Focus(Focus),
    FocusNext,
    FocusPrev,
    ToggleSidebar,
    ToggleMouse,
    OpenOverlay(OverlayKind),
    CloseOverlay,

    // Chat lifecycle
    Submit,
    NewChat,
    OpenConversation(String),
    StopStream,
    Unqueue,
    Retry(TurnId),
    SetModel {
        model_query: Option<String>,
        model_id: Option<String>,
        model_label: String,
        thinking: Option<ThinkingLevel>,
        persist: bool,
    },
    SetGem(Option<(String, String)>),
    ToggleTemp,
    Attach(Vec<PathBuf>),
    Detach(usize),
    ClearAttachments,
    ExportActive(PathBuf),

    // Conversation management
    StartRename(String),
    ConfirmRename(String, String),
    TogglePin(String),
    RequestDelete(String),
    ConfirmDelete(String),
    LoadMoreConversations,

    // Transcript navigation & actions
    Scroll(i32),
    PageScroll(i8),
    Top,
    Bottom,
    PrevTurn,
    NextTurn,
    PrevBlock,
    NextBlock,
    ToggleBlock,
    ToggleBlockById(BlockId),
    ToggleAllThoughts,
    Copy(CopyTarget),
    OpenLink(u8),
    SaveImage {
        url: String,
        index: usize,
    },
    EditPrompt(TurnId),
    FindOpen,
    FindNext,
    FindPrev,
    FindClose,

    // Composer
    Edit(EditOp),
    HistoryPrev,
    HistoryNext,
    Complete,
    OpenEditor,

    // Memories
    CreateMemory(String),
    DeleteMemory(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Slot {
    Connect,
    ConvPage,
    ConvLoad,
    Search,
    Preview,
    Models,
    Gems,
    GemResolve,
    Memories,
    Account,
}

#[derive(Debug, Clone)]
pub enum Op {
    Rename(String, String),
    Pin(String, bool),
    Delete(String),
    CreateMemory,
    DeleteMemory(String),
    SaveImage(PathBuf),
}

pub enum AppEvent {
    ConnectProgress {
        req: ReqId,
        stage: String,
    },
    Connected {
        req: ReqId,
        client: GeminiClient,
    },
    ConnectFailed {
        req: ReqId,
        err: String,
    },
    GemResolved {
        req: ReqId,
        result: Result<Gem, String>,
    },
    CookiesRefreshed {
        result: Result<bool, String>,
    },
    Stream {
        turn: TurnId,
        ev: StreamEvent,
    },
    StreamErr {
        turn: TurnId,
        err: String,
    },
    ConvPage {
        req: ReqId,
        page: ConversationListPage,
        append: bool,
    },
    ConvPageErr {
        req: ReqId,
        err: String,
    },
    ConvLoaded {
        req: ReqId,
        cid: String,
        detail: ConversationDetail,
    },
    ConvLoadErr {
        req: ReqId,
        err: String,
    },
    SearchHits {
        req: ReqId,
        hits: Vec<SearchHit>,
    },
    SearchErr {
        req: ReqId,
        err: String,
    },
    Preview {
        req: ReqId,
        cid: String,
        detail: ConversationDetail,
    },
    Models {
        req: ReqId,
        catalog: ModelCatalog,
    },
    Gems {
        req: ReqId,
        gems: Vec<Gem>,
    },
    Memories {
        req: ReqId,
        items: Vec<MemoryItem>,
    },
    Account {
        req: ReqId,
        info: AccountInfo,
    },
    OpDone {
        op: Op,
        result: Result<(), String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamPhase {
    Sending,
    Thinking,
    Writing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuitState {
    Running,
    ArmedAt(Instant),
    Now,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastKind {
    Ok,
    Info,
    Warn,
    Error,
}

#[derive(Debug, Clone)]
pub struct Toast {
    pub kind: ToastKind,
    pub message: String,
    pub expires_at: Instant,
}

impl Toast {
    pub fn ok(message: impl Into<String>) -> Self {
        Self {
            kind: ToastKind::Ok,
            message: message.into(),
            expires_at: Instant::now() + Duration::from_millis(2500),
        }
    }

    pub fn info(message: impl Into<String>) -> Self {
        Self {
            kind: ToastKind::Info,
            message: message.into(),
            expires_at: Instant::now() + Duration::from_millis(2500),
        }
    }

    pub fn warn(message: impl Into<String>) -> Self {
        Self {
            kind: ToastKind::Warn,
            message: message.into(),
            expires_at: Instant::now() + Duration::from_millis(3500),
        }
    }

    pub fn error(message: impl Into<String>) -> Self {
        Self {
            kind: ToastKind::Error,
            message: message.into(),
            expires_at: Instant::now() + Duration::from_millis(5000),
        }
    }

    pub fn is_expired(&self) -> bool {
        Instant::now() >= self.expires_at
    }
}
