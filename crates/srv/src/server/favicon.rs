// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The browser tab's icon of the headless web UI: the current AgentMux app icon, embedded in the
//! server so it is served even when the built web UI's folder predates the icon set or a
//! `--frontend-dir` names a folder without it. It also lets the page be its own answer: the
//! browser asks for `/favicon.ico` on its own, without reading the `<link rel="icon">` tags.
//!
//! The bytes are the web set in `assets/icon/web/` — the same mark the desktop uses (see
//! `assets/icon/README.md` and `docs/specs/REPORT_APP_ICON_FINAL_2026_12_03.md`). Nothing here
//! draws or changes the icon; replacing the files in one place changes every surface.
//!
//! They are declared routes (so the route table, the container audience and the write policy all
//! see them) with their own cache rule: the names are not content-hashed, so a browser may keep
//! one for a day; a new server version revalidates after that.

use axum::body::Body;
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};

/// The `.ico`, with 16, 32 and 48 px frames.
const ICO: &[u8] = include_bytes!("../../../../assets/icon/web/favicon.ico");
/// The vector mark, for a browser that takes one.
const SVG: &[u8] = include_bytes!("../../../../assets/icon/web/favicon.svg");
/// The 32 px PNG.
const PNG32: &[u8] = include_bytes!("../../../../assets/icon/web/favicon-32.png");
/// The 32 px PNG for a page that links the dark-mode variant (the same file; see the icon README).
const PNG32_DARK: &[u8] = include_bytes!("../../../../assets/icon/web/favicon-32-dark-mode.png");
/// The opaque 180 px apple-touch icon (iOS puts transparent pixels on black).
const APPLE180: &[u8] = include_bytes!("../../../../assets/icon/web/apple-touch-icon-180.png");

/// A day: the files are not content-hashed, so a new icon shows within a day of an upgrade.
const CACHE: &str = "public, max-age=86400";

fn icon(bytes: &'static [u8], content_type: &'static str) -> Response {
    let mut response = (StatusCode::OK, Body::from(bytes)).into_response();
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static(CACHE));
    response
}

pub(crate) async fn favicon_ico() -> Response {
    icon(ICO, "image/x-icon")
}

pub(crate) async fn favicon_svg() -> Response {
    icon(SVG, "image/svg+xml")
}

pub(crate) async fn favicon_32() -> Response {
    icon(PNG32, "image/png")
}

pub(crate) async fn favicon_32_dark() -> Response {
    icon(PNG32_DARK, "image/png")
}

pub(crate) async fn apple_touch_180() -> Response {
    icon(APPLE180, "image/png")
}
