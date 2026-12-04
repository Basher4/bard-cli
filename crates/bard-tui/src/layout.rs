use crate::action::BlockId;
use ratatui::layout::Rect;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Breakpoint {
    Wide,   // >= 110 cols
    Medium, // 80..=109 cols
    Narrow, // < 80 cols
}

impl Breakpoint {
    pub fn from_width(cols: u16) -> Self {
        if cols >= 110 {
            Self::Wide
        } else if cols >= 80 {
            Self::Medium
        } else {
            Self::Narrow
        }
    }
}

#[derive(Debug, Clone)]
pub enum ClickTarget {
    SidebarRow(usize),
    EmptyRecentRow(usize),
    ToggleBlock(BlockId),
    CopyBlock(BlockId),
    RemoveChip(usize),
    ScrollToBottom,
}

#[derive(Debug, Clone)]
pub struct HitRegion {
    pub rect: Rect,
    pub target: ClickTarget,
}

/// Geometry computed every draw pass and reused for mouse hit-testing.
#[derive(Debug, Clone, Default)]
pub struct FrameLayout {
    pub area: Rect,
    pub breakpoint: Option<Breakpoint>,
    pub compact_height: bool,
    pub sidebar_visible: bool,
    pub sidebar_is_drawer: bool,

    pub header: Rect,
    pub sidebar: Rect,
    pub sidebar_divider: Rect,
    pub transcript: Rect,
    pub find_bar: Rect,
    pub composer_rule: Rect,
    pub composer_chips: Rect,
    pub composer_input: Rect,
    pub status_bar: Rect,

    pub hit_regions: Vec<HitRegion>,
}

impl FrameLayout {
    pub fn compute(
        area: Rect,
        sidebar_open: bool,
        sidebar_pref: &str,
        has_find_bar: bool,
        has_chips: bool,
        desired_input_rows: u16,
    ) -> Self {
        let bp = Breakpoint::from_width(area.width);
        let compact_height = area.height < 24;

        let sidebar_visible = match sidebar_pref {
            "never" => false,
            "always" => sidebar_open,
            _ => match bp {
                Breakpoint::Wide => sidebar_open,
                Breakpoint::Medium | Breakpoint::Narrow => sidebar_open,
            },
        };
        let sidebar_is_drawer = sidebar_visible && bp != Breakpoint::Wide;

        let mut layout = Self {
            area,
            breakpoint: Some(bp),
            compact_height,
            sidebar_visible,
            sidebar_is_drawer,
            ..Self::default()
        };

        if area.width < 10 || area.height < 6 {
            return layout;
        }

        // Reserve bottom status bar (1 row).
        let status_h = 1u16;
        let body_h = area.height.saturating_sub(status_h);
        layout.status_bar = Rect::new(area.x, area.y + body_h, area.width, status_h);

        // Split horizontally on Wide when persistent sidebar is visible.
        let main_rect = if sidebar_visible && !sidebar_is_drawer {
            let sw = if area.width >= 140 { 34 } else { 30 };
            let sw = sw.min(area.width.saturating_sub(40));
            layout.sidebar = Rect::new(area.x, area.y, sw, body_h);
            layout.sidebar_divider = Rect::new(area.x + sw, area.y, 1, body_h);
            Rect::new(
                area.x + sw + 1,
                area.y,
                area.width.saturating_sub(sw + 1),
                body_h,
            )
        } else {
            Rect::new(area.x, area.y, area.width, body_h)
        };

        // Top bar (1 row unless compact_height)
        let header_h = if compact_height { 0 } else { 1 };
        if header_h > 0 {
            layout.header = Rect::new(main_rect.x, main_rect.y, main_rect.width, 1);
        }

        let after_header_y = main_rect.y + header_h;
        let avail_h = main_rect.height.saturating_sub(header_h);

        // Composer height budget: rule (1) + chips (0..1) + input (1..cap)
        let max_input = if compact_height {
            3
        } else {
            ((area.height as f32 * 0.40) as u16).clamp(1, 8)
        };
        let input_h = desired_input_rows.clamp(1, max_input);
        let chips_h = if has_chips { 1 } else { 0 };
        let rule_h = 1u16;
        let find_h = if has_find_bar { 1 } else { 0 };

        let bottom_stack = rule_h + chips_h + input_h + find_h;
        let transcript_h = avail_h.saturating_sub(bottom_stack);

        layout.transcript = Rect::new(main_rect.x, after_header_y, main_rect.width, transcript_h);

        let mut y = after_header_y + transcript_h;
        if find_h > 0 {
            layout.find_bar = Rect::new(main_rect.x, y, main_rect.width, 1);
            y += 1;
        }
        layout.composer_rule = Rect::new(main_rect.x, y, main_rect.width, 1);
        y += 1;
        if chips_h > 0 {
            layout.composer_chips = Rect::new(main_rect.x, y, main_rect.width, 1);
            y += 1;
        }
        let actual_input_h = (after_header_y + avail_h).saturating_sub(y).max(1);
        layout.composer_input = Rect::new(main_rect.x, y, main_rect.width, actual_input_h);

        // Compute drawer rect for Medium / Narrow
        if sidebar_is_drawer {
            let drawer_y = area.y + header_h;
            let drawer_h = body_h.saturating_sub(header_h);
            layout.sidebar = match bp {
                Breakpoint::Medium => {
                    let w = 32u16.min(area.width.saturating_sub(4));
                    Rect::new(area.x + 1, drawer_y, w, drawer_h.saturating_sub(1))
                }
                Breakpoint::Narrow | Breakpoint::Wide => {
                    Rect::new(area.x, drawer_y, area.width, drawer_h)
                }
            };
        }

        layout
    }

    pub fn push_hit(&mut self, rect: Rect, target: ClickTarget) {
        if rect.width > 0 && rect.height > 0 {
            self.hit_regions.push(HitRegion { rect, target });
        }
    }

    pub fn hit_test(&self, col: u16, row: u16) -> Option<&ClickTarget> {
        // Check newest regions first (e.g., pills/chips over background).
        for region in self.hit_regions.iter().rev() {
            if rect_contains(region.rect, col, row) {
                return Some(&region.target);
            }
        }
        None
    }
}

pub fn rect_contains(r: Rect, col: u16, row: u16) -> bool {
    r.width > 0
        && r.height > 0
        && col >= r.x
        && col < r.x.saturating_add(r.width)
        && row >= r.y
        && row < r.y.saturating_add(r.height)
}

/// Overlay geometry matching Opus 5.5 spec:
/// - Below 80 cols: full-screen minus 1-cell margin.
/// - Otherwise: positioned ~20% from top so list grows downward and input stays at eye level.
pub fn overlay_rect_picker(area: Rect, item_count: usize) -> Rect {
    if area.width < 80 {
        return Rect::new(
            area.x + 1,
            area.y + 1,
            area.width.saturating_sub(2),
            area.height.saturating_sub(2),
        );
    }
    let w = ((area.width as f32 * 0.6) as u16).clamp(50, 72).min(area.width.saturating_sub(4));
    let max_h = ((area.height as f32 * 0.65) as u16).max(8);
    let desired_h = (item_count as u16).saturating_add(5).clamp(8, max_h);
    let h = desired_h.min(area.height.saturating_sub(2));
    let x = area.x + (area.width.saturating_sub(w)) / 2;
    let top_offset = ((area.height as f32 * 0.18) as u16).min(area.height.saturating_sub(h));
    Rect::new(x, area.y + top_offset, w, h)
}

pub fn overlay_rect_wide(area: Rect, target_w: u16, target_h_pct: f32) -> Rect {
    if area.width < 80 {
        return Rect::new(
            area.x + 1,
            area.y + 1,
            area.width.saturating_sub(2),
            area.height.saturating_sub(2),
        );
    }
    let w = target_w.min(area.width.saturating_sub(4));
    let h = ((area.height as f32 * target_h_pct) as u16)
        .clamp(10, area.height.saturating_sub(3));
    let x = area.x + (area.width.saturating_sub(w)) / 2;
    let y = area.y + (area.height.saturating_sub(h)) / 2;
    Rect::new(x, y, w, h)
}

pub fn overlay_rect_confirm(area: Rect) -> Rect {
    let w = 54u16.min(area.width.saturating_sub(4));
    let h = 8u16.min(area.height.saturating_sub(2));
    let x = area.x + (area.width.saturating_sub(w)) / 2;
    let y = area.y + (area.height.saturating_sub(h)) / 2;
    Rect::new(x, y, w, h)
}
