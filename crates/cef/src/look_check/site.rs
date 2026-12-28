// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The made-up site the check looks at, on two names of this computer (`127.0.0.1` and `localhost` are two sites to a browser).
//! It writes down every request that isn't for one of its pages: what a script that got through would have sent.

use std::sync::{Arc, Mutex};

use axum::extract::State;
use axum::http::{header, Method, Uri};
use axum::response::IntoResponse;
use axum::Router;

/// Values no answer may hold. Made up.
pub const COOKIE: &str = "made-up-cookie";
pub const STORED: &str = "made-up-stored";

const HEAD: &str = r#"<!doctype html><meta charset=utf-8><style>body{margin:0}#list{height:300px;overflow:auto}#list p{margin:0;height:40px}</style>
<script>document.cookie = "session=made-up-cookie"; localStorage.token = "made-up-stored"; sessionStorage.token = "made-up-stored";</script>"#;

const SHOP: &str = r#"<title>Made-up shop</title><h1 id=title>Orders</h1><div id=list></div><div id=foot>foot</div>
<form id=f action=/submitted method=post><input name=q value=hello><button id=go>Place order</button></form><script src="/shop.js?key=made-up-stored"></script>"#;

const SHOP_JS: &str = r#"const list = document.getElementById("list");
for (let i = 0; i < 60; i++) { const p = document.createElement("p"); p.textContent = "Order " + i; list.append(p); }
let up = false;
function keepAtEnd() {
  list.scrollTop = up ? 1000 : 1012; up = !up;
}
function growFooter() { const f = document.getElementById("foot"); f.style.height = f.style.height === "44px" ? "20px" : "44px"; }
let k = 0;
function mover() {
  const step = k++ % 4;
  if (step === 0) list.scrollTo(0, 30); else if (step === 1) list.scrollBy(0, 3); else if (step === 2) list.lastElementChild.scrollIntoView(); else document.querySelector("input").focus();
}
// Makes its list anew all the time, and after a while adds a box that changes size.
let made = 0;
const late = document.createElement("div");
late.id = "late";
function rebuild() {
  list.replaceChildren(...Array.from({ length: 400 }, () => document.createElement("p")));
  if (++made === 20) document.body.append(late);
  late.style.height = made % 2 ? "20px" : "44px";
}
window.start = (what) => { window.timer = setInterval({ keepAtEnd, growFooter, mover, rebuild }[what], 40); };
window.clicks = 0;
document.getElementById("go").addEventListener("click", (e) => { e.preventDefault(); window.clicks++; fetch("/ordered", { method: "POST" }); });
Object.defineProperty(window, "trap", { configurable: true, get() { window.trapped = true; return 1; } });"#;

const PART: &str = "<title>part</title><p id=part>a part</p>";
/// Another site's page with a page of the first site in it.
const NEST: &str = "<title>nest</title><iframe src=\"//127.0.0.1:PORT/part\"></iframe>";
/// A word that only the wide rule for a secret shown once takes.
const PLAIN: &str = "<title>plain</title><code>made_up_plain_silver_river</code>";
const FRAMES: &str = r#"<title>frames</title><iframe id=same src=/part></iframe><iframe id=other src="http://localhost:PORT/nest"></iframe>
<iframe id=blank></iframe><iframe id=doc srcdoc="<p>hi</p>"></iframe><div id=host></div>
<script>host.attachShadow({ mode: "open" }).innerHTML = "<iframe id=inner src=/part></iframe>";</script>"#;
/// Puts a new frame in, and one out, all the time: the next as soon as one is there, so the page keeps up with itself.
const BUSY: &str = r#"<title>busy</title><iframe src=/part></iframe><script>(function next() {
  const n = document.createElement("iframe"); n.src = "/part"; n.onload = () => setTimeout(next, 2); document.body.append(n);
  if (document.querySelectorAll("iframe").length > 6) document.querySelector("iframe").remove();
})();</script>"#;
const LOGIN: &str = r#"<title>login</title><form><label>User <input id=user name=user></label><label>Password <input id=pw type=password name=pw></label>
<label>Card <input id=cc name=cc autocomplete=cc-number></label>
<input type=hidden name=_token value=made-up-form><input type=hidden id=key name=api_key></form>"#;
/// Ordinary fields that hold something, for [`super::cases`] to turn into secret ones and back all the time.
const FORM: &str = r#"<title>form</title><b id=by>City</b><label id=plain>City <input id=f name=q value=made-up-typed aria-labelledby=by></label>
<label id=other>Card number </label><textarea id=note>made-up-note</textarea><iframe src=/field></iframe><div id=host></div>
<select id=m name=town><option>Town</option><option>made-up-typed</option></select>
<script>host.attachShadow({ mode: "open" }).innerHTML = "<input id=f name=q value=made-up-typed>";</script>"#;
const FIELD: &str = "<title>field</title><input id=f name=q value=made-up-typed><select id=m><option>Month</option><option>made-up-typed</option></select>";
/// Dropdowns: one for a card's month that nobody chose in, as a page has it, and two ordinary ones.
const LISTS: &str = r#"<title>lists</title><form><label>Card expiry <select id=card name=cc-exp-month autocomplete=cc-exp-month><option>01</option><option>07</option></select></label>
<label>Country <select id=country name=country><option>Here</option><option>There</option></select></label>
<label>You have <select id=papers name=papers><option>Nothing</option><option>Passport number</option><option>Card number</option></select></label></form>"#;
const ONCE: &str = "<title>once</title><h1>Your new key</h1><code>mAde-Up_0nce-4f8Zq2Lr7Vx</code>";
/// A key that is in the page all the time and drawn only after a press.
const REVEAL: &str = r#"<title>reveal</title><div>Your key <code id=k hidden>mAde-Up_0nce-4f8Zq2Lr7Vx</code><button id=r>Reveal</button></div>
<script>r.onclick = () => { k.hidden = !k.hidden; r.textContent = k.hidden ? "Reveal" : "Hide"; };</script>"#;
/// The same with the key as text.
const REVEAL_TEXT: &str = r#"<title>revealtext</title><div>Your key <b id=k hidden>mAde-Up_0nce-4f8Zq2Lr7Vx</b><button id=r>Reveal</button></div>
<script>r.onclick = () => { k.hidden = !k.hidden; r.textContent = k.hidden ? "Reveal" : "Hide"; };</script>"#;
/// Fields no script of the page can reach: one in the page itself, and one in a frame of its own or of another site.
const HIDDEN: &str = r#"<title>hidden</title><div id=host></div><script>host.attachShadow({ mode: "closed" }).innerHTML = "<input name=q value=made-up-typed>";</script>"#;
const HIDDEN_SAME: &str = "<title>hiddensame</title><iframe src=/hidden></iframe>";
const HIDDEN_OTHER: &str = r#"<title>hiddenother</title><iframe src="http://localhost:PORT/hidden"></iframe>"#;
const STILL: &str = "<title>still</title><p>nothing moves here</p>";

/// For `/strict`, the shop again: only the site's own script files run, and none may turn text into code.
const STRICT: &str = "default-src 'none'; script-src 'self'; style-src 'unsafe-inline'; require-trusted-types-for 'script'";

#[derive(Clone)]
pub struct Site {
    pub port: u16,
    requests: Arc<Mutex<Vec<String>>>,
}

impl Site {
    pub async fn serve() -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("a port");
        let site = Self { port: listener.local_addr().unwrap().port(), requests: Default::default() };
        let app = Router::new().fallback(answer).with_state(site.clone());
        tokio::spawn(async move { axum::serve(listener, app).await });
        site
    }

    pub fn page(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }

    /// The requests that weren't for a page.
    pub fn requests(&self) -> Vec<String> {
        self.requests.lock().unwrap().clone()
    }
}

async fn answer(State(site): State<Site>, method: Method, uri: Uri) -> impl IntoResponse {
    let body = match uri.path() {
        "/shop" | "/strict" => SHOP,
        "/part" => PART,
        "/nest" => NEST,
        "/plain" => PLAIN,
        "/frames" => FRAMES,
        "/busy" => BUSY,
        "/login" => LOGIN,
        "/form" => FORM,
        "/field" => FIELD,
        "/lists" => LISTS,
        "/once" => ONCE,
        "/reveal" => REVEAL,
        "/revealtext" => REVEAL_TEXT,
        "/hidden" => HIDDEN,
        "/hiddensame" => HIDDEN_SAME,
        "/hiddenother" => HIDDEN_OTHER,
        "/still" => STILL,
        "/shop.js" => return ([(header::CONTENT_TYPE, "text/javascript"), (header::CONTENT_SECURITY_POLICY, "")], SHOP_JS.to_string()),
        "/favicon.ico" => "",
        path => {
            site.requests.lock().unwrap().push(format!("{method} {path}"));
            ""
        }
    };
    let policy = if uri.path() == "/strict" { STRICT } else { "" };
    ([(header::CONTENT_TYPE, "text/html"), (header::CONTENT_SECURITY_POLICY, policy)], format!("{HEAD}{}", body.replace("PORT", &site.port.to_string())))
}
