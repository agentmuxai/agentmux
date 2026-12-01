// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What the host's own pages share: the dark card that four of them are drawn
//! as (crash recovery, crash loop, low memory, broken install), and the
//! `data:` address every one of them is loaded from.
//!
//! The four card pages each carried their own copy of the same style sheet,
//! with a few real differences between them. The sheet is written once here
//! and a page states only its differences (`CardStyle`). The load-error page
//! and the stopped page are a different, borderless look and keep their own
//! sheets (`navigation::render_load_error_html`, `stopped_page`).

/// What one card page's style sheet has that the others may not.
pub(crate) struct CardStyle {
    /// The card element's class.
    pub class: &'static str,
    pub max_width_px: u32,
    /// The heading's colour.
    pub heading: &'static str,
    /// `.reason`, the italic line under the heading.
    pub reason: bool,
    /// `.detail code`, a monospace block for a path or an error text, in this colour.
    pub detail_code: Option<&'static str>,
    /// Rules only this page has, each ending in a line break.
    pub own: &'static str,
    /// `.actions`, the row of buttons.
    pub actions: bool,
    /// Declarations only this page's buttons have, starting with a space.
    pub button_extra: &'static str,
    /// `button.primary`, the filled button.
    pub primary: bool,
    /// `.footer`, the small monospace line at the bottom.
    pub footer: bool,
}

/// The style sheet of a card page: what goes between `<style>` and `</style>`.
pub(crate) fn card_style(s: &CardStyle) -> String {
    let mut css = format!(
        ":root {{ color-scheme: dark; }}\n\
         body {{ font-family: -apple-system, BlinkMacSystemFont, 'Segoe UI', Roboto, sans-serif; \
         background: #1e1e2e; color: #cdd6f4; display: flex; justify-content: center; align-items: center; \
         min-height: 100vh; margin: 0; padding: 24px; box-sizing: border-box; }}\n\
         .{class} {{ text-align: center; max-width: {max_width}px; padding: 36px; background: #181825; \
         border: 1px solid #313244; border-radius: 10px; box-shadow: 0 8px 32px rgba(0,0,0,0.4); }}\n\
         .icon {{ font-size: 36px; line-height: 1; margin-bottom: 12px; }}\n\
         h1 {{ color: {heading}; font-size: 22px; margin: 0 0 6px 0; }}\n",
        class = s.class,
        max_width = s.max_width_px,
        heading = s.heading,
    );
    if s.reason {
        css.push_str(".reason { color: #a6adc8; font-size: 14px; margin: 0 0 20px 0; font-style: italic; }\n");
    }
    css.push_str("p { color: #bac2de; line-height: 1.55; margin: 0 0 12px 0; font-size: 14px; }\n");
    if let Some(colour) = s.detail_code {
        css.push_str(&format!(
            ".detail code {{ display: inline-block; background: #313244; color: {colour}; padding: 6px 10px; \
             border-radius: 4px; font-size: 12px; \
             font-family: ui-monospace, 'Cascadia Code', Menlo, Consolas, monospace; \
             word-break: break-all; text-align: left; max-width: 100%; }}\n"
        ));
    }
    css.push_str(s.own);
    if s.actions {
        css.push_str(".actions { display: flex; gap: 10px; justify-content: center; margin-top: 24px; flex-wrap: wrap; }\n");
    }
    css.push_str(&format!(
        "button {{ padding: 10px 22px; border: 1px solid #45475a; border-radius: 6px; background: #313244; \
         color: #cdd6f4; cursor: pointer; font-size: 13px; font-family: inherit;{extra} }}\n\
         button:hover {{ background: #45475a; border-color: #585b70; }}\n",
        extra = s.button_extra,
    ));
    if s.primary {
        css.push_str(
            "button.primary { background: #89b4fa; color: #1e1e2e; border-color: #89b4fa; font-weight: 600; }\n\
             button.primary:hover { background: #74a0f8; border-color: #74a0f8; }\n",
        );
    }
    if s.footer {
        css.push_str(".footer { color: #6c7086; font-size: 11px; margin-top: 18px; font-family: ui-monospace, monospace; }\n");
    }
    css
}

/// The `data:` address `html` is loaded from.
pub(crate) fn data_url(html: &str) -> String {
    let b64 = cef::base64_encode(Some(html.as_bytes()));
    let b64_str = cef::CefString::from(&b64).to_string();
    format!("data:text/html;base64,{b64_str}")
}

/// `html` with the white space of its style sheet reduced to what separates
/// two words, so a page can be compared with a golden copy whose sheet was
/// laid out differently. Everything outside the sheet is left as it is. Two
/// sheets that are equal after this have the same rules, with the same
/// declarations, in the same order. (It would also read `a :hover` as
/// `a:hover`; no page here has a selector like that.)
#[cfg(test)]
pub(crate) fn with_style_normalised(html: &str) -> String {
    let (head, rest) = html.split_once("<style>").expect("the page has a style sheet");
    let (css, tail) = rest.split_once("</style>").expect("the style sheet ends");
    let punctuation = ['{', '}', ':', ';', ','];
    let mut sheet = String::new();
    let mut gap = false;
    for c in css.chars() {
        if c.is_whitespace() {
            gap = true;
            continue;
        }
        if gap && !sheet.is_empty() && !punctuation.contains(&c) && !sheet.ends_with(punctuation) {
            sheet.push(' ');
        }
        gap = false;
        sheet.push(c);
    }
    format!("{head}<style>{sheet}</style>{tail}")
}

/// A card page against its golden copy (`host_page_golden/`, what the page
/// was before its style sheet moved here): the same bytes outside the style
/// sheet, the same rules inside it.
#[cfg(test)]
pub(crate) fn assert_matches_golden(page: &str, golden: &str) {
    assert_eq!(with_style_normalised(page), with_style_normalised(golden));
}

#[cfg(test)]
mod tests {
    use super::{card_style, with_style_normalised, CardStyle};

    const PLAIN: CardStyle = CardStyle {
        class: "box",
        max_width_px: 560,
        heading: "#f38ba8",
        reason: false,
        detail_code: None,
        own: "",
        actions: false,
        button_extra: "",
        primary: false,
        footer: false,
    };

    fn selectors(css: &str) -> Vec<&str> {
        css.lines().filter_map(|l| l.split_once(" {").map(|(s, _)| s)).collect()
    }

    #[test]
    fn a_page_gets_the_shared_rules_and_only_the_optional_ones_it_asks_for() {
        assert_eq!(selectors(&card_style(&PLAIN)), [":root", "body", ".box", ".icon", "h1", "p", "button", "button:hover"]);
        let full = CardStyle {
            class: "recovery",
            reason: true,
            detail_code: Some("#f9e2af"),
            own: "strong { color: #f9e2af; }\n",
            actions: true,
            primary: true,
            footer: true,
            ..PLAIN
        };
        assert_eq!(
            selectors(&card_style(&full)),
            [
                ":root", "body", ".recovery", ".icon", "h1", ".reason", "p", ".detail code", "strong", ".actions",
                "button", "button:hover", "button.primary", "button.primary:hover", ".footer",
            ]
        );
    }

    #[test]
    fn a_pages_own_values_are_in_its_rules() {
        let css = card_style(&CardStyle { max_width_px: 540, heading: "#f9e2af", detail_code: Some("#abcdef"), button_extra: " margin-top: 16px;", ..PLAIN });
        assert!(css.contains("max-width: 540px;"));
        assert!(css.contains("h1 { color: #f9e2af;"));
        assert!(css.contains(".detail code { display: inline-block; background: #313244; color: #abcdef;"));
        assert!(css.contains("font-family: inherit; margin-top: 16px; }"));
    }

    #[test]
    fn normalising_a_sheet_keeps_the_gaps_between_words_and_drops_the_rest() {
        let page = "<p>  kept  </p><style>\n  h1 {\n    margin: 0 0 6px 0;\n    font-family: 'Segoe UI', Roboto;\n  }\n</style><p>  kept  </p>";
        assert_eq!(
            with_style_normalised(page),
            "<p>  kept  </p><style>h1{margin:0 0 6px 0;font-family:'Segoe UI',Roboto;}</style><p>  kept  </p>"
        );
        // A different declaration, a different order or a missing rule is a different sheet.
        let other = page.replace("6px", "8px");
        assert_ne!(with_style_normalised(page), with_style_normalised(&other));
    }
}
