// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Linux legacy X11 `XEmbed` tray fallback (`SPEC_HEADLESS_TRAY_2026_12_19.md` §1.1).
//!
//! Used only when no StatusNotifier host answers and an X11 system-tray manager owns the
//! `_NET_SYSTEM_TRAY_S<screen>` selection. Pure X11 through `x11rb`'s Rust connection: no GTK or
//! Xlib main loop. The icon is a plain 22x22 window, and its menu is a small override-redirect
//! popup drawn with X core font text (flat items, headings, separators and nested submenus).
//! A tray that is restarted (a panel reload) is followed: the icon docks into the new one.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

use x11rb::connection::Connection;
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ChangeGCAux, ChangeWindowAttributesAux, ClientMessageData, ClientMessageEvent, ColormapAlloc, ConnectionExt as _,
    CreateGCAux, CreateWindowAux, EventMask, GrabMode, GrabStatus, ImageFormat, PropMode, Rectangle, Screen,
    Visualid, Window, WindowClass,
};
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;
use x11rb::{CURRENT_TIME, NONE};

use crate::{IconSource, MenuEntry, TrayHandle, TrayHost};

/// XEmbed system-tray opcodes/constants (`_NET_SYSTEM_TRAY_OPCODE`).
const SYSTEM_TRAY_REQUEST_DOCK: u32 = 0;
/// The tray icon window size in pixels (the usual panel tray slot).
const ICON_SIZE: u32 = 22;
/// The color the 24-bit icon is flattened over when the tray manager does not advertise a 32-bit
/// visual.
const FLATTEN_BG_RGB: [u8; 3] = [0x2b, 0x2b, 0x2b];

const ROW_H: u16 = 18;
const SEP_H: u16 = 7;
const TEXT_X: i16 = 10;
const TEXT_RIGHT_PAD: i16 = 12;

const MENU_BG: u32 = 0x002b2b2b;
const MENU_BORDER: u32 = 0x001a1a1a;
const MENU_FG: u32 = 0x00f0f0f0;
const MENU_MUTED: u32 = 0x00c8c8c8;
const MENU_DISABLED: u32 = 0x00888888;
const MENU_HOVER: u32 = 0x003d6fb4;
const MENU_SEP: u32 = 0x00555555;

fn conn_err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn intern(conn: &RustConnection, name: &[u8]) -> Result<Atom, String> {
    conn.intern_atom(false, name).map_err(conn_err)?.reply().map_err(conn_err).map(|r| r.atom)
}

fn selection_atom_name(screen: usize) -> String {
    format!("_NET_SYSTEM_TRAY_S{screen}")
}

/// Whether an X11 system-tray manager owns `_NET_SYSTEM_TRAY_S<screen>` right now.
pub(crate) fn manager_available() -> bool {
    match x11rb::connect(None) {
        Ok((conn, screen_num)) => match selection_owner(&conn, screen_num) {
            Ok(owner) => owner != NONE,
            Err(_) => false,
        },
        Err(_) => false,
    }
}

fn selection_owner(conn: &RustConnection, screen_num: usize) -> Result<Window, String> {
    let name = selection_atom_name(screen_num);
    let selection = intern(conn, name.as_bytes())?;
    let reply = conn.get_selection_owner(selection).map_err(conn_err)?.reply().map_err(conn_err)?;
    Ok(reply.owner)
}

fn tray_visual_id(conn: &RustConnection, owner: Window, atom: Atom) -> Option<Visualid> {
    // The system-tray spec types `_NET_SYSTEM_TRAY_VISUAL` as VISUALID, not CARDINAL.
    let reply = conn.get_property(false, owner, atom, AtomEnum::VISUALID, 0, 1).ok()?.reply().ok()?;
    let visual = reply.value32()?.next().filter(|v| *v != 0);
    visual
}

fn visual_depth(screen: &Screen, visual: Visualid) -> Option<u8> {
    screen
        .allowed_depths
        .iter()
        .find_map(|d| d.visuals.iter().any(|v| v.visual_id == visual).then_some(d.depth))
}

fn escape_keycode(conn: &RustConnection) -> Option<u8> {
    let setup = conn.setup();
    let min = setup.min_keycode;
    let count = setup.max_keycode.saturating_sub(min).saturating_add(1);
    let reply = conn.get_keyboard_mapping(min, count).ok()?.reply().ok()?;
    let per = reply.keysyms_per_keycode as usize;
    if per == 0 {
        return None;
    }
    for (i, row) in reply.keysyms.chunks(per).enumerate() {
        if row.first().copied() == Some(0x1b) || row.first().copied() == Some(0xff1b) {
            let code = min as usize + i;
            if code <= 255 {
                return Some(code as u8);
            }
        }
    }
    None
}

/// Spawn the XEmbed icon on its own thread. Failure means there is no icon (the caller logs one
/// information line); it never touches the server.
pub(crate) fn spawn(host: Arc<dyn TrayHost>) -> Result<(TrayHandle, mpsc::Receiver<String>), String> {
    let (tx, rx) = mpsc::channel::<String>();
    let (ready_tx, ready_rx) = mpsc::channel::<Result<(), String>>();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_thread = stop.clone();
    std::thread::Builder::new()
        .name("agentmux-tray-xembed".into())
        .spawn(move || match XEmbed::start(host, tx) {
            Ok(embed) => {
                let _ = ready_tx.send(Ok(()));
                embed.run(&stop_thread);
            }
            Err(e) => {
                let _ = ready_tx.send(Err(e));
            }
        })
        .map_err(conn_err)?;

    match ready_rx.recv_timeout(crate::READY_TIMEOUT) {
        Ok(Ok(())) => {
            let stop_shutdown = stop.clone();
            let handle = TrayHandle::with_shutdown(
                || {},
                move || {
                    stop_shutdown.store(true, Ordering::SeqCst);
                },
            );
            Ok((handle, rx))
        }
        Ok(Err(e)) => Err(e),
        Err(_) => {
            stop.store(true, Ordering::SeqCst);
            Err("XEmbed tray did not start within the ready timeout".to_string())
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum RowKind {
    Heading,
    Item { id: String, enabled: bool },
    Separator,
    Submenu { items: Vec<MenuEntry> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Row {
    label: String,
    kind: RowKind,
    height: u16,
}

struct Popup {
    window: Window,
    x: i16,
    y: i16,
    width: u16,
    height: u16,
    rows: Vec<Row>,
    tops: Vec<i16>,
    hover: Option<usize>,
}

enum PopupOutcome {
    Action(String),
    /// A submenu closed; its parent stays open.
    Dismissed,
    CloseAll,
}

type PopupRect = (i16, i16, u16, u16);

/// The X core font (`fixed`) is 8-bit: fold the few Unicode punctuation marks the menu model
/// uses (em/en dashes, ellipsis) to ASCII and everything else to `?`.
fn normalize_text(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '&' if chars.peek() == Some(&'&') => {
                chars.next();
                out.push('&');
            }
            '—' | '–' | '−' | '•' | '·' => out.push('-'),
            '…' => out.push_str("..."),
            '‘' | '’' => out.push('\''),
            '“' | '”' => out.push('"'),
            c if c.is_ascii_graphic() || c == ' ' => out.push(c),
            '\n' | '\t' | '\r' => out.push(' '),
            _ => out.push('?'),
        }
    }
    out
}

fn display_label(label: &str, checked: Option<bool>, submenu: bool) -> String {
    let mut text = normalize_text(label);
    if let Some(checked) = checked {
        text = format!("{} {}", if checked { "[x]" } else { "[ ]" }, text);
    }
    if submenu {
        text.push_str(" >");
    }
    text
}

fn build_rows(entries: &[MenuEntry]) -> Vec<Row> {
    entries
        .iter()
        .map(|entry| match entry {
            MenuEntry::Separator => Row { label: String::new(), kind: RowKind::Separator, height: SEP_H },
            MenuEntry::Submenu { label, items } => Row {
                label: display_label(label, None, true),
                kind: RowKind::Submenu { items: items.clone() },
                height: ROW_H,
            },
            MenuEntry::Item { id, label, enabled, checked } => {
                let heading = id.is_empty() && !*enabled;
                Row {
                    label: display_label(label, *checked, false),
                    kind: if heading {
                        RowKind::Heading
                    } else {
                        RowKind::Item { id: id.clone(), enabled: *enabled }
                    },
                    height: ROW_H,
                }
            }
        })
        .collect()
}

fn row_tops(rows: &[Row]) -> Vec<i16> {
    let mut y = 0i16;
    rows.iter()
        .map(|r| {
            let top = y;
            y += r.height as i16;
            top
        })
        .collect()
}

fn row_at(rows: &[Row], tops: &[i16], y: i16) -> Option<usize> {
    if y < 0 {
        return None;
    }
    let yu = y as u16;
    for (i, row) in rows.iter().enumerate() {
        let top = tops[i] as u16;
        if yu >= top && yu < top + row.height {
            return Some(i);
        }
    }
    None
}

fn menu_size(text_widths: &[i16], rows: &[Row]) -> (u16, u16) {
    let widest = text_widths.iter().copied().max().unwrap_or(0).max(40);
    let width = (widest + TEXT_X * 2 + TEXT_RIGHT_PAD).clamp(80, 720) as u16;
    let height = rows.iter().map(|r| r.height).sum::<u16>().max(4);
    (width, height)
}

fn source_rgba(source: IconSource) -> (Vec<u8>, u32, u32) {
    match source {
        IconSource::Rgba { rgba, width, height, .. } => (rgba, width, height),
        IconSource::Resource { .. } => match crate::icons::linux_brand_source() {
            IconSource::Rgba { rgba, width, height, .. } => (rgba, width, height),
            IconSource::Resource { .. } => (crate::icons::fallback_rgba([0xFF, 0x8A, 0x00, 0xFF]), 16, 16),
        },
    }
}

fn scale_rgba(src: &[u8], sw: u32, sh: u32, size: u32) -> Vec<u8> {
    let (sw, sh, n) = (sw as usize, sh as usize, size as usize);
    let mut out = vec![0u8; n * n * 4];
    if sw == 0 || sh == 0 || src.len() < sw * sh * 4 {
        return out;
    }
    for y in 0..n {
        for x in 0..n {
            let (x0, x1) = (x * sw / n, ((x + 1) * sw / n).max(x * sw / n + 1).min(sw));
            let (y0, y1) = (y * sh / n, ((y + 1) * sh / n).max(y * sh / n + 1).min(sh));
            let mut acc = [0u32; 4];
            let mut cnt = 0u32;
            for sy in y0..y1 {
                for sx in x0..x1 {
                    let i = (sy * sw + sx) * 4;
                    for c in 0..4 {
                        acc[c] += src[i + c] as u32;
                    }
                    cnt += 1;
                }
            }
            let o = (y * n + x) * 4;
            for c in 0..4 {
                out[o + c] = (acc[c] / cnt.max(1)) as u8;
            }
        }
    }
    out
}

/// RGBA → premultiplied ARGB (little-endian bytes B,G,R,A) for a 32-bit tray visual.
fn pixels_argb_premultiplied(rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(rgba.len());
    for px in rgba.chunks_exact(4) {
        let a = px[3] as u32;
        let prem = |c: u8| ((c as u32 * a + 127) / 255) as u8;
        out.extend_from_slice(&[prem(px[2]), prem(px[1]), prem(px[0]), px[3]]);
    }
    out
}

/// RGBA → opaque BGRX (little-endian) over `bg_rgb`.
fn pixels_bgrx_over(rgba: &[u8], bg_rgb: [u8; 3]) -> Vec<u8> {
    let mut out = Vec::with_capacity(rgba.len());
    for px in rgba.chunks_exact(4) {
        let a = px[3] as u32;
        let inv = 255 - a;
        let mix = |c: u8, b: u8| ((c as u32 * a + b as u32 * inv + 127) / 255) as u8;
        out.extend_from_slice(&[mix(px[2], bg_rgb[2]), mix(px[1], bg_rgb[1]), mix(px[0], bg_rgb[0]), 0]);
    }
    out
}

fn rgb_pixel(rgb: [u8; 3]) -> u32 {
    ((rgb[0] as u32) << 16) | ((rgb[1] as u32) << 8) | rgb[2] as u32
}

/// The system-tray protocol's dock message: the event window is the selection owner (the
/// manager), and `data.l[2]` is the icon window to embed.
fn dock_message(owner: Window, icon: Window, opcode: Atom) -> ClientMessageEvent {
    ClientMessageEvent::new(
        32,
        owner,
        opcode,
        ClientMessageData::from([CURRENT_TIME, SYSTEM_TRAY_REQUEST_DOCK, icon, 0, 0]),
    )
}

/// What a change on the X server means for the docked icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TrayChange {
    /// A tray took the selection (a panel that was restarted): dock into it.
    Dock(Window),
    /// The tray let the icon go and the server put it back on the root window: hide it until a tray returns.
    LetGo,
    /// The icon's window went with the tray: make another.
    IconDestroyed,
}

/// `manager` is the `MANAGER` atom a new tray announces itself with, `selection` this screen's tray selection.
fn tray_change(ev: &Event, root: Window, icon: Window, manager: Atom, selection: Atom) -> Option<TrayChange> {
    match ev {
        Event::ClientMessage(e) if e.window == root && e.type_ == manager && e.format == 32 => {
            let [_, of, tray, ..] = e.data.as_data32();
            (of == selection && tray != NONE).then_some(TrayChange::Dock(tray))
        }
        Event::ReparentNotify(e) if e.window == icon && e.parent == root => Some(TrayChange::LetGo),
        Event::DestroyNotify(e) if e.window == icon => Some(TrayChange::IconDestroyed),
        _ => None,
    }
}

struct Atoms {
    /// A new tray announces itself on the root window with a `MANAGER` message naming `selection`.
    manager: Atom,
    selection: Atom,
    opcode: Atom,
    xembed_info: Atom,
    tray_visual: Atom,
    net_wm_name: Atom,
    utf8_string: Atom,
}

fn open_tray() -> Result<(RustConnection, Screen, Window, Atoms), String> {
    let (conn, screen_num) = x11rb::connect(None).map_err(|e| format!("X11 connect: {e}"))?;
    let screen = conn
        .setup()
        .roots
        .get(screen_num)
        .ok_or_else(|| "X11 screen missing".to_string())?
        .clone();
    let selection = intern(&conn, selection_atom_name(screen_num).as_bytes())?;
    let owner = conn.get_selection_owner(selection).map_err(conn_err)?.reply().map_err(conn_err)?.owner;
    if owner == NONE {
        return Err("no X11 system-tray manager owns the selection".to_string());
    }
    let atoms = Atoms {
        manager: intern(&conn, b"MANAGER")?,
        selection,
        opcode: intern(&conn, b"_NET_SYSTEM_TRAY_OPCODE")?,
        xembed_info: intern(&conn, b"_XEMBED_INFO")?,
        tray_visual: intern(&conn, b"_NET_SYSTEM_TRAY_VISUAL")?,
        net_wm_name: intern(&conn, b"_NET_WM_NAME")?,
        utf8_string: intern(&conn, b"UTF8_STRING")?,
    };
    Ok((conn, screen, owner, atoms))
}

struct IconSetup {
    window: Window,
    gc: u32,
    data: Vec<u8>,
    depth: u8,
}

fn setup_icon(
    conn: &RustConnection,
    screen: &Screen,
    owner: Window,
    atoms: &Atoms,
    host: &dyn TrayHost,
) -> Result<IconSetup, String> {
    let argb_visual = tray_visual_id(conn, owner, atoms.tray_visual).filter(|v| visual_depth(screen, *v) == Some(32));
    let (depth, visual, colormap) = match argb_visual {
        Some(v) => {
            let cmap = conn.generate_id().map_err(conn_err)?;
            conn.create_colormap(ColormapAlloc::NONE, cmap, screen.root, v).map_err(conn_err)?;
            (32u8, v, Some(cmap))
        }
        None => (screen.root_depth, screen.root_visual, None),
    };
    if depth != 32 && screen.root_depth != 24 {
        return Err(format!("unsupported X11 root depth {}", screen.root_depth));
    }
    let (src_rgba, sw, sh) = source_rgba(host.icon());
    let scaled = scale_rgba(&src_rgba, sw, sh, ICON_SIZE);
    let data = if depth == 32 {
        pixels_argb_premultiplied(&scaled)
    } else {
        pixels_bgrx_over(&scaled, FLATTEN_BG_RGB)
    };
    let bg_pixel = if depth == 32 { 0 } else { rgb_pixel(FLATTEN_BG_RGB) };

    let window = conn.generate_id().map_err(conn_err)?;
    let mut aux = CreateWindowAux::new().background_pixel(bg_pixel).event_mask(
        EventMask::EXPOSURE | EventMask::STRUCTURE_NOTIFY | EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE,
    );
    if let Some(cmap) = colormap {
        aux = aux.colormap(cmap).border_pixel(0);
    }
    conn.create_window(
        depth,
        window,
        screen.root,
        0,
        0,
        ICON_SIZE as u16,
        ICON_SIZE as u16,
        0,
        WindowClass::INPUT_OUTPUT,
        visual,
        &aux,
    )
    .map_err(conn_err)?;

    // XEMBED_INFO: protocol version 0, mapped flag set (`_XEMBED_MAPPED`).
    conn.change_property32(PropMode::REPLACE, window, atoms.xembed_info, atoms.xembed_info, &[0, 1])
        .map_err(conn_err)?;
    let title = normalize_text(&host.tooltip(host.reachable()).title);
    let title_bytes = title.as_bytes();
    conn.change_property8(PropMode::REPLACE, window, AtomEnum::WM_NAME, AtomEnum::STRING, title_bytes)
        .map_err(conn_err)?;
    conn.change_property8(PropMode::REPLACE, window, atoms.net_wm_name, atoms.utf8_string, title_bytes)
        .map_err(conn_err)?;
    let gc = conn.generate_id().map_err(conn_err)?;
    conn.create_gc(gc, window, &CreateGCAux::new().graphics_exposures(0)).map_err(conn_err)?;
    Ok(IconSetup { window, gc, data, depth })
}

struct MenuSetup {
    gc: u32,
    char_width: i16,
    font_ascent: i16,
    font_descent: i16,
}

fn setup_menu(conn: &RustConnection, root: Window) -> Result<MenuSetup, String> {
    let font = conn.generate_id().map_err(conn_err)?;
    conn.open_font(font, b"fixed").map_err(conn_err)?;
    let info = conn.query_font(font).map_err(conn_err)?.reply().map_err(conn_err)?;
    let char_width = if info.min_bounds.character_width > 0 { info.min_bounds.character_width } else { 6 };
    let font_ascent = if info.font_ascent > 0 { info.font_ascent } else { 11 };
    let font_descent = if info.font_descent > 0 { info.font_descent } else { 3 };
    let gc = conn.generate_id().map_err(conn_err)?;
    conn.create_gc(
        gc,
        root,
        &CreateGCAux::new()
            .font(font)
            .foreground(MENU_FG)
            .background(MENU_BG)
            .graphics_exposures(0),
    )
    .map_err(conn_err)?;
    Ok(MenuSetup { gc, char_width, font_ascent, font_descent })
}

struct XEmbed {
    conn: RustConnection,
    root: Window,
    screen: Screen,
    atoms: Atoms,
    /// The tray the icon was last docked into.
    docked_in: Window,
    /// The icon's window was destroyed with its tray: the next tray gets a new one.
    icon_destroyed: bool,
    screen_width: u16,
    screen_height: u16,
    screen_depth: u8,
    screen_visual: Visualid,
    icon_window: Window,
    icon_gc: u32,
    icon_data: Vec<u8>,
    icon_depth: u8,
    menu_gc: u32,
    char_width: i16,
    font_ascent: i16,
    font_descent: i16,
    escape: Option<u8>,
    host: Arc<dyn TrayHost>,
    tx: mpsc::Sender<String>,
}

impl XEmbed {
    fn start(host: Arc<dyn TrayHost>, tx: mpsc::Sender<String>) -> Result<XEmbed, String> {
        let (conn, screen, owner, atoms) = open_tray()?;
        let icon = setup_icon(&conn, &screen, owner, &atoms, host.as_ref())?;
        let menu = setup_menu(&conn, screen.root)?;
        // The root window's structure events carry the `MANAGER` message of a tray that starts later.
        let watch = ChangeWindowAttributesAux::new().event_mask(EventMask::STRUCTURE_NOTIFY);
        conn.change_window_attributes(screen.root, &watch).map_err(conn_err)?;
        let dock = dock_message(owner, icon.window, atoms.opcode);
        conn.send_event(false, owner, EventMask::NO_EVENT, dock).map_err(conn_err)?;
        conn.flush().map_err(conn_err)?;
        let escape = escape_keycode(&conn);
        host.log("tray: legacy X11 XEmbed icon created");
        Ok(XEmbed {
            conn,
            root: screen.root,
            screen_width: screen.width_in_pixels,
            screen_height: screen.height_in_pixels,
            screen_depth: screen.root_depth,
            screen_visual: screen.root_visual,
            screen,
            atoms,
            docked_in: owner,
            icon_destroyed: false,
            icon_window: icon.window,
            icon_gc: icon.gc,
            icon_data: icon.data,
            icon_depth: icon.depth,
            menu_gc: menu.gc,
            char_width: menu.char_width,
            font_ascent: menu.font_ascent,
            font_descent: menu.font_descent,
            escape,
            host,
            tx,
        })
    }

    fn run(mut self, stop: &AtomicBool) {
        loop {
            if stop.load(Ordering::SeqCst) {
                break;
            }
            let mut closed = false;
            loop {
                match self.conn.poll_for_event() {
                    Ok(Some(ev)) => self.handle_event(ev),
                    Ok(None) => break,
                    Err(_) => {
                        closed = true;
                        break;
                    }
                }
            }
            if closed {
                break;
            }
            let _ = self.conn.flush();
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = self.conn.destroy_window(self.icon_window);
        let _ = self.conn.flush();
    }

    /// Keep an icon in whichever tray there is: a panel that is restarted takes its tray with it.
    fn follow_tray(&mut self, ev: &Event) {
        let Some(change) = tray_change(ev, self.root, self.icon_window, self.atoms.manager, self.atoms.selection) else { return };
        match change {
            TrayChange::Dock(tray) => self.dock(tray),
            TrayChange::LetGo => {
                let _ = self.conn.unmap_window(self.icon_window);
                self.host.log("tray: the system tray went away; waiting for one");
            }
            TrayChange::IconDestroyed => {
                self.icon_destroyed = true;
                // Its replacement may have announced itself before the old window was reported gone.
                let tray = self.conn.get_selection_owner(self.atoms.selection).ok().and_then(|c| c.reply().ok()).map_or(NONE, |r| r.owner);
                if tray != NONE && tray != self.docked_in {
                    self.dock(tray);
                }
            }
        }
        let _ = self.conn.flush();
    }

    fn dock(&mut self, tray: Window) {
        if self.icon_destroyed {
            match setup_icon(&self.conn, &self.screen, tray, &self.atoms, self.host.as_ref()) {
                Ok(icon) => {
                    let _ = self.conn.free_gc(self.icon_gc);
                    self.icon_window = icon.window;
                    self.icon_gc = icon.gc;
                    self.icon_data = icon.data;
                    self.icon_depth = icon.depth;
                    self.icon_destroyed = false;
                }
                Err(e) => return self.host.log(&format!("tray: could not make the icon again: {e}")),
            }
        }
        let message = dock_message(tray, self.icon_window, self.atoms.opcode);
        match self.conn.send_event(false, tray, EventMask::NO_EVENT, message) {
            Ok(_) => {
                self.docked_in = tray;
                self.host.log("tray: legacy X11 XEmbed icon docked again");
            }
            Err(e) => self.host.log(&format!("tray: could not dock the icon: {e}")),
        }
    }

    fn handle_event(&mut self, ev: Event) {
        self.follow_tray(&ev);
        match ev {
            Event::Expose(e) if e.window == self.icon_window => self.redraw_icon(),
            Event::ConfigureNotify(e) if e.window == self.icon_window => self.redraw_icon(),
            Event::ButtonPress(e) if e.event == self.icon_window => match e.detail {
                1 => {
                    let action = self.host.primary_action();
                    if !action.is_empty() {
                        let _ = self.tx.send(action);
                    }
                }
                3 => self.open_menu(e.root_x, e.root_y),
                _ => {}
            },
            _ => {}
        }
    }

    fn redraw_icon(&self) {
        let _ = self.conn.put_image(
            ImageFormat::Z_PIXMAP,
            self.icon_window,
            self.icon_gc,
            ICON_SIZE as u16,
            ICON_SIZE as u16,
            0,
            0,
            0,
            self.icon_depth,
            &self.icon_data,
        );
        let _ = self.conn.flush();
    }

    fn open_menu(&mut self, x: i16, y: i16) {
        let entries = self.host.menu(self.host.reachable());
        let rows = build_rows(&entries);
        if rows.is_empty() {
            return;
        }
        if let PopupOutcome::Action(id) = self.run_popup(rows, x, y, None) {
            let _ = self.tx.send(id);
        }
    }

    /// Grab pointer and keyboard for a popup. A refused grab is fatal for the popup: without it
    /// there is no outside-click or Escape delivery, and `wait_for_event` would block with no
    /// dismissal path.
    fn grab_popup(&self, window: Window) -> bool {
        // XGrabPointer accepts only pointer-event mask bits; EXPOSURE and KEY_PRESS in this mask
        // are a BadValue that makes the menu immediately close. Those masks stay on the popup
        // window itself.
        let mask = EventMask::BUTTON_PRESS
            | EventMask::BUTTON_RELEASE
            | EventMask::POINTER_MOTION
            | EventMask::LEAVE_WINDOW;
        let pointer = self
            .conn
            .grab_pointer(false, window, mask, GrabMode::ASYNC, GrabMode::ASYNC, NONE, NONE, CURRENT_TIME)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .is_some_and(|reply| reply.status == GrabStatus::SUCCESS);
        if !pointer {
            let _ = self.conn.flush();
            return false;
        }
        let keyboard = self
            .conn
            .grab_keyboard(false, window, CURRENT_TIME, GrabMode::ASYNC, GrabMode::ASYNC)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .is_some_and(|reply| reply.status == GrabStatus::SUCCESS);
        if !keyboard {
            let _ = self.conn.ungrab_pointer(CURRENT_TIME);
        }
        let _ = self.conn.flush();
        keyboard
    }

    fn run_popup(&mut self, rows: Vec<Row>, x: i16, y: i16, parent: Option<PopupRect>) -> PopupOutcome {
        let Some(mut popup) = self.create_popup(rows, x, y) else {
            return PopupOutcome::CloseAll;
        };
        let outcome = loop {
            match self.conn.wait_for_event() {
                Ok(ev) => {
                    if let Some(outcome) = self.popup_event(&mut popup, ev, parent) {
                        break outcome;
                    }
                }
                Err(_) => break PopupOutcome::CloseAll,
            }
        };
        self.close_popup(popup.window);
        outcome
    }

    fn create_popup(&self, rows: Vec<Row>, x: i16, y: i16) -> Option<Popup> {
        let text_widths: Vec<i16> = rows
            .iter()
            .map(|r| (r.label.chars().count() as i16).saturating_mul(self.char_width))
            .collect();
        let (width, height) = menu_size(&text_widths, &rows);
        let max_x = (self.screen_width as i16 - width as i16).max(0);
        let max_y = (self.screen_height as i16 - height as i16).max(0);
        let x = x.clamp(0, max_x);
        let y = y.clamp(0, max_y);
        let window = self.conn.generate_id().ok()?;
        let aux = CreateWindowAux::new()
            .background_pixel(MENU_BG)
            .override_redirect(1)
            .event_mask(
                EventMask::EXPOSURE
                    | EventMask::BUTTON_PRESS
                    | EventMask::BUTTON_RELEASE
                    | EventMask::POINTER_MOTION
                    | EventMask::KEY_PRESS
                    | EventMask::LEAVE_WINDOW,
            );
        self.conn
            .create_window(
                self.screen_depth,
                window,
                self.root,
                x,
                y,
                width,
                height,
                0,
                WindowClass::INPUT_OUTPUT,
                self.screen_visual,
                &aux,
            )
            .ok()?;
        let tops = row_tops(&rows);
        let popup = Popup { window, x, y, width, height, rows, tops, hover: None };
        let _ = self.conn.map_window(window);
        let _ = self.conn.flush();
        if !self.grab_popup(window) {
            let _ = self.conn.destroy_window(window);
            let _ = self.conn.flush();
            return None;
        }
        Some(popup)
    }

    fn close_popup(&self, window: Window) {
        let _ = self.conn.ungrab_pointer(CURRENT_TIME);
        let _ = self.conn.ungrab_keyboard(CURRENT_TIME);
        let _ = self.conn.destroy_window(window);
        let _ = self.conn.flush();
    }

    fn popup_event(&mut self, popup: &mut Popup, ev: Event, parent: Option<PopupRect>) -> Option<PopupOutcome> {
        match ev {
            Event::Expose(e) if e.window == popup.window => self.draw_popup(popup),
            Event::MotionNotify(e) if e.event == popup.window => self.popup_motion(popup, e.event_y),
            Event::LeaveNotify(e) if e.event == popup.window => {
                if popup.hover.is_some() {
                    popup.hover = None;
                    self.draw_popup(popup);
                }
            }
            Event::ButtonPress(e) if e.event == popup.window => {
                return self.popup_click(popup, e.event_x, e.event_y, e.root_x, e.root_y, parent);
            }
            Event::KeyPress(e) if e.event == popup.window && self.escape == Some(e.detail) => {
                return Some(if parent.is_some() {
                    PopupOutcome::Dismissed
                } else {
                    PopupOutcome::CloseAll
                });
            }
            // A tray can be restarted while the menu is open.
            other => self.follow_tray(&other),
        }
        None
    }

    fn popup_motion(&mut self, popup: &mut Popup, y: i16) {
        let hover = row_at(&popup.rows, &popup.tops, y).filter(|i| {
            matches!(
                popup.rows[*i].kind,
                RowKind::Item { enabled: true, .. } | RowKind::Submenu { .. }
            )
        });
        if hover != popup.hover {
            popup.hover = hover;
            self.draw_popup(popup);
        }
    }

    fn popup_click(
        &mut self,
        popup: &mut Popup,
        event_x: i16,
        event_y: i16,
        root_x: i16,
        root_y: i16,
        parent: Option<PopupRect>,
    ) -> Option<PopupOutcome> {
        let inside = event_x >= 0 && event_y >= 0 && event_x < popup.width as i16 && event_y < popup.height as i16;
        if !inside {
            let in_parent = parent.is_some_and(|(px, py, pw, ph)| {
                root_x >= px && root_x < px + pw as i16 && root_y >= py && root_y < py + ph as i16
            });
            return Some(if in_parent {
                PopupOutcome::Dismissed
            } else {
                PopupOutcome::CloseAll
            });
        }
        let row = row_at(&popup.rows, &popup.tops, event_y)?;
        match popup.rows[row].kind.clone() {
            RowKind::Item { id, enabled: true } if !id.is_empty() => Some(PopupOutcome::Action(id)),
            RowKind::Submenu { items } => self.open_submenu(popup, row, items),
            _ => None,
        }
    }

    fn open_submenu(&mut self, popup: &mut Popup, row: usize, items: Vec<MenuEntry>) -> Option<PopupOutcome> {
        let sub_rows = build_rows(&items);
        if sub_rows.is_empty() {
            return None;
        }
        popup.hover = Some(row);
        self.draw_popup(popup);
        let sx = popup.x + popup.width as i16 + 2;
        let sy = popup.y + popup.tops[row];
        let bounds = Some((popup.x, popup.y, popup.width, popup.height));
        let _ = self.conn.ungrab_pointer(CURRENT_TIME);
        let _ = self.conn.ungrab_keyboard(CURRENT_TIME);
        let _ = self.conn.flush();
        match self.run_popup(sub_rows, sx, sy, bounds) {
            PopupOutcome::Dismissed => {
                popup.hover = None;
                self.draw_popup(popup);
                if self.grab_popup(popup.window) {
                    None
                } else {
                    Some(PopupOutcome::CloseAll)
                }
            }
            other => Some(other),
        }
    }

    fn baseline(&self, top: i16, height: u16) -> i16 {
        let space = (height as i16 - (self.font_ascent + self.font_descent)).max(0);
        top + space / 2 + self.font_ascent
    }

    fn fill_rect(&self, window: Window, color: u32, x: i16, y: i16, width: u16, height: u16) {
        if width == 0 || height == 0 {
            return;
        }
        let _ = self.conn.change_gc(self.menu_gc, &ChangeGCAux::new().foreground(color).background(color));
        let _ = self.conn.poly_fill_rectangle(
            window,
            self.menu_gc,
            &[Rectangle { x, y, width, height }],
        );
    }

    fn draw_text(&self, window: Window, fg: u32, bg: u32, x: i16, y: i16, text: &str) {
        if text.is_empty() {
            return;
        }
        let bytes = text.as_bytes();
        let bytes = &bytes[..bytes.len().min(255)];
        let _ = self.conn.change_gc(self.menu_gc, &ChangeGCAux::new().foreground(fg).background(bg));
        let _ = self.conn.image_text8(window, self.menu_gc, x, y, bytes);
    }

    fn draw_popup(&self, popup: &Popup) {
        let (w, h) = (popup.width, popup.height);
        self.fill_rect(popup.window, MENU_BORDER, 0, 0, w, h);
        if w > 2 && h > 2 {
            self.fill_rect(popup.window, MENU_BG, 1, 1, w - 2, h - 2);
        }
        for (i, row) in popup.rows.iter().enumerate() {
            let top = popup.tops[i];
            match &row.kind {
                RowKind::Separator => {
                    if w > 16 {
                        self.fill_rect(popup.window, MENU_SEP, 8, top + (row.height as i16 / 2), w - 16, 1);
                    }
                }
                RowKind::Heading => {
                    let baseline = self.baseline(top, row.height);
                    self.draw_text(popup.window, MENU_MUTED, MENU_BG, TEXT_X, baseline, &row.label);
                }
                RowKind::Item { .. } | RowKind::Submenu { .. } => {
                    let hovered = popup.hover == Some(i);
                    let bg = if hovered { MENU_HOVER } else { MENU_BG };
                    if hovered && w > 2 {
                        self.fill_rect(popup.window, bg, 1, top, w - 2, row.height);
                    }
                    let enabled = match &row.kind {
                        RowKind::Item { enabled, .. } => *enabled,
                        _ => true,
                    };
                    let fg = if enabled { MENU_FG } else { MENU_DISABLED };
                    let baseline = self.baseline(top, row.height);
                    self.draw_text(popup.window, fg, bg, TEXT_X, baseline, &row.label);
                }
            }
        }
        let _ = self.conn.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use x11rb::protocol::xproto::{DestroyNotifyEvent, ReparentNotifyEvent};

    #[test]
    fn the_dock_message_addresses_the_manager_and_names_the_icon_window() {
        let msg = dock_message(0x1111, 0x2222, 0x3333);
        assert_eq!(msg.format, 32);
        assert_eq!(msg.window, 0x1111, "the event window is the selection-owner manager");
        assert_eq!(msg.type_, 0x3333);
        assert_eq!(msg.data.as_data32(), [CURRENT_TIME, SYSTEM_TRAY_REQUEST_DOCK, 0x2222, 0, 0]);
    }

    #[test]
    fn a_tray_that_goes_and_comes_back_is_noticed() {
        let (root, icon, manager, selection, tray) = (1, 2, 3, 4, 5);
        let change = |ev: &Event| tray_change(ev, root, icon, manager, selection);
        let announced = |window, of| Event::ClientMessage(ClientMessageEvent::new(32, window, manager, ClientMessageData::from([CURRENT_TIME, of, tray, 0, 0])));
        assert_eq!(change(&announced(root, selection)), Some(TrayChange::Dock(tray)), "a restarted panel");
        assert_eq!(change(&announced(root, 99)), None, "another manager, not the tray");
        assert_eq!(change(&announced(7, selection)), None, "not the root's announcement");
        let moved = |parent| Event::ReparentNotify(ReparentNotifyEvent { response_type: 21, sequence: 0, event: icon, window: icon, parent, x: 0, y: 0, override_redirect: false });
        assert_eq!(change(&moved(root)), Some(TrayChange::LetGo));
        assert_eq!(change(&moved(tray)), None, "taken into a tray");
        let gone = |window| Event::DestroyNotify(DestroyNotifyEvent { response_type: 17, sequence: 0, event: window, window });
        assert_eq!(change(&gone(icon)), Some(TrayChange::IconDestroyed));
        assert_eq!(change(&gone(9)), None);
    }

    #[test]
    fn labels_are_ascii_for_the_x11_core_font_and_keep_state_markers() {
        assert_eq!(normalize_text("Running — idle"), "Running - idle");
        assert_eq!(normalize_text("R&&D · Café"), "R&D - Caf?");
        assert_eq!(display_label("Open in browser", None, false), "Open in browser");
        assert_eq!(display_label("Start at login", Some(true), false), "[x] Start at login");
        assert_eq!(display_label("Start at login", Some(false), false), "[ ] Start at login");
        assert_eq!(display_label("Profiles", None, true), "Profiles >");
    }

    #[test]
    fn menu_rows_cover_items_headings_separators_and_submenus() {
        let entries = vec![
            MenuEntry::heading("AgentMux Headless v1"),
            MenuEntry::item("open", "Open in browser"),
            MenuEntry::Separator,
            MenuEntry::Submenu { label: "More".into(), items: vec![MenuEntry::item("x", "X")] },
            MenuEntry::Item { id: "off".into(), label: "Off".into(), enabled: false, checked: None },
        ];
        let rows = build_rows(&entries);
        assert_eq!(rows.len(), 5);
        assert_eq!(rows[0].kind, RowKind::Heading);
        assert_eq!(rows[0].height, ROW_H);
        assert_eq!(rows[1].kind, RowKind::Item { id: "open".into(), enabled: true });
        assert_eq!(rows[2].kind, RowKind::Separator);
        assert_eq!(rows[2].height, SEP_H);
        assert!(matches!(rows[3].kind, RowKind::Submenu { .. }));
        assert_eq!(rows[3].label, "More >");
        assert_eq!(rows[4].kind, RowKind::Item { id: "off".into(), enabled: false });
    }

    #[test]
    fn rows_map_to_positions_and_widths_stay_bounded() {
        let entries = vec![MenuEntry::heading("A"), MenuEntry::Separator, MenuEntry::item("open", "Open in browser")];
        let rows = build_rows(&entries);
        let tops = row_tops(&rows);
        assert_eq!(tops, vec![0, ROW_H as i16, (ROW_H + SEP_H) as i16]);
        assert_eq!(row_at(&rows, &tops, 0), Some(0));
        assert_eq!(row_at(&rows, &tops, ROW_H as i16), Some(1));
        assert_eq!(row_at(&rows, &tops, (ROW_H + SEP_H) as i16), Some(2));
        assert_eq!(row_at(&rows, &tops, -1), None);
        assert_eq!(row_at(&rows, &tops, 9999), None);
        let (w, h) = menu_size(&[10, 15, 300], &rows);
        assert!(w >= 300 && w <= 720, "{w}");
        assert_eq!(h, ROW_H * 2 + SEP_H);
    }

    #[test]
    fn icons_scale_to_the_tray_size_and_blend_or_keep_alpha() {
        let src = vec![0, 0, 0, 0, 255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255];
        let scaled = scale_rgba(&src, 2, 2, 2);
        assert_eq!(scaled.len(), 2 * 2 * 4);
        assert_eq!(&scaled[4..8], &[255, 0, 0, 255]);
        let flattened = pixels_bgrx_over(&scaled, [0x2b, 0x2b, 0x2b]);
        assert_eq!(flattened.len(), 16);
        assert_eq!(&flattened[0..4], &[0x2b, 0x2b, 0x2b, 0], "transparent pixel over the background");
        assert_eq!(&flattened[4..8], &[0, 0, 255, 0], "red in BGRX");
        let premultiplied = pixels_argb_premultiplied(&scaled);
        assert_eq!(&premultiplied[0..4], &[0, 0, 0, 0]);
        assert_eq!(&premultiplied[4..8], &[0, 0, 255, 255]);
    }
}
