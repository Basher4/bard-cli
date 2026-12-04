use crate::action::Focus;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyContext {
    Global,
    Composer,
    Transcript,
    Sidebar,
}

impl KeyContext {
    pub fn title(self) -> &'static str {
        match self {
            Self::Global => "Global",
            Self::Composer => "Composer",
            Self::Transcript => "Transcript",
            Self::Sidebar => "Sidebar",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct KeyBindingDoc {
    pub context: KeyContext,
    pub key: &'static str,
    pub short_label: &'static str,
    pub description: &'static str,
}

/// Single source of truth for help screen, palette shortcut column, and hints.
pub const KEYBINDINGS: &[KeyBindingDoc] = &[
    // Global
    KeyBindingDoc {
        context: KeyContext::Global,
        key: "^P",
        short_label: "palette",
        description: "Open command palette",
    },
    KeyBindingDoc {
        context: KeyContext::Global,
        key: "^N",
        short_label: "new chat",
        description: "Start a new conversation",
    },
    KeyBindingDoc {
        context: KeyContext::Global,
        key: "^B",
        short_label: "chats",
        description: "Toggle and focus chats sidebar",
    },
    KeyBindingDoc {
        context: KeyContext::Global,
        key: "^F",
        short_label: "search",
        description: "Server-side history search",
    },
    KeyBindingDoc {
        context: KeyContext::Global,
        key: "^T",
        short_label: "model",
        description: "Model & thinking picker",
    },
    KeyBindingDoc {
        context: KeyContext::Global,
        key: "^G",
        short_label: "editor",
        description: "Edit prompt in $EDITOR",
    },
    KeyBindingDoc {
        context: KeyContext::Global,
        key: "^Y",
        short_label: "copy code",
        description: "Copy last code block",
    },
    KeyBindingDoc {
        context: KeyContext::Global,
        key: "^R",
        short_label: "reconnect",
        description: "Reconnect or refresh browser session",
    },
    KeyBindingDoc {
        context: KeyContext::Global,
        key: "Tab",
        short_label: "focus",
        description: "Cycle focus between panes",
    },
    KeyBindingDoc {
        context: KeyContext::Global,
        key: "Esc",
        short_label: "back",
        description: "Close overlay -> unqueue -> stop -> toggle focus",
    },
    KeyBindingDoc {
        context: KeyContext::Global,
        key: "^C",
        short_label: "stop/clear",
        description: "Stop stream -> clear composer -> press twice to quit",
    },
    KeyBindingDoc {
        context: KeyContext::Global,
        key: "^D",
        short_label: "quit",
        description: "Quit when composer is empty",
    },
    KeyBindingDoc {
        context: KeyContext::Global,
        key: "^Z",
        short_label: "suspend",
        description: "Suspend to shell (fg to resume)",
    },
    KeyBindingDoc {
        context: KeyContext::Global,
        key: "F1 / ?",
        short_label: "help",
        description: "Open keybindings help",
    },
    // Composer
    KeyBindingDoc {
        context: KeyContext::Composer,
        key: "⏎",
        short_label: "send",
        description: "Send message (or queue while streaming)",
    },
    KeyBindingDoc {
        context: KeyContext::Composer,
        key: "⇧⏎ / ^J",
        short_label: "newline",
        description: "Insert newline (also Alt+Enter)",
    },
    KeyBindingDoc {
        context: KeyContext::Composer,
        key: "/",
        short_label: "commands",
        description: "Slash commands popup (// for literal /)",
    },
    KeyBindingDoc {
        context: KeyContext::Composer,
        key: "@",
        short_label: "attach",
        description: "Inline file-path attachment completion",
    },
    KeyBindingDoc {
        context: KeyContext::Composer,
        key: "↑ / ↓",
        short_label: "history",
        description: "Move lines; ↑ on top line recalls history",
    },
    KeyBindingDoc {
        context: KeyContext::Composer,
        key: "^A / ^E",
        short_label: "line start/end",
        description: "Jump to start or end of line",
    },
    KeyBindingDoc {
        context: KeyContext::Composer,
        key: "^W / ^U / ^K",
        short_label: "kill",
        description: "Delete word / to start / to end of line",
    },
    KeyBindingDoc {
        context: KeyContext::Composer,
        key: "^_",
        short_label: "undo",
        description: "Undo composer edit",
    },
    // Transcript
    KeyBindingDoc {
        context: KeyContext::Transcript,
        key: "j / k",
        short_label: "scroll",
        description: "Scroll down / up (also ↑/↓, PgUp/PgDn, ^D/^U)",
    },
    KeyBindingDoc {
        context: KeyContext::Transcript,
        key: "g / G",
        short_label: "top/bottom",
        description: "Jump to top / bottom (re-enables follow)",
    },
    KeyBindingDoc {
        context: KeyContext::Transcript,
        key: "[ / ]",
        short_label: "turns",
        description: "Previous / next turn",
    },
    KeyBindingDoc {
        context: KeyContext::Transcript,
        key: "{ / }",
        short_label: "blocks",
        description: "Previous / next block (code, thoughts, sources)",
    },
    KeyBindingDoc {
        context: KeyContext::Transcript,
        key: "⏎ / Space",
        short_label: "toggle",
        description: "Expand / collapse focused thought or long prompt",
    },
    KeyBindingDoc {
        context: KeyContext::Transcript,
        key: "t",
        short_label: "thoughts",
        description: "Toggle all thinking blocks",
    },
    KeyBindingDoc {
        context: KeyContext::Transcript,
        key: "y / Y",
        short_label: "copy",
        description: "Copy focused block / copy full turn",
    },
    KeyBindingDoc {
        context: KeyContext::Transcript,
        key: "e",
        short_label: "edit prompt",
        description: "Load focused user prompt into composer",
    },
    KeyBindingDoc {
        context: KeyContext::Transcript,
        key: "o / s",
        short_label: "open/save",
        description: "Open link or image / save image",
    },
    KeyBindingDoc {
        context: KeyContext::Transcript,
        key: "/ n N",
        short_label: "find",
        description: "Find in transcript, next / previous match",
    },
    KeyBindingDoc {
        context: KeyContext::Transcript,
        key: "i / a / Esc",
        short_label: "compose",
        description: "Return focus to composer",
    },
    // Sidebar
    KeyBindingDoc {
        context: KeyContext::Sidebar,
        key: "j / k",
        short_label: "move",
        description: "Select previous / next conversation",
    },
    KeyBindingDoc {
        context: KeyContext::Sidebar,
        key: "⏎",
        short_label: "open",
        description: "Open selected conversation",
    },
    KeyBindingDoc {
        context: KeyContext::Sidebar,
        key: "/",
        short_label: "filter",
        description: "Filter loaded titles (⏎ searches all history)",
    },
    KeyBindingDoc {
        context: KeyContext::Sidebar,
        key: "n",
        short_label: "new",
        description: "Start a new conversation",
    },
    KeyBindingDoc {
        context: KeyContext::Sidebar,
        key: "p",
        short_label: "pin",
        description: "Pin or unpin conversation",
    },
    KeyBindingDoc {
        context: KeyContext::Sidebar,
        key: "r",
        short_label: "rename",
        description: "Rename conversation inline",
    },
    KeyBindingDoc {
        context: KeyContext::Sidebar,
        key: "d",
        short_label: "delete",
        description: "Delete conversation (confirms)",
    },
    KeyBindingDoc {
        context: KeyContext::Sidebar,
        key: "l / Esc",
        short_label: "back",
        description: "Leave sidebar",
    },
];

pub fn context_hints(
    focus: Focus,
    streaming: bool,
    has_queued: bool,
    narrow: bool,
    keyboard_enhanced: bool,
    empty_state_has_recents: bool,
) -> Vec<(&'static str, &'static str)> {
    if streaming {
        if has_queued {
            return vec![("esc", "unqueue"), ("^C", "stop"), ("^P", "palette")];
        }
        return if narrow {
            vec![("esc", "stop"), ("⏎", "queue"), ("^P", "palette")]
        } else {
            vec![
                ("esc", "stop"),
                ("⏎", "queue follow-up"),
                ("^P", "palette"),
                ("^B", "chats"),
            ]
        };
    }

    match focus {
        Focus::Composer => {
            if narrow {
                vec![("⏎", "send"), ("^P", "palette")]
            } else {
                let nl = if keyboard_enhanced { "⇧⏎" } else { "^J" };
                let mut v = vec![
                    ("⏎", "send"),
                    (nl, "newline"),
                    ("@", "attach"),
                    ("/", "commands"),
                    ("^P", "palette"),
                    ("^B", "chats"),
                ];
                if empty_state_has_recents {
                    v.push(("tab", "recent"));
                }
                v
            }
        }
        Focus::Transcript => {
            if narrow {
                vec![("j/k", "scroll"), ("y", "copy"), ("i", "compose")]
            } else {
                vec![
                    ("j/k", "scroll"),
                    ("{/}", "blocks"),
                    ("⏎", "toggle"),
                    ("y", "copy"),
                    ("/", "find"),
                    ("t", "thoughts"),
                    ("i", "compose"),
                ]
            }
        }
        Focus::Sidebar => {
            if narrow {
                vec![("⏎", "open"), ("/", "filter"), ("esc", "back")]
            } else {
                vec![
                    ("⏎", "open"),
                    ("/", "filter"),
                    ("n", "new"),
                    ("p", "pin"),
                    ("r", "rename"),
                    ("d", "delete"),
                    ("esc", "back"),
                ]
            }
        }
    }
}
