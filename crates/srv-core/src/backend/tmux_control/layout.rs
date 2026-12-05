//! The layout string of `%layout-change` and `list-windows -F "#{window_layout}"`:
//! `b25d,80x24,0,0,0`, or with splits `020a,80x24,0,0{40x24,0,0,1,39x24,41,0,2}`.
//!
//! A string is a four hex digit checksum, a comma, and a cell. A cell is `WxH,x,y` followed by
//! either `,pane-id` (a pane), or `{cell,cell,...}` (children side by side), or `[cell,cell,...]`
//! (children stacked).

use std::fmt;

use super::ids::{parse_u32, PaneId};

/// Deepest nesting read: a window of this many nested splits has no pane left a cell to draw in.
pub const MAX_DEPTH: usize = 32;
/// Most cells read from one string.
pub const MAX_CELLS: usize = 4096;

/// A parsed layout string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    /// The checksum the string carried.
    pub checksum: u16,
    pub root: LayoutCell,
}

/// One rectangle of a layout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayoutCell {
    pub width: u32,
    pub height: u32,
    pub x: u32,
    pub y: u32,
    pub content: CellContent,
}

/// What a cell holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CellContent {
    Pane(PaneId),
    /// `{...}`: the children sit side by side.
    LeftRight(Vec<LayoutCell>),
    /// `[...]`: the children are stacked.
    TopBottom(Vec<LayoutCell>),
}

/// Why a layout string was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutError {
    /// Not the `xxxx,` checksum prefix.
    NoChecksum,
    /// The checksum is not the one of the rest of the string.
    BadChecksum { found: u16, computed: u16 },
    /// A cell is not `WxH,x,y` with numbers.
    BadCell,
    /// A split without its closing bracket, or the wrong one.
    Unbalanced,
    /// Text after the last cell.
    TrailingText,
    /// More than [`MAX_DEPTH`] nested splits.
    TooDeep,
    /// More than [`MAX_CELLS`] cells.
    TooManyCells,
}

impl fmt::Display for LayoutError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoChecksum => f.write_str("layout has no checksum"),
            Self::BadChecksum { found, computed } => {
                write!(f, "layout checksum {found:04x} is not {computed:04x}")
            }
            Self::BadCell => f.write_str("layout cell is malformed"),
            Self::Unbalanced => f.write_str("layout split is not closed"),
            Self::TrailingText => f.write_str("text after the layout"),
            Self::TooDeep => f.write_str("layout is nested too deep"),
            Self::TooManyCells => f.write_str("layout has too many cells"),
        }
    }
}

impl std::error::Error for LayoutError {}

/// tmux's `layout_checksum`: a 16-bit rotate-and-add over the bytes of the cell text.
pub fn checksum(cells: &str) -> u16 {
    cells.bytes().fold(0u16, |csum, b| {
        let rotated = (csum >> 1) | ((csum & 1) << 15);
        rotated.wrapping_add(u16::from(b))
    })
}

impl Layout {
    /// Reads a layout string and checks its checksum.
    pub fn parse(s: &str) -> Result<Layout, LayoutError> {
        let layout = Self::parse_unchecked(s)?;
        let computed = checksum(&s[5..]);
        if computed != layout.checksum {
            return Err(LayoutError::BadChecksum {
                found: layout.checksum,
                computed,
            });
        }
        Ok(layout)
    }

    /// Reads a layout string without checking its checksum.
    pub fn parse_unchecked(s: &str) -> Result<Layout, LayoutError> {
        let bytes = s.as_bytes();
        let hex = bytes.get(..4).ok_or(LayoutError::NoChecksum)?;
        if bytes.get(4) != Some(&b',') || !hex.iter().all(u8::is_ascii_hexdigit) {
            return Err(LayoutError::NoChecksum);
        }
        let checksum = u16::from_str_radix(&s[..4], 16).map_err(|_| LayoutError::NoChecksum)?;
        let mut reader = Reader {
            s: bytes,
            pos: 5,
            cells: 0,
        };
        let root = reader.cell(0)?;
        if reader.pos != bytes.len() {
            return Err(LayoutError::TrailingText);
        }
        Ok(Layout { checksum, root })
    }

    /// The panes in reading order.
    pub fn pane_ids(&self) -> Vec<PaneId> {
        fn walk(cell: &LayoutCell, out: &mut Vec<PaneId>) {
            match &cell.content {
                CellContent::Pane(id) => out.push(*id),
                CellContent::LeftRight(kids) | CellContent::TopBottom(kids) => {
                    kids.iter().for_each(|k| walk(k, out));
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.root, &mut out);
        out
    }

    /// The cell text without the checksum, `80x24,0,0,0`.
    pub fn cells_string(&self) -> String {
        let mut out = String::new();
        write_cell(&self.root, &mut out);
        out
    }
}

/// The whole string, with a checksum computed for it (the one the layout was read with is not
/// reused, so an edited layout prints a valid string).
impl fmt::Display for Layout {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let cells = self.cells_string();
        write!(f, "{:04x},{cells}", checksum(&cells))
    }
}

fn write_cell(cell: &LayoutCell, out: &mut String) {
    out.push_str(&format!(
        "{}x{},{},{}",
        cell.width, cell.height, cell.x, cell.y
    ));
    let (open, close, kids) = match &cell.content {
        CellContent::Pane(id) => {
            out.push_str(&format!(",{}", id.0));
            return;
        }
        CellContent::LeftRight(kids) => ('{', '}', kids),
        CellContent::TopBottom(kids) => ('[', ']', kids),
    };
    out.push(open);
    for (i, kid) in kids.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        write_cell(kid, out);
    }
    out.push(close);
}

struct Reader<'a> {
    s: &'a [u8],
    pos: usize,
    cells: usize,
}

impl Reader<'_> {
    fn peek(&self) -> Option<u8> {
        self.s.get(self.pos).copied()
    }

    fn eat(&mut self, b: u8) -> bool {
        if self.peek() == Some(b) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn number(&mut self) -> Result<u32, LayoutError> {
        let start = self.pos;
        while self.peek().is_some_and(|b| b.is_ascii_digit()) {
            self.pos += 1;
        }
        parse_u32(&self.s[start..self.pos]).ok_or(LayoutError::BadCell)
    }

    fn cell(&mut self, depth: usize) -> Result<LayoutCell, LayoutError> {
        if depth > MAX_DEPTH {
            return Err(LayoutError::TooDeep);
        }
        self.cells += 1;
        if self.cells > MAX_CELLS {
            return Err(LayoutError::TooManyCells);
        }
        let width = self.number()?;
        if !self.eat(b'x') {
            return Err(LayoutError::BadCell);
        }
        let height = self.number()?;
        let (x, y) = self.origin()?;
        let content = match self.peek() {
            Some(b'{') => CellContent::LeftRight(self.children(b'{', b'}', depth)?),
            Some(b'[') => CellContent::TopBottom(self.children(b'[', b']', depth)?),
            _ => CellContent::Pane(self.pane_id()?),
        };
        Ok(LayoutCell {
            width,
            height,
            x,
            y,
            content,
        })
    }

    fn origin(&mut self) -> Result<(u32, u32), LayoutError> {
        if !self.eat(b',') {
            return Err(LayoutError::BadCell);
        }
        let x = self.number()?;
        if !self.eat(b',') {
            return Err(LayoutError::BadCell);
        }
        Ok((x, self.number()?))
    }

    /// `,N` after a leaf's origin. tmux 3.x always writes the id, so a leaf without one is
    /// refused (an old layout without ids would make `,N` ambiguous with the next sibling).
    fn pane_id(&mut self) -> Result<PaneId, LayoutError> {
        if !self.eat(b',') {
            return Err(LayoutError::BadCell);
        }
        Ok(PaneId(self.number()?))
    }

    fn children(
        &mut self,
        open: u8,
        close: u8,
        depth: usize,
    ) -> Result<Vec<LayoutCell>, LayoutError> {
        self.eat(open);
        let mut kids = Vec::new();
        loop {
            kids.push(self.cell(depth + 1)?);
            if self.eat(b',') {
                continue;
            }
            if self.eat(close) {
                return Ok(kids);
            }
            return Err(LayoutError::Unbalanced);
        }
    }
}
