use crate::action::{BlockId, StreamPhase, ThoughtsMode, TurnId};
use crate::fuzzy::{format_bytes_short, format_elapsed, sanitize_single_line, sanitize_text, truncate_end};
use crate::layout::{ClickTarget, FrameLayout};
use crate::markdown::{
    highlight_code_line, parse_inline_spans, parse_markdown_blocks, spans_plain, wrap_plain_lines,
    wrap_styled_spans, MdBlock,
};
use crate::theme::{Icons, Theme};
use bard_core::{ConversationDetail, GeneratedImage, TurnResult, WebSource};
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;
use std::ops::Range;
use std::time::Instant;
use unicode_width::UnicodeWidthStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    User,
    Assistant,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TurnStatus {
    Done,
    Streaming {
        phase: StreamPhase,
        started: Instant,
    },
    Stopped,
    Failed(String),
}

#[derive(Debug, Clone, Default)]
pub struct TurnMeta {
    pub model_label: Option<String>,
    pub elapsed_secs: Option<u64>,
    pub attachments: Vec<(String, Option<u64>)>,
}

#[derive(Debug, Clone)]
pub struct Turn {
    pub id: TurnId,
    pub role: Role,
    pub blocks: Vec<BlockId>,
    pub raw: String,
    pub meta: TurnMeta,
    pub status: TurnStatus,
}

#[derive(Debug, Clone)]
pub enum BlockKind {
    Prompt {
        text: String,
    },
    Header,
    Thoughts {
        text: String,
        secs: Option<u64>,
        streaming: bool,
    },
    Prose(MdBlock),
    Code {
        lang: Option<String>,
        number: u16,
        body: String,
        closed: bool,
    },
    Sources(Vec<WebSource>),
    Images(Vec<GeneratedImage>),
    Status(TurnStatus),
}

#[derive(Debug, Clone)]
pub struct Wrapped {
    pub width: u16,
    pub rev: u32,
    pub focused: bool,
    pub narrow: bool,
    pub lines: Vec<Line<'static>>,
    pub plain: Vec<String>,
    pub header_row_offset: Option<u16>,
    pub copy_hint_cols: Option<Range<u16>>,
}

#[derive(Debug, Clone)]
pub struct Block {
    pub id: BlockId,
    pub turn: TurnId,
    pub kind: BlockKind,
    pub rev: u32,
    pub collapsed: bool,
    pub cache: Option<Wrapped>,
}

impl Block {
    pub fn is_cursor_eligible(&self) -> bool {
        matches!(
            self.kind,
            BlockKind::Prompt { .. }
                | BlockKind::Thoughts { .. }
                | BlockKind::Code { .. }
                | BlockKind::Sources(_)
                | BlockKind::Images(_)
                | BlockKind::Status(_)
        )
    }

    pub fn is_collapsible(&self) -> bool {
        match &self.kind {
            BlockKind::Thoughts { .. } => true,
            BlockKind::Prompt { text } => text.lines().count() > 12,
            _ => false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scroll {
    Follow,
    Anchored {
        block: BlockId,
        offset: u16,
        unseen: bool,
    },
}

#[derive(Debug, Clone)]
pub struct FindHit {
    pub block: BlockId,
    pub line: u16,
    pub byte_range: Range<usize>,
}

#[derive(Debug, Clone)]
pub struct FindState {
    pub active_input: bool,
    pub query: String,
    pub hits: Vec<FindHit>,
    pub current: usize,
    pub hidden_in_thoughts: usize,
}

#[derive(Debug, Clone, Default)]
pub struct HeightIndex {
    pub width: u16,
    pub heights: Vec<u16>,
    pub prefix: Vec<u32>,
    pub total: u32,
}

impl HeightIndex {
    pub fn rebuild(&mut self, width: u16, heights: Vec<u16>) {
        self.width = width;
        self.prefix.clear();
        self.prefix.reserve(heights.len());
        let mut sum: u32 = 0;
        for &h in &heights {
            self.prefix.push(sum);
            sum += h as u32;
        }
        self.heights = heights;
        self.total = sum;
    }

    pub fn block_top(&self, idx: usize) -> u32 {
        self.prefix.get(idx).copied().unwrap_or(self.total)
    }

    /// Binary search for the first block whose bottom > `row`.
    pub fn block_at_row(&self, row: u32) -> usize {
        if self.prefix.is_empty() {
            return 0;
        }
        let pos = self.prefix.partition_point(|&p| p <= row);
        pos.saturating_sub(1).min(self.prefix.len() - 1)
    }
}

pub struct Transcript {
    pub turns: Vec<Turn>,
    pub blocks: Vec<Block>,
    pub index: HeightIndex,
    pub scroll: Scroll,
    pub cursor: Option<BlockId>,
    pub find: Option<FindState>,
    pub thoughts_mode: ThoughtsMode,
    pub max_prose_width: u16,
    pub empty_recent_selected: usize,
    next_turn_id: TurnId,
    next_block_id: BlockId,
    next_code_num: u16,
    last_viewport_height: u16,
    last_viewport_width: u16,
}

impl Transcript {
    pub fn new(thoughts_mode: ThoughtsMode, max_prose_width: u16) -> Self {
        Self {
            turns: Vec::new(),
            blocks: Vec::new(),
            index: HeightIndex::default(),
            scroll: Scroll::Follow,
            cursor: None,
            find: None,
            thoughts_mode,
            max_prose_width: max_prose_width.clamp(40, 240),
            empty_recent_selected: 0,
            next_turn_id: 1,
            next_block_id: 1,
            next_code_num: 1,
            last_viewport_height: 20,
            last_viewport_width: 80,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.turns.is_empty()
    }

    pub fn clear(&mut self) {
        self.turns.clear();
        self.blocks.clear();
        self.index = HeightIndex::default();
        self.scroll = Scroll::Follow;
        self.cursor = None;
        self.find = None;
        self.next_code_num = 1;
    }

    pub fn load_conversation(&mut self, detail: &ConversationDetail) {
        self.clear();
        for t in &detail.turns {
            self.push_user_turn(t.user_prompt.clone(), Vec::new());
            let turn_id = self.begin_assistant_turn(t.model_id.clone());
            if let Some(ref th) = t.thoughts {
                if !th.trim().is_empty() {
                    self.append_thought_delta(turn_id, th);
                }
            }
            if !t.assistant_text.is_empty() {
                self.append_text_delta(turn_id, &t.assistant_text);
            }
            self.finish_assistant_turn(
                turn_id,
                TurnResult {
                    context: detail.last_context(),
                    text: t.assistant_text.clone(),
                    thoughts: t.thoughts.clone(),
                    sources: Vec::new(),
                    images: Vec::new(),
                    title: detail.title.clone(),
                    model_label: t.model_id.clone(),
                },
                false,
            );
        }
        self.scroll = Scroll::Follow;
    }

    pub fn push_user_turn(
        &mut self,
        prompt: String,
        attachments: Vec<(String, Option<u64>)>,
    ) -> TurnId {
        let turn_id = self.alloc_turn_id();
        let block_id = self.alloc_block_id();
        let clean = sanitize_text(&prompt);
        let collapsed = clean.lines().count() > 12;

        self.blocks.push(Block {
            id: block_id,
            turn: turn_id,
            kind: BlockKind::Prompt { text: clean },
            rev: 1,
            collapsed,
            cache: None,
        });

        self.turns.push(Turn {
            id: turn_id,
            role: Role::User,
            blocks: vec![block_id],
            raw: prompt,
            meta: TurnMeta {
                model_label: None,
                elapsed_secs: None,
                attachments,
            },
            status: TurnStatus::Done,
        });

        self.mark_unseen_if_anchored();
        turn_id
    }

    pub fn begin_assistant_turn(&mut self, model_label: Option<String>) -> TurnId {
        let turn_id = self.alloc_turn_id();
        let header_id = self.alloc_block_id();

        self.blocks.push(Block {
            id: header_id,
            turn: turn_id,
            kind: BlockKind::Header,
            rev: 1,
            collapsed: false,
            cache: None,
        });

        self.turns.push(Turn {
            id: turn_id,
            role: Role::Assistant,
            blocks: vec![header_id],
            raw: String::new(),
            meta: TurnMeta {
                model_label,
                elapsed_secs: None,
                attachments: Vec::new(),
            },
            status: TurnStatus::Streaming {
                phase: StreamPhase::Sending,
                started: Instant::now(),
            },
        });

        self.mark_unseen_if_anchored();
        turn_id
    }

    pub fn append_thought_delta(&mut self, turn_id: TurnId, delta: &str) {
        if delta.is_empty() {
            return;
        }
        let clean = sanitize_text(delta);
        if let Some(turn) = self.turns.iter_mut().find(|t| t.id == turn_id) {
            if let TurnStatus::Streaming { phase, .. } = &mut turn.status {
                *phase = StreamPhase::Thinking;
            }
        }
        self.bump_header_rev(turn_id);

        if self.thoughts_mode == ThoughtsMode::Hidden {
            // Still retain thought block (collapsed) so pressing `t` reveals it.
        }

        // Find or create Thoughts block right after Header
        if let Some(block) = self
            .blocks
            .iter_mut()
            .find(|b| b.turn == turn_id && matches!(b.kind, BlockKind::Thoughts { .. }))
        {
            if let BlockKind::Thoughts { text, streaming, .. } = &mut block.kind {
                text.push_str(&clean);
                *streaming = true;
            }
            block.rev += 1;
            block.cache = None;
        } else {
            let block_id = self.alloc_block_id();
            let collapsed = self.thoughts_mode != ThoughtsMode::Expanded;
            let insert_idx = self
                .blocks
                .iter()
                .position(|b| b.turn == turn_id && matches!(b.kind, BlockKind::Header))
                .map(|i| i + 1)
                .unwrap_or(self.blocks.len());
            self.blocks.insert(
                insert_idx,
                Block {
                    id: block_id,
                    turn: turn_id,
                    kind: BlockKind::Thoughts {
                        text: clean,
                        secs: None,
                        streaming: true,
                    },
                    rev: 1,
                    collapsed,
                    cache: None,
                },
            );
            if let Some(turn) = self.turns.iter_mut().find(|t| t.id == turn_id) {
                let pos = turn.blocks.len().min(1);
                turn.blocks.insert(pos, block_id);
            }
        }

        self.mark_unseen_if_anchored();
    }

    pub fn append_text_delta(&mut self, turn_id: TurnId, delta: &str) {
        if delta.is_empty() {
            return;
        }
        let started = self
            .turns
            .iter()
            .find(|t| t.id == turn_id)
            .and_then(|t| match t.status {
                TurnStatus::Streaming { started, .. } => Some(started),
                _ => None,
            });

        // Mark thinking complete once text starts arriving
        if let Some(th) = self
            .blocks
            .iter_mut()
            .find(|b| b.turn == turn_id && matches!(b.kind, BlockKind::Thoughts { .. }))
        {
            if let BlockKind::Thoughts {
                secs, streaming, ..
            } = &mut th.kind
            {
                if *streaming {
                    *streaming = false;
                    if secs.is_none() {
                        *secs = started.map(|s| s.elapsed().as_secs().max(1));
                    }
                    th.rev += 1;
                    th.cache = None;
                }
            }
        }

        let raw_snapshot = {
            let Some(turn) = self.turns.iter_mut().find(|t| t.id == turn_id) else {
                return;
            };
            if let TurnStatus::Streaming { phase, .. } = &mut turn.status {
                *phase = StreamPhase::Writing;
            }
            turn.raw.push_str(delta);
            turn.raw.clone()
        };

        self.bump_header_rev(turn_id);
        self.sync_markdown_blocks(turn_id, &raw_snapshot);
        self.mark_unseen_if_anchored();
    }

    pub fn finish_assistant_turn(&mut self, turn_id: TurnId, result: TurnResult, live_elapsed: bool) {
        let elapsed = if live_elapsed {
            self.turns
                .iter()
                .find(|t| t.id == turn_id)
                .and_then(|t| match t.status {
                    TurnStatus::Streaming { started, .. } => Some(started.elapsed().as_secs()),
                    _ => None,
                })
        } else {
            None
        };

        // Ensure full text is reflected even if a final chunk differed slightly
        if !result.text.is_empty() {
            if let Some(turn) = self.turns.iter_mut().find(|t| t.id == turn_id) {
                if turn.raw != result.text {
                    turn.raw = result.text.clone();
                }
            }
            self.sync_markdown_blocks(turn_id, &result.text);
        }

        // Finalize thoughts block
        if let Some(th) = self
            .blocks
            .iter_mut()
            .find(|b| b.turn == turn_id && matches!(b.kind, BlockKind::Thoughts { .. }))
        {
            if let BlockKind::Thoughts {
                secs, streaming, ..
            } = &mut th.kind
            {
                *streaming = false;
                if secs.is_none() && live_elapsed {
                    *secs = elapsed.map(|s| s.max(1));
                }
                th.rev += 1;
                th.cache = None;
            }
        }

        if let Some(turn) = self.turns.iter_mut().find(|t| t.id == turn_id) {
            turn.status = TurnStatus::Done;
            turn.meta.elapsed_secs = elapsed;
            if let Some(lbl) = result.model_label {
                if !lbl.is_empty() {
                    turn.meta.model_label = Some(lbl);
                }
            }
        }
        self.bump_header_rev(turn_id);

        // Sources block
        if !result.sources.is_empty() {
            let id = self.alloc_block_id();
            self.blocks.push(Block {
                id,
                turn: turn_id,
                kind: BlockKind::Sources(result.sources),
                rev: 1,
                collapsed: false,
                cache: None,
            });
            if let Some(turn) = self.turns.iter_mut().find(|t| t.id == turn_id) {
                turn.blocks.push(id);
            }
        }

        // Images block
        if !result.images.is_empty() {
            let id = self.alloc_block_id();
            self.blocks.push(Block {
                id,
                turn: turn_id,
                kind: BlockKind::Images(result.images),
                rev: 1,
                collapsed: false,
                cache: None,
            });
            if let Some(turn) = self.turns.iter_mut().find(|t| t.id == turn_id) {
                turn.blocks.push(id);
            }
        }

        self.mark_unseen_if_anchored();
    }

    pub fn stop_assistant_turn(&mut self, turn_id: TurnId) {
        self.end_turn_with_status(turn_id, TurnStatus::Stopped);
    }

    pub fn fail_assistant_turn(&mut self, turn_id: TurnId, err: String) {
        self.end_turn_with_status(turn_id, TurnStatus::Failed(sanitize_single_line(&err)));
    }

    fn end_turn_with_status(&mut self, turn_id: TurnId, status: TurnStatus) {
        if let Some(turn) = self.turns.iter_mut().find(|t| t.id == turn_id) {
            let elapsed = match turn.status {
                TurnStatus::Streaming { started, .. } => Some(started.elapsed().as_secs()),
                _ => None,
            };
            turn.meta.elapsed_secs = elapsed;
            turn.status = status.clone();
        }
        if let Some(th) = self
            .blocks
            .iter_mut()
            .find(|b| b.turn == turn_id && matches!(b.kind, BlockKind::Thoughts { .. }))
        {
            if let BlockKind::Thoughts { streaming, .. } = &mut th.kind {
                *streaming = false;
                th.rev += 1;
                th.cache = None;
            }
        }
        self.bump_header_rev(turn_id);

        let id = self.alloc_block_id();
        self.blocks.push(Block {
            id,
            turn: turn_id,
            kind: BlockKind::Status(status),
            rev: 1,
            collapsed: false,
            cache: None,
        });
        if let Some(turn) = self.turns.iter_mut().find(|t| t.id == turn_id) {
            turn.blocks.push(id);
        }
        self.mark_unseen_if_anchored();
    }

    /// Incrementally synchronize parsed Markdown blocks for an assistant turn,
    /// preserving existing BlockIds and cached wrappings for unchanged prefix blocks.
    fn sync_markdown_blocks(&mut self, turn_id: TurnId, raw: &str) {
        let parsed = parse_markdown_blocks(raw);

        // Locate existing Prose/Code blocks belonging to `turn_id`
        let existing_indices: Vec<usize> = self
            .blocks
            .iter()
            .enumerate()
            .filter(|(_, b)| {
                b.turn == turn_id && matches!(b.kind, BlockKind::Prose(_) | BlockKind::Code { .. })
            })
            .map(|(idx, _)| idx)
            .collect();

        // Update matching prefix in place; only invalidate cache when content changed
        let common = existing_indices.len().min(parsed.len());
        for i in 0..common {
            let b_idx = existing_indices[i];
            let next_md = &parsed[i];
            let unchanged = match (&self.blocks[b_idx].kind, next_md) {
                (BlockKind::Prose(old), md) if !matches!(md, MdBlock::Code { .. }) => old == md,
                (
                    BlockKind::Code {
                        lang: ol,
                        body: ob,
                        closed: oc,
                        ..
                    },
                    MdBlock::Code {
                        lang: nl,
                        body: nb,
                        closed: nc,
                    },
                ) => ol == nl && ob == nb && oc == nc,
                _ => false,
            };
            if !unchanged {
                let existing_num = match self.blocks[b_idx].kind {
                    BlockKind::Code { number, .. } => Some(number),
                    _ => None,
                };
                self.blocks[b_idx].kind = self.md_to_block_kind(next_md.clone(), existing_num);
                self.blocks[b_idx].rev += 1;
                self.blocks[b_idx].cache = None;
            }
        }

        // Remove any extra tail blocks if parsed shrank
        if existing_indices.len() > parsed.len() {
            for &b_idx in existing_indices[parsed.len()..].iter().rev() {
                let removed_id = self.blocks[b_idx].id;
                self.blocks.remove(b_idx);
                if let Some(turn) = self.turns.iter_mut().find(|t| t.id == turn_id) {
                    turn.blocks.retain(|&id| id != removed_id);
                }
            }
        }

        // Append newly created blocks right after the turn's last existing block
        if parsed.len() > existing_indices.len() {
            let mut insert_at = self
                .blocks
                .iter()
                .rposition(|b| b.turn == turn_id)
                .map(|i| i + 1)
                .unwrap_or(self.blocks.len());

            for md in &parsed[existing_indices.len()..] {
                let id = self.alloc_block_id();
                let kind = self.md_to_block_kind(md.clone(), None);
                self.blocks.insert(
                    insert_at,
                    Block {
                        id,
                        turn: turn_id,
                        kind,
                        rev: 1,
                        collapsed: false,
                        cache: None,
                    },
                );
                insert_at += 1;
                if let Some(turn) = self.turns.iter_mut().find(|t| t.id == turn_id) {
                    turn.blocks.push(id);
                }
            }
        }
    }

    fn md_to_block_kind(&mut self, md: MdBlock, existing_code_num: Option<u16>) -> BlockKind {
        match md {
            MdBlock::Code { lang, body, closed } => {
                let number = existing_code_num.unwrap_or_else(|| {
                    let n = self.next_code_num;
                    self.next_code_num = self.next_code_num.saturating_add(1);
                    n
                });
                BlockKind::Code {
                    lang,
                    number,
                    body,
                    closed,
                }
            }
            other => BlockKind::Prose(other),
        }
    }

    pub fn bump_streaming_headers(&mut self) {
        for b in &mut self.blocks {
            if matches!(b.kind, BlockKind::Header) {
                if let Some(turn) = self.turns.iter().find(|t| t.id == b.turn) {
                    if matches!(turn.status, TurnStatus::Streaming { .. }) {
                        b.rev += 1;
                        b.cache = None;
                    }
                }
            }
        }
    }

    fn bump_header_rev(&mut self, turn_id: TurnId) {
        if let Some(h) = self
            .blocks
            .iter_mut()
            .find(|b| b.turn == turn_id && matches!(b.kind, BlockKind::Header))
        {
            h.rev += 1;
            h.cache = None;
        }
    }

    fn alloc_turn_id(&mut self) -> TurnId {
        let id = self.next_turn_id;
        self.next_turn_id += 1;
        id
    }

    fn alloc_block_id(&mut self) -> BlockId {
        let id = self.next_block_id;
        self.next_block_id += 1;
        id
    }

    fn mark_unseen_if_anchored(&mut self) {
        if let Scroll::Anchored { unseen, .. } = &mut self.scroll {
            *unseen = true;
        }
    }

    // -------------------------------------------------------------------------
    // Scrolling & Navigation
    // -------------------------------------------------------------------------

    pub fn current_top_row(&self) -> u32 {
        let vh = self.last_viewport_height as u32;
        let max_top = self.index.total.saturating_sub(vh);
        match self.scroll {
            Scroll::Follow => max_top,
            Scroll::Anchored { block, offset, .. } => {
                if let Some(idx) = self.blocks.iter().position(|b| b.id == block) {
                    (self.index.block_top(idx) + offset as u32).min(max_top)
                } else {
                    max_top
                }
            }
        }
    }

    pub fn scroll_by(&mut self, delta: i32) {
        if self.blocks.is_empty() {
            return;
        }
        let vh = self.last_viewport_height as u32;
        let max_top = self.index.total.saturating_sub(vh);
        let cur = self.current_top_row() as i64;
        let next = (cur + delta as i64).clamp(0, max_top as i64) as u32;

        if next >= max_top {
            self.scroll = Scroll::Follow;
        } else {
            self.anchor_at_row(next);
        }
    }

    pub fn scroll_page(&mut self, pages: i8) {
        let step = (self.last_viewport_height.saturating_sub(2).max(4)) as i32;
        self.scroll_by(step * pages as i32);
    }

    pub fn scroll_top(&mut self) {
        if let Some(first) = self.blocks.first() {
            self.scroll = Scroll::Anchored {
                block: first.id,
                offset: 0,
                unseen: false,
            };
        }
    }

    pub fn scroll_bottom(&mut self) {
        self.scroll = Scroll::Follow;
    }

    fn anchor_at_row(&mut self, row: u32) {
        if self.blocks.is_empty() || self.index.prefix.is_empty() {
            return;
        }
        let idx = self.index.block_at_row(row);
        let top = self.index.block_top(idx);
        let offset = row.saturating_sub(top).min(u16::MAX as u32) as u16;
        let prev_unseen = match self.scroll {
            Scroll::Anchored { unseen, .. } => unseen,
            Scroll::Follow => false,
        };
        self.scroll = Scroll::Anchored {
            block: self.blocks[idx].id,
            offset,
            unseen: prev_unseen,
        };
    }

    pub fn has_unseen_output(&self) -> bool {
        matches!(self.scroll, Scroll::Anchored { unseen: true, .. })
    }

    pub fn ensure_cursor_on_focus(&mut self) {
        if self.cursor.is_some()
            && self
                .blocks
                .iter()
                .any(|b| Some(b.id) == self.cursor && b.is_cursor_eligible())
        {
            return;
        }
        // Pick first eligible block visible in the current viewport, or last eligible block
        let top = self.current_top_row();
        let bottom = top + self.last_viewport_height as u32;
        for (idx, b) in self.blocks.iter().enumerate() {
            if b.is_cursor_eligible() {
                let bt = self.index.block_top(idx);
                if bt >= top && bt < bottom {
                    self.cursor = Some(b.id);
                    return;
                }
            }
        }
        self.cursor = self
            .blocks
            .iter()
            .rev()
            .find(|b| b.is_cursor_eligible())
            .map(|b| b.id);
    }

    pub fn move_block_cursor(&mut self, dir: i8, prompts_only: bool) {
        let eligible: Vec<BlockId> = self
            .blocks
            .iter()
            .filter(|b| {
                if prompts_only {
                    matches!(b.kind, BlockKind::Prompt { .. })
                } else {
                    b.is_cursor_eligible()
                }
            })
            .map(|b| b.id)
            .collect();

        if eligible.is_empty() {
            return;
        }

        let next_id = match self.cursor.and_then(|c| eligible.iter().position(|&id| id == c)) {
            Some(pos) => {
                if dir > 0 {
                    eligible[(pos + 1).min(eligible.len() - 1)]
                } else {
                    eligible[pos.saturating_sub(1)]
                }
            }
            None => {
                if dir > 0 {
                    eligible[0]
                } else {
                    *eligible.last().unwrap()
                }
            }
        };

        self.cursor = Some(next_id);
        self.reveal_block(next_id);
    }

    fn reveal_block(&mut self, block_id: BlockId) {
        let Some(idx) = self.blocks.iter().position(|b| b.id == block_id) else {
            return;
        };
        let block_top = self.index.block_top(idx);
        let vh = self.last_viewport_height as u32;
        let view_top = self.current_top_row();
        let view_bottom = view_top + vh;

        if block_top < view_top || block_top >= view_bottom.saturating_sub(2) {
            let desired_top = block_top.saturating_sub(vh / 3);
            let max_top = self.index.total.saturating_sub(vh);
            if desired_top >= max_top {
                self.scroll = Scroll::Follow;
            } else {
                self.anchor_at_row(desired_top);
            }
        }
    }

    pub fn toggle_focused_block(&mut self) -> bool {
        let Some(id) = self.cursor else {
            return false;
        };
        self.toggle_block_by_id(id)
    }

    pub fn toggle_block_by_id(&mut self, id: BlockId) -> bool {
        let Some(b) = self.blocks.iter_mut().find(|b| b.id == id) else {
            return false;
        };
        if !b.is_collapsible() {
            return false;
        }
        b.collapsed = !b.collapsed;
        b.rev += 1;
        b.cache = None;
        true
    }

    pub fn toggle_all_thoughts(&mut self) -> ThoughtsMode {
        self.thoughts_mode = self.thoughts_mode.cycle_toggle();
        let collapsed = self.thoughts_mode != ThoughtsMode::Expanded;
        for b in &mut self.blocks {
            if matches!(b.kind, BlockKind::Thoughts { .. }) {
                b.collapsed = collapsed;
                b.rev += 1;
                b.cache = None;
            }
        }
        self.thoughts_mode
    }

    // -------------------------------------------------------------------------
    // Copy & Block Helpers
    // -------------------------------------------------------------------------

    pub fn extract_copy_focused_block(&self) -> Option<(String, &'static str)> {
        let id = self.cursor?;
        self.extract_copy_block_by_id(id)
    }

    pub fn extract_copy_block_by_id(&self, id: BlockId) -> Option<(String, &'static str)> {
        let b = self.blocks.iter().find(|b| b.id == id)?;
        match &b.kind {
            BlockKind::Code { body, .. } => Some((body.clone(), "code block")),
            BlockKind::Prompt { text } => Some((text.clone(), "prompt")),
            BlockKind::Thoughts { text, .. } => Some((text.clone(), "thoughts")),
            BlockKind::Sources(srcs) => {
                let s = srcs
                    .iter()
                    .map(|w| format!("{} — {}", w.title, w.url))
                    .collect::<Vec<_>>()
                    .join("\n");
                Some((s, "sources"))
            }
            BlockKind::Images(imgs) => {
                let s = imgs
                    .iter()
                    .map(|i| i.url.clone())
                    .collect::<Vec<_>>()
                    .join("\n");
                Some((s, "image URLs"))
            }
            _ => self.extract_turn_raw(b.turn).map(|s| (s, "message")),
        }
    }

    pub fn extract_copy_focused_turn(&self) -> Option<String> {
        let turn_id = self
            .cursor
            .and_then(|id| self.blocks.iter().find(|b| b.id == id).map(|b| b.turn))
            .or_else(|| self.turns.last().map(|t| t.id))?;
        self.extract_turn_raw(turn_id)
    }

    pub fn extract_turn_raw(&self, turn_id: TurnId) -> Option<String> {
        self.turns
            .iter()
            .find(|t| t.id == turn_id)
            .map(|t| t.raw.clone())
    }

    pub fn last_assistant_reply(&self) -> Option<String> {
        self.turns
            .iter()
            .rev()
            .find(|t| t.role == Role::Assistant && !t.raw.is_empty())
            .map(|t| t.raw.clone())
    }

    pub fn code_block_by_number(&self, number: u16) -> Option<String> {
        self.blocks.iter().find_map(|b| match &b.kind {
            BlockKind::Code {
                number: n, body, ..
            } if *n == number => Some(body.clone()),
            _ => None,
        })
    }

    pub fn last_code_block(&self) -> Option<String> {
        self.blocks.iter().rev().find_map(|b| match &b.kind {
            BlockKind::Code { body, .. } => Some(body.clone()),
            _ => None,
        })
    }

    pub fn focused_prompt_text(&self) -> Option<String> {
        if let Some(id) = self.cursor {
            if let Some(b) = self.blocks.iter().find(|b| b.id == id) {
                if let BlockKind::Prompt { text } = &b.kind {
                    return Some(text.clone());
                }
                // Fall back to the preceding user turn if focused on an assistant block
                if let Some(pos) = self.turns.iter().position(|t| t.id == b.turn) {
                    for t in self.turns[..=pos].iter().rev() {
                        if t.role == Role::User {
                            return Some(t.raw.clone());
                        }
                    }
                }
            }
        }
        self.turns
            .iter()
            .rev()
            .find(|t| t.role == Role::User)
            .map(|t| t.raw.clone())
    }

    pub fn focused_sources(&self) -> Option<&[WebSource]> {
        let turn_id = self
            .cursor
            .and_then(|id| self.blocks.iter().find(|b| b.id == id).map(|b| b.turn))
            .or_else(|| self.turns.last().map(|t| t.id))?;
        self.blocks.iter().find_map(|b| {
            if b.turn == turn_id {
                if let BlockKind::Sources(ref s) = b.kind {
                    return Some(s.as_slice());
                }
            }
            None
        })
    }

    pub fn focused_images(&self) -> Option<&[GeneratedImage]> {
        let turn_id = self
            .cursor
            .and_then(|id| self.blocks.iter().find(|b| b.id == id).map(|b| b.turn))
            .or_else(|| self.turns.last().map(|t| t.id))?;
        self.blocks.iter().find_map(|b| {
            if b.turn == turn_id {
                if let BlockKind::Images(ref imgs) = b.kind {
                    return Some(imgs.as_slice());
                }
            }
            None
        })
    }

    pub fn focused_failed_turn(&self) -> Option<TurnId> {
        if let Some(id) = self.cursor {
            if let Some(b) = self.blocks.iter().find(|b| b.id == id) {
                if matches!(b.kind, BlockKind::Status(TurnStatus::Failed(_))) {
                    return Some(b.turn);
                }
            }
        }
        self.turns
            .iter()
            .rev()
            .find(|t| matches!(t.status, TurnStatus::Failed(_)))
            .map(|t| t.id)
    }

    // -------------------------------------------------------------------------
    // Local Find
    // -------------------------------------------------------------------------

    pub fn open_find(&mut self) {
        if let Some(ref mut f) = self.find {
            f.active_input = true;
        } else {
            self.find = Some(FindState {
                active_input: true,
                query: String::new(),
                hits: Vec::new(),
                current: 0,
                hidden_in_thoughts: 0,
            });
        }
    }

    pub fn close_find(&mut self) {
        self.find = None;
    }

    pub fn recompute_find(&mut self) {
        let Some(query) = self.find.as_ref().map(|f| f.query.clone()) else {
            return;
        };
        if query.is_empty() {
            if let Some(ref mut f) = self.find {
                f.hits.clear();
                f.current = 0;
                f.hidden_in_thoughts = 0;
            }
            return;
        }

        let case_sensitive = query.chars().any(|c| c.is_uppercase());
        let needle = if case_sensitive {
            query.clone()
        } else {
            query.to_lowercase()
        };

        let mut hits = Vec::new();
        let mut hidden = 0usize;

        for b in &self.blocks {
            if let BlockKind::Thoughts { text, .. } = &b.kind {
                if b.collapsed {
                    let hay = if case_sensitive {
                        text.clone()
                    } else {
                        text.to_lowercase()
                    };
                    hidden += hay.matches(&needle).count();
                    continue;
                }
            }
            if let Some(ref wrapped) = b.cache {
                for (li, line_text) in wrapped.plain.iter().enumerate() {
                    let hay = if case_sensitive {
                        line_text.clone()
                    } else {
                        line_text.to_lowercase()
                    };
                    let mut start = 0;
                    while let Some(pos) = hay[start..].find(&needle) {
                        let abs = start + pos;
                        hits.push(FindHit {
                            block: b.id,
                            line: li as u16,
                            byte_range: abs..(abs + needle.len()),
                        });
                        start = abs + needle.len().max(1);
                    }
                }
            }
        }

        if let Some(ref mut f) = self.find {
            f.hits = hits;
            f.hidden_in_thoughts = hidden;
            if f.current >= f.hits.len() {
                f.current = 0;
            }
        }
    }

    pub fn find_step(&mut self, dir: i8) {
        let hit_target = {
            let Some(ref mut f) = self.find else {
                return;
            };
            if f.hits.is_empty() {
                return;
            }
            if dir > 0 {
                f.current = (f.current + 1) % f.hits.len();
            } else if f.current == 0 {
                f.current = f.hits.len() - 1;
            } else {
                f.current -= 1;
            }
            f.hits.get(f.current).cloned()
        };

        if let Some(hit) = hit_target {
            if let Some(idx) = self.blocks.iter().position(|b| b.id == hit.block) {
                let row = self.index.block_top(idx) + hit.line as u32;
                let vh = self.last_viewport_height as u32;
                let desired = row.saturating_sub(vh / 2);
                let max_top = self.index.total.saturating_sub(vh);
                if desired >= max_top {
                    self.scroll = Scroll::Follow;
                } else {
                    self.anchor_at_row(desired);
                }
            }
        }
    }

    // -------------------------------------------------------------------------
    // Wrapping & Rendering
    // -------------------------------------------------------------------------

    pub fn ensure_wrapped(
        &mut self,
        viewport_width: u16,
        narrow: bool,
        transcript_focused: bool,
        theme: &Theme,
        icons: &Icons,
        spinner_tick: u64,
    ) {
        let width = viewport_width.max(16);
        let old_width = self.last_viewport_width;
        let old_heights = if old_width != width {
            Some(self.index.heights.clone())
        } else {
            None
        };
        self.last_viewport_width = width;

        let margin = if narrow { 1usize } else { 2usize };
        let full_content_w = (width as usize).saturating_sub(margin + 1).max(12);
        let prose_w = full_content_w.min(self.max_prose_width as usize);

        let cursor_id = if transcript_focused {
            self.cursor
        } else {
            None
        };
        let thoughts_hidden = self.thoughts_mode == ThoughtsMode::Hidden;

        // Snapshot turn lookup metadata to avoid borrow conflicts
        let mut heights = Vec::with_capacity(self.blocks.len());
        let mut any_rebuilt = false;

        for idx in 0..self.blocks.len() {
            let block_id = self.blocks[idx].id;
            let turn_id = self.blocks[idx].turn;
            let is_focused_block = cursor_id == Some(block_id);

            let is_tail_streaming = self
                .turns
                .iter()
                .find(|t| t.id == turn_id)
                .map(|t| {
                    matches!(
                        t.status,
                        TurnStatus::Streaming {
                            phase: StreamPhase::Writing,
                            ..
                        }
                    ) && t.blocks.last() == Some(&block_id)
                })
                .unwrap_or(false);

            let needs_wrap = match &self.blocks[idx].cache {
                Some(w) => {
                    w.width != width
                        || w.rev != self.blocks[idx].rev
                        || w.focused != is_focused_block
                        || w.narrow != narrow
                        || is_tail_streaming
                }
                None => true,
            };

            if needs_wrap {
                any_rebuilt = true;
                let turn_ref = self.turns.iter().find(|t| t.id == turn_id);
                let prev_turn_id = idx.checked_sub(1).map(|p| self.blocks[p].turn);
                let is_first_block_of_turn = prev_turn_id != Some(turn_id);
                let is_first_overall = idx == 0;

                let wrapped = render_block(
                    &self.blocks[idx],
                    turn_ref,
                    is_first_overall,
                    is_first_block_of_turn,
                    is_focused_block,
                    is_tail_streaming,
                    thoughts_hidden,
                    width,
                    margin,
                    prose_w,
                    full_content_w,
                    narrow,
                    theme,
                    icons,
                    spinner_tick,
                );
                heights.push(wrapped.lines.len() as u16);
                self.blocks[idx].cache = Some(wrapped);
            } else if let Some(ref w) = self.blocks[idx].cache {
                heights.push(w.lines.len() as u16);
            }
        }

        // Scale scroll anchor offset on terminal width resize
        if let Some(old_h) = old_heights {
            if let Scroll::Anchored {
                block,
                ref mut offset,
                ..
            } = self.scroll
            {
                if let Some(pos) = self.blocks.iter().position(|b| b.id == block) {
                    let oh = old_h.get(pos).copied().unwrap_or(1).max(1) as u32;
                    let nh = heights.get(pos).copied().unwrap_or(1).max(1) as u32;
                    *offset = ((*offset as u32) * nh / oh).min(nh.saturating_sub(1)) as u16;
                }
            }
        }

        if any_rebuilt || self.index.width != width || self.index.heights.len() != heights.len() {
            self.index.rebuild(width, heights);
            if self.find.is_some() {
                self.recompute_find();
            }
        }
    }

    pub fn render(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        narrow: bool,
        transcript_focused: bool,
        theme: &Theme,
        icons: &Icons,
        spinner_tick: u64,
        layout: &mut FrameLayout,
    ) {
        if area.width < 8 || area.height == 0 {
            return;
        }
        self.last_viewport_height = area.height;
        self.ensure_wrapped(
            area.width,
            narrow,
            transcript_focused,
            theme,
            icons,
            spinner_tick,
        );

        let vh = area.height as u32;
        let max_top = self.index.total.saturating_sub(vh);
        let top_row = self.current_top_row();
        if matches!(self.scroll, Scroll::Anchored { .. }) && top_row >= max_top {
            self.scroll = Scroll::Follow;
        }

        let start_block = self.index.block_at_row(top_row);
        let end_row = top_row + vh;

        let mut visible_lines: Vec<Line<'static>> = Vec::with_capacity(area.height as usize);
        let cursor_id = if transcript_focused {
            self.cursor
        } else {
            None
        };

        let find_snapshot = self.find.as_ref().map(|f| {
            (
                f.query.clone(),
                f.hits.get(f.current).map(|h| (h.block, h.line)),
            )
        });

        for b_idx in start_block..self.blocks.len() {
            let b_top = self.index.block_top(b_idx);
            if b_top >= end_row {
                break;
            }
            let block = &self.blocks[b_idx];
            let Some(ref wrapped) = block.cache else {
                continue;
            };
            let is_cursor = cursor_id == Some(block.id);

            // Register click targets for collapsible blocks & code copy headers
            if let Some(hdr_off) = wrapped.header_row_offset {
                let abs_row = b_top + hdr_off as u32;
                if abs_row >= top_row && abs_row < end_row {
                    let screen_y = area.y + (abs_row - top_row) as u16;
                    if block.is_collapsible() {
                        layout.push_hit(
                            Rect::new(area.x, screen_y, area.width, 1),
                            ClickTarget::ToggleBlock(block.id),
                        );
                    }
                    if let Some(ref cols) = wrapped.copy_hint_cols {
                        let x = area.x + cols.start;
                        let w = cols.end.saturating_sub(cols.start);
                        layout.push_hit(
                            Rect::new(x, screen_y, w, 1),
                            ClickTarget::CopyBlock(block.id),
                        );
                    }
                }
            }

            let first_line_in_block = top_row.saturating_sub(b_top) as usize;
            for (li, line) in wrapped.lines.iter().enumerate().skip(first_line_in_block) {
                if visible_lines.len() >= area.height as usize {
                    break;
                }
                let mut rendered = line.clone();

                // Apply local find highlight if active
                if let Some((ref q, current_hit)) = find_snapshot {
                    if !q.is_empty() {
                        if let Some(plain_line) = wrapped.plain.get(li) {
                            let is_cur = current_hit == Some((block.id, li as u16));
                            if let Some(hl) = highlight_find_line(plain_line, q, is_cur, theme) {
                                rendered = hl;
                            }
                        }
                    }
                }

                // Draw accent focus bar `┃` in column 0 for focused transcript block
                if is_cursor && !rendered.spans.is_empty() {
                    let is_spacer = wrapped
                        .plain
                        .get(li)
                        .map(|s| s.trim().is_empty())
                        .unwrap_or(false);
                    if !is_spacer {
                        rendered = with_focus_gutter(rendered, icons.focus_bar, theme.accent);
                    }
                }

                visible_lines.push(rendered);
            }
        }

        frame.render_widget(Paragraph::new(visible_lines), area);

        // Draw subtle right-edge scrollbar thumb when content exceeds viewport
        if self.index.total > vh && area.width >= 20 && area.height >= 4 {
            let thumb_h = ((vh * vh) / self.index.total.max(1)).clamp(1, vh) as u16;
            let track = area.height.saturating_sub(thumb_h);
            let thumb_y = if max_top == 0 {
                0
            } else {
                ((top_row as u64 * track as u64) / max_top as u64) as u16
            };
            let sb_x = area.x + area.width - 1;
            let buf = frame.buffer_mut();
            for row in 0..area.height {
                let y = area.y + row;
                if row >= thumb_y && row < thumb_y + thumb_h {
                    if let Some(cell) = buf.cell_mut((sb_x, y)) {
                        cell.set_symbol("┃").set_style(theme.muted);
                    }
                }
            }
        }
    }
}

fn with_focus_gutter(mut line: Line<'static>, bar: &'static str, style: Style) -> Line<'static> {
    // Replace first leading space with the accent bar so content never shifts horizontally
    if let Some(first) = line.spans.first_mut() {
        if let Some(rest) = first.content.strip_prefix(' ') {
            let rest_owned = rest.to_string();
            let orig_style = first.style;
            first.content = bar.into();
            first.style = style;
            if !rest_owned.is_empty() {
                line.spans.insert(1, Span::styled(rest_owned, orig_style));
            }
            return line;
        }
    }
    line.spans.insert(0, Span::styled(bar, style));
    line
}

fn highlight_find_line(
    plain: &str,
    query: &str,
    is_current: bool,
    theme: &Theme,
) -> Option<Line<'static>> {
    let case_sensitive = query.chars().any(|c| c.is_uppercase());
    let hay = if case_sensitive {
        plain.to_string()
    } else {
        plain.to_lowercase()
    };
    let needle = if case_sensitive {
        query.to_string()
    } else {
        query.to_lowercase()
    };
    if !hay.contains(&needle) {
        return None;
    }

    // Walk char indices safely (case folding could differ in bytes for non-ASCII)
    let hl_style = if is_current {
        theme.find_current
    } else {
        theme.find_match
    };
    let mut spans = Vec::new();
    let mut pos = 0;
    while pos < plain.len() {
        if let Some(rel) = hay[pos..].find(&needle) {
            let start = pos + rel;
            let end = (start + needle.len()).min(plain.len());
            if !plain.is_char_boundary(start) || !plain.is_char_boundary(end) {
                break;
            }
            if start > pos {
                spans.push(Span::styled(plain[pos..start].to_string(), theme.fg));
            }
            spans.push(Span::styled(plain[start..end].to_string(), hl_style));
            pos = end;
        } else {
            spans.push(Span::styled(plain[pos..].to_string(), theme.fg));
            break;
        }
    }
    Some(Line::from(spans))
}

#[allow(clippy::too_many_arguments)]
fn render_block(
    block: &Block,
    turn: Option<&Turn>,
    is_first_overall: bool,
    is_first_block_of_turn: bool,
    is_focused: bool,
    is_tail_streaming: bool,
    thoughts_hidden: bool,
    width: u16,
    margin: usize,
    prose_w: usize,
    full_w: usize,
    narrow: bool,
    theme: &Theme,
    icons: &Icons,
    spinner_tick: u64,
) -> Wrapped {
    let pad = " ".repeat(margin);
    let mut lines: Vec<Line<'static>> = Vec::new();
    let mut plain: Vec<String> = Vec::new();
    let mut header_row_offset: Option<u16> = None;
    let mut copy_hint_cols: Option<Range<u16>> = None;

    let push_blank = |lines: &mut Vec<Line<'static>>, plain: &mut Vec<String>| {
        lines.push(Line::from(""));
        plain.push(String::new());
    };

    // Hide thoughts entirely when user chose `ui.thoughts = "hidden"` and didn't expand it
    if matches!(block.kind, BlockKind::Thoughts { .. }) && thoughts_hidden && block.collapsed {
        return Wrapped {
            width,
            rev: block.rev,
            focused: is_focused,
            narrow,
            lines,
            plain,
            header_row_offset: None,
            copy_hint_cols: None,
        };
    }

    // Top spacing between turns / blocks
    if !is_first_overall {
        if is_first_block_of_turn {
            push_blank(&mut lines, &mut plain);
        } else if !matches!(
            block.kind,
            BlockKind::Header | BlockKind::Thoughts { .. } | BlockKind::Prose(MdBlock::ListItem { .. })
        ) {
            push_blank(&mut lines, &mut plain);
        }
    }

    match &block.kind {
        BlockKind::Prompt { text } => {
            header_row_offset = Some(lines.len() as u16);
            let bar_prefix = vec![
                Span::raw(pad.clone()),
                Span::styled(format!("{} ", icons.user_bar), theme.user_bar),
            ];
            let content_w = prose_w.saturating_sub(2).max(10);

            let raw_lines: Vec<&str> = text.split('\n').collect();
            let display_text = if block.collapsed && raw_lines.len() > 12 {
                raw_lines[..10].join("\n")
            } else {
                text.clone()
            };

            let (mut ls, mut ps) = wrap_plain_lines(
                &display_text,
                theme.fg,
                content_w,
                bar_prefix.clone(),
                bar_prefix.clone(),
            );
            lines.append(&mut ls);
            plain.append(&mut ps);

            if block.collapsed && raw_lines.len() > 12 {
                let hidden = raw_lines.len() - 10;
                let line = Line::from(vec![
                    Span::raw(pad.clone()),
                    Span::styled(format!("{} ", icons.user_bar), theme.user_bar),
                    Span::styled(
                        format!("{} {hidden} more lines (⏎ expand)", icons.ellipsis),
                        theme.muted,
                    ),
                ]);
                plain.push(spans_plain(&line.spans));
                lines.push(line);
            }

            if let Some(t) = turn {
                if !t.meta.attachments.is_empty() {
                    let mut spans = vec![
                        Span::raw(pad.clone()),
                        Span::styled(format!("{} ", icons.user_bar), theme.user_bar),
                    ];
                    for (idx, (name, size)) in t.meta.attachments.iter().enumerate() {
                        if idx > 0 {
                            spans.push(Span::raw(" "));
                        }
                        spans.push(Span::styled("[", theme.muted));
                        spans.push(Span::styled(name.clone(), theme.chip_name));
                        if let Some(sz) = size {
                            spans.push(Span::styled(
                                format!(" {}", format_bytes_short(*sz)),
                                theme.chip_size,
                            ));
                        }
                        spans.push(Span::styled("]", theme.muted));
                    }
                    plain.push(spans_plain(&spans));
                    lines.push(Line::from(spans));
                }
            }
        }

        BlockKind::Header => {
            let mut spans = vec![
                Span::raw(pad.clone()),
                Span::styled(format!("{} ", icons.spark), theme.brand_spark),
                Span::styled("Gemini", theme.assistant_name),
            ];

            if let Some(t) = turn {
                if let Some(ref model) = t.meta.model_label {
                    let display_model = if narrow {
                        abbreviate_model(model)
                    } else {
                        model.clone()
                    };
                    spans.push(Span::styled(format!("  {display_model}"), theme.model_badge));
                }

                match &t.status {
                    TurnStatus::Streaming { phase, started } => {
                        let spin = icons.spinner_frame(spinner_tick);
                        let secs = started.elapsed().as_secs();
                        let label = match phase {
                            StreamPhase::Sending => "sending",
                            StreamPhase::Thinking => "thinking",
                            StreamPhase::Writing => "writing",
                        };
                        let spin_style = match phase {
                            StreamPhase::Thinking => theme.thought,
                            _ => theme.accent,
                        };
                        spans.push(Span::styled(format!(" {spin} "), spin_style));
                        spans.push(Span::styled(
                            format!("{label} {} {}", icons.dot, format_elapsed(secs)),
                            theme.muted,
                        ));
                    }
                    TurnStatus::Done => {
                        if let Some(secs) = t.meta.elapsed_secs {
                            spans.push(Span::styled(
                                format!(" {} {}", icons.dot, format_elapsed(secs)),
                                theme.muted,
                            ));
                        }
                    }
                    _ => {}
                }
            }

            plain.push(spans_plain(&spans));
            lines.push(Line::from(spans));
        }

        BlockKind::Thoughts {
            text,
            secs,
            streaming,
        } => {
            header_row_offset = Some(lines.len() as u16);
            let words = text.split_whitespace().count();

            if *streaming && block.collapsed {
                // Single live thought summary line while streaming
                let latest = text
                    .lines()
                    .rev()
                    .find(|l| !l.trim().is_empty())
                    .map(|l| sanitize_single_line(l))
                    .unwrap_or_default();
                let budget = prose_w.saturating_sub(4).max(10);
                let preview = truncate_end(&latest, budget, icons.ellipsis);
                let line = Line::from(vec![
                    Span::raw(pad.clone()),
                    Span::styled(format!("{} ", icons.thought_bar), theme.thought_gutter),
                    Span::styled(preview, theme.thought),
                ]);
                plain.push(spans_plain(&line.spans));
                lines.push(line);
            } else {
                let caret = if block.collapsed {
                    icons.collapsed
                } else {
                    icons.expanded
                };
                let time_part = match secs {
                    Some(s) => format!("Thought for {}", format_elapsed(*s)),
                    None => "Thought".to_string(),
                };
                let header = Line::from(vec![
                    Span::raw(pad.clone()),
                    Span::styled(format!("{caret} {time_part}"), theme.thought),
                    Span::styled(format!(" {} {words} words", icons.dot), theme.muted),
                ]);
                plain.push(spans_plain(&header.spans));
                lines.push(header);

                if !block.collapsed {
                    let gutter = vec![
                        Span::raw(pad.clone()),
                        Span::styled(format!("{} ", icons.thought_bar), theme.thought_gutter),
                    ];
                    let (mut ls, mut ps) = wrap_plain_lines(
                        text,
                        theme.thought,
                        prose_w.saturating_sub(2).max(10),
                        gutter.clone(),
                        gutter,
                    );
                    lines.append(&mut ls);
                    plain.append(&mut ps);
                }
            }
        }

        BlockKind::Prose(md) => {
            match md {
                MdBlock::Heading { level, text } => {
                    let style = match level {
                        1 => theme.h1,
                        2 => theme.h2,
                        _ => theme.h3,
                    };
                    let spans = parse_inline_spans(text, style, theme);
                    let pfx = vec![Span::raw(pad.clone())];
                    let (mut ls, mut ps) = wrap_styled_spans(&spans, prose_w, pfx.clone(), pfx);
                    lines.append(&mut ls);
                    plain.append(&mut ps);
                }
                MdBlock::Paragraph(text) => {
                    let spans = parse_inline_spans(text, theme.fg, theme);
                    let pfx = vec![Span::raw(pad.clone())];
                    let (mut ls, mut ps) = wrap_styled_spans(&spans, prose_w, pfx.clone(), pfx);
                    lines.append(&mut ls);
                    plain.append(&mut ps);
                }
                MdBlock::ListItem {
                    indent,
                    marker,
                    text,
                } => {
                    let extra = " ".repeat((*indent).min(8));
                    let m_str = format!("{extra}{marker} ");
                    let cont_str = " ".repeat(m_str.width());
                    let first_pfx = vec![
                        Span::raw(pad.clone()),
                        Span::styled(m_str.clone(), theme.bullet),
                    ];
                    let cont_pfx = vec![Span::raw(format!("{pad}{cont_str}"))];
                    let spans = parse_inline_spans(text, theme.fg, theme);
                    let cw = prose_w.saturating_sub(m_str.width()).max(10);
                    let (mut ls, mut ps) = wrap_styled_spans(&spans, cw, first_pfx, cont_pfx);
                    lines.append(&mut ls);
                    plain.append(&mut ps);
                }
                MdBlock::Blockquote(text) => {
                    let gutter = vec![
                        Span::raw(pad.clone()),
                        Span::styled("│ ", theme.quote_bar),
                    ];
                    let spans = parse_inline_spans(text, theme.quote_text, theme);
                    let cw = prose_w.saturating_sub(2).max(10);
                    let (mut ls, mut ps) = wrap_styled_spans(&spans, cw, gutter.clone(), gutter);
                    lines.append(&mut ls);
                    plain.append(&mut ps);
                }
                MdBlock::Rule => {
                    let rule_w = prose_w.min(48);
                    let line = Line::from(vec![
                        Span::raw(pad.clone()),
                        Span::styled("─".repeat(rule_w), theme.code_fence),
                    ]);
                    plain.push(spans_plain(&line.spans));
                    lines.push(line);
                }
                MdBlock::Table { headers, rows } => {
                    render_table(headers, rows, &pad, full_w, theme, icons, &mut lines, &mut plain);
                }
                MdBlock::Code { .. } => {}
            }
        }

        BlockKind::Code {
            lang,
            number,
            body,
            closed,
        } => {
            header_row_offset = Some(lines.len() as u16);
            let label = lang.as_deref().unwrap_or("code");

            if narrow {
                // Compact gutter-only fence on narrow terminals (< 80 cols)
                let hdr = Line::from(vec![
                    Span::raw(pad.clone()),
                    Span::styled("─ ", theme.code_fence),
                    Span::styled(label.to_string(), theme.code_lang),
                    Span::styled(format!(" #{number}"), theme.muted),
                ]);
                plain.push(spans_plain(&hdr.spans));
                lines.push(hdr);
            } else {
                // Open-right fence: `╭─ rust ──────────────── 1 · y copy`
                let right_tag = if is_focused {
                    format!(" {number} {} y copy", icons.dot)
                } else {
                    format!(" {number}")
                };
                let left_text = format!("╭─ {label} ");
                let fence_w = full_w.min(96);
                let fill_w = fence_w
                    .saturating_sub(left_text.width() + right_tag.width())
                    .max(3);

                let copy_start = (margin + left_text.width() + fill_w) as u16;
                let copy_end = copy_start + right_tag.width() as u16;
                copy_hint_cols = Some(copy_start..copy_end);

                let hdr = Line::from(vec![
                    Span::raw(pad.clone()),
                    Span::styled("╭─ ", theme.code_fence),
                    Span::styled(label.to_string(), theme.code_lang),
                    Span::styled(format!(" {}", "─".repeat(fill_w)), theme.code_fence),
                    Span::styled(
                        right_tag,
                        if is_focused {
                            theme.accent_bold
                        } else {
                            theme.accent
                        },
                    ),
                ]);
                plain.push(spans_plain(&hdr.spans));
                lines.push(hdr);
            }

            let code_w = full_w.saturating_sub(2).max(10);
            let gutter = vec![
                Span::raw(pad.clone()),
                Span::styled("│ ", theme.code_fence),
            ];
            let clean_body = sanitize_text(body);
            for raw_line in clean_body.split('\n') {
                if raw_line.is_empty() {
                    plain.push(spans_plain(&gutter));
                    lines.push(Line::from(gutter.clone()));
                } else {
                    let hl = highlight_code_line(raw_line, lang.as_deref(), theme);
                    let (mut ls, mut ps) =
                        wrap_styled_spans(&hl, code_w, gutter.clone(), gutter.clone());
                    lines.append(&mut ls);
                    plain.append(&mut ps);
                }
            }

            if !narrow && *closed {
                let bot_w = full_w.min(48);
                let bot = Line::from(vec![
                    Span::raw(pad.clone()),
                    Span::styled(format!("╰{}", "─".repeat(bot_w)), theme.code_fence),
                ]);
                plain.push(spans_plain(&bot.spans));
                lines.push(bot);
            }
        }

        BlockKind::Sources(sources) => {
            let mut spans = vec![
                Span::raw(pad.clone()),
                Span::styled("Sources  ", theme.h1),
            ];
            for (idx, src) in sources.iter().enumerate() {
                if idx > 0 {
                    spans.push(Span::raw("   "));
                }
                let num = superscript(idx + 1);
                let domain = extract_domain(&src.url);
                let title = truncate_end(&sanitize_single_line(&src.title), 28, icons.ellipsis);
                spans.push(Span::styled(format!("{num} "), theme.accent_bold));
                spans.push(Span::styled(domain, theme.link_domain));
                if !title.is_empty() {
                    spans.push(Span::styled(format!(" {} ", icons.dot), theme.muted));
                    spans.push(Span::styled(title, theme.link));
                }
            }
            let (mut ls, mut ps) = wrap_styled_spans(
                &spans,
                full_w,
                vec![],
                vec![Span::raw(format!("{pad}         "))],
            );
            lines.append(&mut ls);
            plain.append(&mut ps);
        }

        BlockKind::Images(images) => {
            render_image_cards(images, &pad, full_w, theme, icons, &mut lines, &mut plain);
        }

        BlockKind::Status(status) => match status {
            TurnStatus::Stopped => {
                let line = Line::from(vec![
                    Span::raw(pad.clone()),
                    Span::styled(format!("{} stopped", icons.stopped), theme.muted),
                ]);
                plain.push(spans_plain(&line.spans));
                lines.push(line);
            }
            TurnStatus::Failed(msg) => {
                let line = Line::from(vec![
                    Span::raw(pad.clone()),
                    Span::styled(
                        format!("{} {msg} {} r retry", icons.error, icons.dot),
                        theme.danger,
                    ),
                ]);
                plain.push(spans_plain(&line.spans));
                lines.push(line);
            }
            _ => {}
        },
    }

    // Append steady streaming cursor `▍` at the end of the active open tail block
    if is_tail_streaming {
        if let Some(last) = lines.last_mut() {
            last.spans.push(Span::styled(icons.stream_cursor, theme.accent));
        }
        if let Some(last_p) = plain.last_mut() {
            last_p.push_str(icons.stream_cursor);
        }
    }

    Wrapped {
        width,
        rev: block.rev,
        focused: is_focused,
        narrow,
        lines,
        plain,
        header_row_offset,
        copy_hint_cols,
    }
}

#[allow(clippy::too_many_arguments)]
fn render_table(
    headers: &[String],
    rows: &[Vec<String>],
    pad: &str,
    full_w: usize,
    theme: &Theme,
    icons: &Icons,
    lines: &mut Vec<Line<'static>>,
    plain: &mut Vec<String>,
) {
    let cols = headers.len().max(1);
    let mut col_widths = vec![3usize; cols];
    for (c, h) in headers.iter().enumerate() {
        col_widths[c] = col_widths[c].max(h.width());
    }
    for row in rows {
        for (c, cell) in row.iter().take(cols).enumerate() {
            col_widths[c] = col_widths[c].max(cell.width());
        }
    }

    // Constrain total table width cleanly; truncate wide cells with `…`
    let sep_overhead = (cols.saturating_sub(1)) * 3;
    let avail = full_w.saturating_sub(sep_overhead).max(cols * 4);
    let total_raw: usize = col_widths.iter().sum();
    let mut truncated = false;
    if total_raw > avail {
        truncated = true;
        let max_each = (avail / cols).max(6);
        for w in &mut col_widths {
            if *w > max_each {
                *w = max_each;
            }
        }
    }

    let format_row = |cells: &[String], style: Style| -> Line<'static> {
        let mut spans = vec![Span::raw(pad.to_string())];
        for (c, w) in col_widths.iter().enumerate() {
            if c > 0 {
                spans.push(Span::styled(" │ ", theme.muted));
            }
            let text = cells.get(c).map(|s| s.as_str()).unwrap_or("");
            let cut = truncate_end(text, *w, icons.ellipsis);
            let pad_r = w.saturating_sub(cut.width());
            spans.push(Span::styled(format!("{cut}{}", " ".repeat(pad_r)), style));
        }
        Line::from(spans)
    };

    let hdr_line = format_row(headers, theme.h2);
    plain.push(spans_plain(&hdr_line.spans));
    lines.push(hdr_line);

    let sep_str = col_widths
        .iter()
        .map(|w| "─".repeat(*w))
        .collect::<Vec<_>>()
        .join("─┼─");
    let sep_line = Line::from(vec![
        Span::raw(pad.to_string()),
        Span::styled(sep_str, theme.code_fence),
    ]);
    plain.push(spans_plain(&sep_line.spans));
    lines.push(sep_line);

    for row in rows {
        let rl = format_row(row, theme.fg);
        plain.push(spans_plain(&rl.spans));
        lines.push(rl);
    }

    if truncated {
        let hint = Line::from(vec![
            Span::raw(pad.to_string()),
            Span::styled(
                format!("{} table clipped · y copy as markdown", icons.ellipsis),
                theme.muted,
            ),
        ]);
        plain.push(spans_plain(&hint.spans));
        lines.push(hint);
    }
}

fn render_image_cards(
    images: &[GeneratedImage],
    pad: &str,
    full_w: usize,
    theme: &Theme,
    icons: &Icons,
    lines: &mut Vec<Line<'static>>,
    plain: &mut Vec<String>,
) {
    let card_w = 32usize.min(full_w.saturating_sub(2).max(20));
    let per_row = ((full_w + 1) / (card_w + 1)).max(1);

    for (chunk_idx, chunk) in images.chunks(per_row).enumerate() {
        let mut r0 = vec![Span::raw(pad.to_string())];
        let mut r1 = vec![Span::raw(pad.to_string())];
        let mut r2 = vec![Span::raw(pad.to_string())];
        let mut r3 = vec![Span::raw(pad.to_string())];

        for (i, img) in chunk.iter().enumerate() {
            if i > 0 {
                r0.push(Span::raw(" "));
                r1.push(Span::raw(" "));
                r2.push(Span::raw(" "));
                r3.push(Span::raw(" "));
            }
            let num = chunk_idx * per_row + i + 1;
            let title_tag = format!(" image {num} ");
            let inner = card_w.saturating_sub(2);
            let top_fill = inner.saturating_sub(title_tag.width());

            r0.push(Span::styled(
                format!("╭{title_tag}{}╮", "─".repeat(top_fill)),
                theme.muted,
            ));

            let desc_raw = if !img.alt.is_empty() {
                &img.alt
            } else if !img.title.is_empty() {
                &img.title
            } else {
                "Generated image"
            };
            let desc = truncate_end(&sanitize_single_line(desc_raw), inner.saturating_sub(2), icons.ellipsis);
            let desc_pad = inner.saturating_sub(desc.width() + 1);
            r1.push(Span::styled("│ ", theme.muted));
            r1.push(Span::styled(desc, theme.fg));
            r1.push(Span::styled(format!("{}│", " ".repeat(desc_pad)), theme.muted));

            let actions = format!("o open {} s save", icons.dot);
            let act = truncate_end(&actions, inner.saturating_sub(2), icons.ellipsis);
            let act_pad = inner.saturating_sub(act.width() + 1);
            r2.push(Span::styled("│ ", theme.muted));
            r2.push(Span::styled(act, theme.accent));
            r2.push(Span::styled(format!("{}│", " ".repeat(act_pad)), theme.muted));

            r3.push(Span::styled(format!("╰{}╯", "─".repeat(inner)), theme.muted));
        }

        for row in [r0, r1, r2, r3] {
            plain.push(spans_plain(&row));
            lines.push(Line::from(row));
        }
    }
}

fn superscript(n: usize) -> String {
    const DIGITS: [char; 10] = ['⁰', '¹', '²', '³', '⁴', '⁵', '⁶', '⁷', '⁸', '⁹'];
    n.to_string()
        .chars()
        .map(|c| {
            c.to_digit(10)
                .map(|d| DIGITS[d as usize])
                .unwrap_or(c)
        })
        .collect()
}

fn extract_domain(url: &str) -> String {
    let stripped = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .unwrap_or(url);
    let host = stripped.split('/').next().unwrap_or(stripped);
    host.strip_prefix("www.").unwrap_or(host).to_string()
}

pub fn abbreviate_model(label: &str) -> String {
    let s = label
        .replace("4 ", "")
        .replace("(medium)", "·med")
        .replace("(high)", "·hi")
        .replace("(low)", "·lo")
        .replace(" ", "");
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streaming_and_scroll_anchor_stay_stable() {
        let mut tr = Transcript::new(ThoughtsMode::Collapsed, 100);
        let theme = Theme::ansi();
        let icons = Icons::unicode();

        tr.push_user_turn("Hello Gemini".into(), vec![]);
        let tid = tr.begin_assistant_turn(Some("4 Neon".into()));
        tr.append_thought_delta(tid, "Planning answer...");
        tr.append_text_delta(tid, "Here is code:\n\n```rust\nfn main() {}\n```");

        tr.ensure_wrapped(80, false, false, &theme, &icons, 0);
        assert!(tr.index.total > 0);
        assert_eq!(tr.code_block_by_number(1).as_deref(), Some("fn main() {}"));

        // Anchor at top, append more text -> unseen pill activates
        tr.scroll_top();
        tr.append_text_delta(tid, "\n\nMore explanation text.");
        assert!(tr.has_unseen_output());
        tr.scroll_bottom();
        assert!(!tr.has_unseen_output());
    }
}
