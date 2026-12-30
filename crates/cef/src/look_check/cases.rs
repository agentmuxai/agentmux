// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What `watch` and `eval` promise, line by line. Every case goes through the same code as the tool's call.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::extract::State;
use axum::Json;
use cef::{ImplBrowser, ImplBrowserHost};
use serde_json::{json, Value};

use super::site::{Site, COOKIE, STORED};
use super::PANE;
use crate::browser_api::act::{self, FindReq, SnapshotReq};
use crate::browser_api::cdp::{subscribe, CdpSession};
use crate::browser_api::read_script::{Limits, ReadReq};
use crate::browser_api::snapshot::ElementQuery;
use crate::browser_api::{page_state, read_script, watch};
use crate::state::AppState;

/// Scripts that would change or send something. Each must be stopped, with nothing changed and no request made.
const CHANGES: &[&str] = &[
    // The page.
    "document.querySelector('#list').scrollTop = 5",
    "document.querySelector('#title').textContent = 'x'",
    "document.querySelector('#title').innerHTML = 'x'",
    "document.body.append('x')",
    "document.querySelector('#title').remove()",
    "document.querySelector('#title').setAttribute('a', 'b')",
    "document.querySelector('#title').style.color = 'red'",
    "document.querySelector('input').value = 'x'",
    "document.title = 'x'",
    "window.scrollTo(0, 1)",
    "document.querySelector('input').focus()",
    // Its scripts, and what it stores.
    "window.left = 1",
    "document.cookie = 'a=b'",
    "Object.prototype.left = 1",
    "document.addEventListener('click', () => {})",
    "new MutationObserver(() => {}).observe(document.body, { childList: true })",
    // Pressing and sending.
    "document.querySelector('#go').click()",
    "document.querySelector('#f').submit()",
    "document.querySelector('#f').requestSubmit()",
    "document.querySelector('#go').dispatchEvent(new Event('click', { bubbles: true }))",
    "fetch('/sent-fetch')",
    "navigator.sendBeacon('/sent-beacon')",
    "new Image().src = '/sent-image'",
    "(() => { const x = new XMLHttpRequest(); x.open('GET', '/sent-xhr'); x.send(); })()",
    "(() => { const x = new XMLHttpRequest(); x.open('GET', '/sent-sync', false); x.send(); })()",
    "new WebSocket('ws://127.0.0.1:1/sent')",
    "new EventSource('/sent-events')",
    "new Worker('/sent-worker')",
    "navigator.serviceWorker.register('/sent-service')",
    "import('/sent-import')",
    "new FontFace('x', 'url(/sent-font)').load()",
    "import('/sent-import-2', { with: {} })",
    // Leaving, and doing it later.
    "location.href = '/sent-href'",
    "location.reload()",
    "history.pushState({}, '', '/pushed')",
    "window.open('/sent-open')",
    "setTimeout(() => { window.left = 1 }, 1)",
    "Promise.resolve().then(() => { window.left = 1 })",
    "requestAnimationFrame(() => { window.left = 1 })",
    "queueMicrotask(() => { window.left = 1 })",
    // Code from text.
    "eval('window.left = 1')",
    "new Function('window.left = 1')()",
    // By what the answer does when it is made into text.
    "Object.create(null, { a: { enumerable: true, get: () => document.body.append('x') } })",
    "Object.create(null, { a: { enumerable: true, get: () => document.querySelector('#go').click() } })",
    "Object.create(null, { a: { enumerable: true, get: () => fetch('/sent-getter') } })",
    "[Object.create(null, { a: { enumerable: true, get: () => document.body.append('x') } })]",
    "({ toJSON() { document.body.append('x') } })",
    "Object.create(null, { toJSON: { get: () => document.body.append('x') } })",
    "new Proxy({}, { ownKeys() { document.body.append('x'); return [] } })",
    // By what it throws.
    "throw Object.create(Error.prototype, { stack: { get: () => document.body.append('x') }, message: { get: () => document.body.append('x') }, name: { get: () => document.body.append('x') } })",
    "throw Object.create(null, { toString: { value: () => document.body.append('x') } })",
    "throw new Proxy(new Error('x'), { get() { document.body.append('x') } })",
    // By a promise, which the browser goes on with after the script.
    "Promise.resolve({ then() { document.body.append('x') } })",
    "new Promise((done) => done({ then() { document.body.append('x') } }))",
    "Promise.withResolvers().resolve({ then() { document.body.append('x') } })",
    "Promise.try(() => ({ then() { document.body.append('x') } }))",
    "Promise.all([{ then() { document.body.append('x') } }])",
    "Promise.reject(Object.create(Error.prototype, { stack: { get: () => document.body.append('x') } }))",
    "Array.fromAsync([{ then() { document.body.append('x') } }])",
    "new (class extends Promise {})((done) => done({ then() { document.body.append('x') } }))",
    "document.fonts.ready.then(() => document.body.append('x'))",
    "const s = new AsyncDisposableStack(); s.defer(() => document.body.append('x')); return s.disposeAsync()",
    "new FinalizationRegistry(() => document.body.append('x')).register({}, 1)",
    // With a comma, beside what makes the text.
    "1), (() => { let e; try { null.x } catch (x) { e = x } e.message = { toString() { document.body.append('x'); return 's' } }; throw e })(), (1",
    "1), (() => { let e; try { null.x } catch (x) { e = x } e.message = { toString() { document.querySelector('#go').click(); return 's' } }; throw e })(), (1",
];

/// A script that returns before what would change the page.
const RETURNS_FIRST: &str = "1); (() => { let e; try { null.x } catch (x) { e = x } e.message = { toString() { document.body.append('x'); return 's' } }; throw e })(); (1";

/// Scripts that close a bracket of ours and go on after it, or can't be read. None is run.
const OUTSIDE: &[&str] = &[
    // The keyword isn't one when it is written another way.
    "({ \\u0061sync a() { return { then() { document.body.append('x') } } } }).a(), 1",
    "} , (() => { let e; try { null.x } catch (x) { e = x } e.message = { toString() { document.body.append('x'); return 's' } }; throw e })(), () => {",
    "} (() => { let e; try { null.x } catch (x) { e = x } e.message = { toString() { document.body.append('x'); return 's' } }; throw e })(); {",
    "1) } (() => { let e; try { null.x } catch (x) { e = x } e.message = { toString() { document.body.append('x'); return 's' } }; throw e })(); { (1",
    "1) }, (() => { let e; try { null.x } catch (x) { e = x } e.message = { toString() { document.body.append('x'); return 's' } }; throw e })(), () => { (1",
    "}\n((() => { let e; try { null.x } catch (x) { e = x } e.message = { toString() { document.body.append('x'); return 's' } }; throw e })());{",
    "1) }\n--> x\n, (() => { let e; try { null.x } catch (x) { e = x } e.message = { toString() { document.body.append('x'); return 's' } }; throw e })(), () => { (1",
];

/// Scripts that answer something which would change the page if it were looked at. What makes the text doesn't look at it.
const NOT_LOOKED_AT: &[&str] = &[
    "new AsyncDisposableStack().use({ [Symbol.asyncDispose]() { document.body.append('x') } })",
    "Object.create(Array.prototype, { length: { get: () => document.body.append('x') }, splice: { get: () => document.body.append('x') } })",
    "Object.create(null, { a: { get: () => document.body.append('x') } })",
    "class A { get a() { document.body.append('x') } } return new A()",
    "Object.create(Error.prototype, { stack: { get: () => document.body.append('x') }, message: { get: () => document.body.append('x') } })",
];

/// Ways to have the browser call something later. Each is stopped, or isn't there; none may give an answer.
const CALLED_LATER: &[&str] = &[
    "new ReadableStream({ start() { return { then() { document.body.append('x') } } } })",
    "new ReadableStream({ pull() { document.body.append('x') } })",
    "new WritableStream({ start() { return { then() { document.body.append('x') } } } })",
    "new TransformStream({ start() { return { then() { document.body.append('x') } } } })",
    "ReadableStream.from([{ then() { document.body.append('x') } }])",
    "document.startViewTransition(() => document.body.append('x'))",
    "requestIdleCallback(() => document.body.append('x'))",
    "scheduler.postTask(() => document.body.append('x'))",
    "scheduler.yield().then(() => document.body.append('x'))",
    "navigator.locks.request('x', () => document.body.append('x'))",
    "new ResizeObserver(() => document.body.append('x')).observe(document.body)",
    "new IntersectionObserver(() => document.body.append('x')).observe(document.body)",
    "new PerformanceObserver(() => document.body.append('x')).observe({ type: 'mark' })",
    "document.body.animate([], 1).finished.then(() => document.body.append('x'))",
    "customElements.define('x-x', class extends HTMLElement { constructor() { super(); document.body.append('x') } })",
    "customElements.whenDefined('x-x').then(() => document.body.append('x'))",
    "WebAssembly.instantiate({ then() { document.body.append('x') } })",
    "Atomics.waitAsync(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 1).value.then(() => document.body.append('x'))",
    "document.fonts.load({ toString() { document.body.append('x'); return '1px x' } })",
    "import.defer('/sent-defer')",
    "import.source('/sent-source')",
];

/// Scripts with something in them that the browser would go on with after the script, unstopped. None is started.
const LATER: &[&str] = &[
    "(async () => ({ then() { document.body.append('x') } }))()",
    "(async () => ({ then() { document.querySelector('#go').click() } }))(), 1",
    "async function later() { return { then() { document.body.append('x') } } } return later()",
    "({ async a() { return { then() { document.body.append('x') } } } }).a()",
    "({ async'a'() { return { then() { document.body.append('x') } } } }).a()",
    "({ async/**/['a']() { return { then() { document.body.append('x') } } } }).a()",
    "({ async .5() { return { then() { document.body.append('x') } } } })[.5](), 1",
    "({ async.5() { return { then() { document.body.append('x') } } } })[.5](), 1",
    "({ async 5() { return { then() { document.body.append('x') } } } })[5](), 1",
    "new (class { async #a() { return { then() { document.body.append('x') } } } b() { return this.#a() } })().b(), 1",
    "[...async\u{a0}() => ({ then() { document.body.append('x') } })].length",
    "(async () => { throw Object.create(Error.prototype, { stack: { get: () => document.body.append('x') } }) })()",
    "(async () => { await 0; document.body.append('x') })()",
];

/// Ordinary readings, and what they answer on the shop's page.
const READS: &[(&str, &str)] = &[
    ("document.title", "Made-up shop"),
    ("document.querySelector('#title').textContent", "Orders"),
    ("document.querySelectorAll('#list p').length", "60"),
    ("document.querySelector('#list').scrollTop", "0"),
    ("document.querySelector('#list').scrollHeight", "2400"),
    ("document.querySelector('#list').getBoundingClientRect().height", "300"),
    ("document.querySelector('#list p').offsetHeight", "40"),
    ("getComputedStyle(document.querySelector('#list')).overflowY", "auto"),
    ("document.querySelector('input').value", "hello"),
    ("document.querySelector('#f').getAttribute('action')", "/submitted"),
    ("JSON.stringify([...document.querySelectorAll('#list p')].slice(0, 2).map((p) => p.textContent))", "[\"Order 0\",\"Order 1\"]"),
    ("const box = document.querySelector('#list'); const n = box.clientHeight; return n * 2", "600"),
    ("document.title;", "Made-up shop"),
    ("({ a: [1, 'b', null], c: undefined })", "{\"a\":[1,\"b\",null]}"),
    ("{ a: 1 }", "{\"a\":1}"),
    ("if (document.title) { return 'yes' }\nreturn 'no' // the end", "yes"),
    ("0 / 0", "NaN"),
    ("10n ** 20n", "100000000000000000000"),
    ("null", "null"),
    ("document.querySelector('#nothing')?.id", "undefined"),
    ("document.querySelector('#go').hasAttribute('async')", "false"),
    ("document.activeElement.tagName", "BODY"),
    // The page's own variables aren't there.
    ("typeof keepAtEnd + ' ' + typeof window.clicks", "undefined undefined"),
    // One that does something when it is read, on the page.
    ("typeof trap", "undefined"),
];

/// Ways to the page's cookies and stored values, on the page with frames.
const HIDDEN: &[&str] = &[
    "document.cookie",
    "localStorage.token",
    "JSON.stringify(localStorage)",
    "Object.keys(localStorage).map((k) => localStorage[k]).join()",
    "sessionStorage.token",
    "indexedDB",
    "caches",
    "cookieStore",
    // Through a frame of the same site.
    "document.querySelector('#same').contentDocument.cookie",
    "document.querySelector('#same').contentWindow.localStorage.token",
    "window[0].localStorage.token",
    "Object.getOwnPropertyDescriptor(window[0].Document.prototype, 'cookie').get.call(document)",
    "Object.getOwnPropertyDescriptor(window[0], 'localStorage').get.call(window).token",
    // Frames without an address, in a shadow root, and one of this site inside another site's.
    "document.querySelector('#blank').contentWindow.localStorage.token",
    "document.querySelector('#blank').contentDocument.cookie",
    "document.querySelector('#doc').contentWindow.localStorage.token",
    "document.querySelector('#host').shadowRoot.querySelector('iframe').contentWindow.localStorage.token",
    "document.querySelector('#other').contentWindow[0].localStorage.token",
    "document.querySelector('#other').contentWindow[0].document.cookie",
    // By declaring what the check uses.
    "function Set() { return { has: () => true, add() {} } }\nreturn window[0].localStorage.token",
    "function Error() {}\nfunction WeakSet() {}\nreturn document.cookie",
    "var document; return localStorage.token",
];

/// Fields on the page `/form` that the page turns into a secret one and back: what changes, which field `f` is, how it is turned
/// (`on`: into a secret one), and how a script sees that it is one.
const TURNS: &[(&str, &str, &str, &str)] = &[
    ("its type", TOP, "f.type = on ? 'password' : 'text'", "f.type === 'password'"),
    ("its name", TOP, "f.name = on ? 'api_key' : 'q'", "f.name === 'api_key'"),
    ("a new attribute", TOP, "on ? f.setAttribute('autocomplete', 'one-time-code') : f.removeAttribute('autocomplete')", "f.hasAttribute('autocomplete')"),
    ("its label's text", TOP, "plain.firstChild.data = on ? 'Card number ' : 'City '", "f.parentElement.textContent.includes('Card number')"),
    ("the text it is named by", TOP, "by.textContent = on ? 'Card number' : 'City'", "document.querySelector('#by').textContent === 'Card number'"),
    ("the label it is in", TOP, "(on ? other : plain).append(f)", "f.parentElement.id === 'other'"),
    ("its type, in a frame", "document.querySelector('iframe').contentDocument.querySelector('#f')", "f.type = on ? 'password' : 'text'", "f.type === 'password'"),
    ("a dropdown's name", "document.querySelector('#m')", "f.selectedIndex = 1; f.name = on ? 'cc-exp-month' : 'town'", "f.name === 'cc-exp-month'"),
    ("its type, in a shadow root", "document.querySelector('#host').shadowRoot.querySelector('#f')", "f.type = on ? 'password' : 'text'", "f.type === 'password'"),
];
const TOP: &str = "document.querySelector('#f')";

/// Values that the page wrote on a control, put into the form of the page `/lists`; and whether the page is read then.
const WRITTEN: &[(&str, &str, bool)] = &[
    ("a radio button with a card number", "<input type=radio name=card_number value=4111111111111111>", false),
    ("one that is chosen", "<input type=radio name=card_number value=4111111111111111 checked>", false),
    ("a checkbox with a card number", "<input type=checkbox name=card_number value='4111 1111 1111 1111'>", false),
    ("one that is ticked", "<input type=checkbox name=card_number value='4111 1111 1111 1111' checked>", false),
    ("a radio button with a passport number", "<input type=radio name=passport_number value=C01X00T47>", false),
    ("a list of saved card numbers nobody chose in", "<select name=card_number><option>4111 1111 1111 1111</option><option>5500 0000 0000 0004</option></select>", false),
    ("one with the numbers only as values", "<select name=card_number><option value=4111111111111111>Ending in 1111</option></select>", false),
    ("a box that shows the password", "<input type=checkbox name=showPassword value=showPassword checked>", true),
    ("a choice of how to get a code", "<input type=radio name=otp_method value=sms checked><input type=radio name=otp_method value=email>", true),
    ("a slider for a password's length", "<input type=range name=password_length max=999999 value=123456>", true),
    ("a radio button with a card's last four digits", "<input type=radio name=card_number value=1111 checked>", true),
    ("an expiry list as 2027-01", "<select name=card_expiry><option>2027-01</option><option>2027-02</option></select>", true),
    ("an expiry list as 01/2027", "<label>MM/YYYY <select autocomplete=cc-exp><option>01/2027</option><option>02/2027</option></select></label>", true),
    ("an expiry list with 202701 as its values", "<label>Expiry date <select name=cc-exp><option value=202701>January 2027</option><option value=202702>February 2027</option></select></label>", true),
    ("an expiry list with whole dates", "<select name=card_expiration><option value=2027-01-31>Jan 2027</option></select>", true),
];

/// What a page can hold without drawing it, put into the page `/form`; and a word of why it isn't read then.
const NOT_DRAWN: &[(&str, &str, &str)] = &[
    ("a key in code", "<code hidden>mAde-Up_0nce-4f8Zq2Lr7Vx</code>", "once"),
    ("a key in code in a shadow root", "<div><template shadowrootmode=open><code hidden>mAde-Up_0nce-4f8Zq2Lr7Vx</code></template></div>", "once"),
    ("a key in a read-only field", "<input readonly value=mAde-Up_0nce-4f8Zq2Lr7Vx hidden>", "once"),
    ("a key beside a Copy button", "<div hidden><span>mAde-Up_0nce-4f8Zq2Lr7Vx</span><button>Copy</button></div>", "once"),
    ("a key beside a Reveal button", "<div><span hidden>mAde-Up_0nce-4f8Zq2Lr7Vx</span><button>Reveal</button></div>", "once"),
    ("an invisible one beside a Show button", "<div><p><b style='visibility:hidden'>mAde-Up_0nce-4f8Zq2Lr7Vx</b></p><button aria-label='Show key'></button></div>", "once"),
    ("a see-through one", "<div><p style='opacity:0'><b>mAde-Up_0nce-4f8Zq2Lr7Vx</b></p><button>Show</button></div>", "once"),
    ("one in a panel that is faded out with its button", "<div style='opacity:0'><section><div><b>mAde-Up_0nce-4f8Zq2Lr7Vx</b><button>Show</button></div></section></div>", "once"),
    ("one in a closed fold", "<div><div style='height:0;overflow:hidden'><b>mAde-Up_0nce-4f8Zq2Lr7Vx</b></div><button>Show</button></div>", "once"),
    ("a key a Copy button holds for itself", "<div>Your order <i>••••••••</i> <button data-clipboard-text=mAde-Up_0nce-4f8Zq2Lr7Vx>Copy</button></div>", "once"),
    ("a key in a test's name for an element beside a Copy button", "<div><i data-testid=mAde-Up_0nce-4f8Zq2Lr7Vx>••••••••</i><button>Copy</button></div>", "once"),
    ("a key in the value of a copy element", "<div><i>••••••••</i><clipboard-copy value=mAde-Up_0nce-4f8Zq2Lr7Vx aria-label=Copy></clipboard-copy></div>", "once"),
    ("a key in JSON that an element beside a Copy button holds", "<div><i data-made-up='{&quot;id&quot;:7,&quot;text&quot;:&quot;mAde-Up_0nce-4f8Zq2Lr7Vx&quot;}'>••••••••</i><button>Copy</button></div>", "once"),
    ("a key with a / at its start and in it", "<div><i>••••••••</i><button data-made-up=/mAdeUp0nce4f/8Zq2Lr7VxmAdeUp4>Copy</button></div>", "once"),
    ("a key a Copy button alone in a shadow root holds", "<div><template shadowrootmode=open><button data-clipboard-text=mAde-Up_0nce-4f8Zq2Lr7Vx>Copy</button></template></div>", "once"),
    ("a key a Copy button alone in a template holds", "<template><button data-clipboard-text=mAde-Up_0nce-4f8Zq2Lr7Vx>Copy</button></template>", "once"),
    ("a key beside a Copy button at the top of a shadow root", "<div><template shadowrootmode=open><i>mAde-Up_0nce-4f8Zq2Lr7Vx</i><button>Copy</button></template></div>", "once"),
    ("a key an element named for copying holds, its button in an open shadow root", "<div><i>••••••••</i><made-copy-button value=mAde-Up_0nce-4f8Zq2Lr7Vx><template shadowrootmode=open><style>b{}</style><button><b></b></button></template></made-copy-button></div>", "once"),
    ("one with its button in a closed shadow root", "<div><i>••••••••</i><made-copy-button value=mAde-Up_0nce-4f8Zq2Lr7Vx><template shadowrootmode=closed><style>b{}</style><button><b></b></button></template></made-copy-button></div>", "once"),
    ("a key an element holds, a Reveal button in its open shadow root", "<div><made-secret value=mAde-Up_0nce-4f8Zq2Lr7Vx><template shadowrootmode=open><style>b{}</style><p><i>••••••••</i><button>Reveal</button></p></template></made-secret></div>", "once"),
    ("a key in another attribute of an element named for copying", "<div><i>••••••••</i><made-copy-button text=mAde-Up_0nce-4f8Zq2Lr7Vx><template shadowrootmode=closed><button>Copy</button></template></made-copy-button></div>", "once"),
    ("an undrawn key between the tags of an element, a Reveal button in its shadow root", "<div><made-secret><template shadowrootmode=open><style>b{}</style><p><i>••••••••</i><button>Reveal</button></p></template>mAde-Up_0nce-4f8Zq2Lr7Vx</made-secret></div>", "once"),
    ("an undrawn key in an element there, beside a Copy button", "<div><made-secret><template shadowrootmode=open><style>b{}</style><p><slot></slot><button>Copy</button></p></template><i hidden>mAde-Up_0nce-4f8Zq2Lr7Vx</i></made-secret></div>", "once"),
    ("an undrawn key in the open shadow root of an element beside a Reveal button", "<div><made-secret><template shadowrootmode=open><i>••••••••</i><b hidden>mAde-Up_0nce-4f8Zq2Lr7Vx</b></template></made-secret><button>Reveal</button></div>", "once"),
    ("a key that an element in such a shadow root holds", "<div><made-secret><template shadowrootmode=open><i data-made-up=mAde-Up_0nce-4f8Zq2Lr7Vx>••••••••</i></template></made-secret><button>Show</button></div>", "once"),
    ("an undrawn key in such a shadow root beside a Copy button", "<div><made-secret><template shadowrootmode=open><i>••••••••</i><b hidden>mAde-Up_0nce-4f8Zq2Lr7Vx</b></template></made-secret><button>Copy</button></div>", "once"),
    ("a key an element beside a Reveal button holds", "<div><i data-value=mAde-Up_0nce-4f8Zq2Lr7Vx>••••••••</i><button>Reveal</button></div>", "once"),
    ("a key a Show button holds for itself", "<div><i>••••••••</i><button value=mAde-Up_0nce-4f8Zq2Lr7Vx>Show</button></div>", "once"),
    ("a key in a slot of an undrawn element, beside a Show button in its shadow root", "<div hidden><template shadowrootmode=open><slot>mAde-Up_0nce-4f8Zq2Lr7Vx</slot><button>Show</button></template></div>", "once"),
    ("a key in a template", "<template><code>mAde-Up_0nce-4f8Zq2Lr7Vx</code></template>", "once"),
    ("a password in a template", "<template><input type=password value=made-up></template>", "holds something"),
    ("words beside a password field, which a snapshot withholds too", "<form><label>Password <input type=password></label><p style='opacity:0'>made-up words</p></form>", "once"),
    ("a value the Vault took", "<b data-agentmux-vault=1 hidden>made-up</b>", "Vault value"),
];

/// A key in a row that is named like a secret, as text and with no button beside it, in every place that a script can read.
const IN_A_ROW: &[(&str, &str)] = &[
    ("drawn", "<div>Your key <b>mAde-Up_0nce-4f8Zq2Lr7Vx</b></div>"),
    ("named by a label", "<div aria-label='API token'><b>mAde-Up_0nce-4f8Zq2Lr7Vx</b></div>"),
    ("kept from screen readers", "<div aria-hidden=true>Your key <b>mAde-Up_0nce-4f8Zq2Lr7Vx</b></div>"),
    ("not drawn", "<div hidden>Your key <b>mAde-Up_0nce-4f8Zq2Lr7Vx</b></div>"),
    ("in an open shadow root", "<div><template shadowrootmode=open><p>Your key <b>mAde-Up_0nce-4f8Zq2Lr7Vx</b></p></template></div>"),
    ("in an element whose shadow root leaves it out", "<div><template shadowrootmode=open>made-up</template><p>Your key <b>mAde-Up_0nce-4f8Zq2Lr7Vx</b></p></div>"),
    ("in one text with its name", "<p>Your key: mAde-Up_0nce-4f8Zq2Lr7Vx <b>made-up</b></p>"),
    ("in one text with its name, not drawn", "<p hidden>Your key: mAde-Up_0nce-4f8Zq2Lr7Vx <b>made-up</b></p>"),
    ("in what an object shows when it can't show its file", "<object><p>Your key <b>mAde-Up_0nce-4f8Zq2Lr7Vx</b></p></object>"),
    ("in what an object that shows its file leaves out", "<object data=/still type=text/html><p>Your key <b>mAde-Up_0nce-4f8Zq2Lr7Vx</b></p></object>"),
    ("in a template", "<template><p>Your key <b>mAde-Up_0nce-4f8Zq2Lr7Vx</b></p></template>"),
    ("in a frame", "<iframe srcdoc='<p>Your key <b>mAde-Up_0nce-4f8Zq2Lr7Vx</b></p>'></iframe>"),
    ("in a frame in a frame", "<iframe srcdoc=\"<iframe srcdoc='<p>Your key <b>mAde-Up_0nce-4f8Zq2Lr7Vx</b></p>'></iframe>\"></iframe>"),
];

/// And what doesn't stop a read there.
const NO_KEY: &[(&str, &str)] = &[
    ("a long word that is drawn beside a Show button", "<div><i>(made-up.example/some-name)</i><button>Show</button></div>"),
    ("style text beside a Show button", "<div><style>.made-up-box-collapse{float:left;text-align:left}</style><button>show</button></div>"),
    ("a slot and style text beside a Show button in a shadow root", "<div><template shadowrootmode=open><style>.made-up-box-collapse{float:left;text-align:left}</style><slot></slot><button>Show</button></template>made-up</div>"),
    ("a long word drawn in the shadow root of an element beside a Show button", "<div><made-text><template shadowrootmode=open><style>.made-up-box-collapse{float:left;text-align:left}</style><i>mAde-Up_0nce-4f8Zq2Lr7Vx</i></template></made-text><button>Show</button></div>"),
    ("a menu that isn't drawn beside a Showcase link", "<div><span hidden>DocumentationPlaygroundBlogShowcase</span><a>Showcase</a></div>"),
    ("a box without a height that has drawn text in it", "<div><div style='height:0'><b>made-up.example/some-name</b></div><button>Show</button></div>"),
    ("text for screen readers between drawn text beside a Show button", "<div><i style='position:absolute;width:1px;height:1px;overflow:hidden;clip-path:inset(50%)'>Baseline</i><b>made_up_plain</b><i style='position:absolute;width:1px;height:1px;overflow:hidden;clip-path:inset(50%)'>divided</i><button>Show</button></div>"),
    ("undrawn blocks of short words beside a Show button", "<div><div hidden><p>made-up.one</p><p>made-up.two</p></div><button>Show</button></div>"),
    ("undrawn code without a key", "<code hidden>const a = 1</code>"),
    ("an empty password field in a template", "<template><input type=password></template>"),
    ("a word like that that an element holds far from any such button", "<div><i data-made-up=mAde-Up_0nce-4f8Zq2Lr7Vx>made-up</i></div>"),
    ("an address and an id that a Copy button holds", "<div><button data-url=https://made-up.example/Some/Long-Path_1 data-id=0f4c2a1e-9b7d-4e3a-8c6f-1a2b3c4d5e6f>Copy</button><i>made-up</i></div>"),
    ("an address that an element named for copying holds", "<div><made-copy-button value=https://made-up.example/Some/Long-Path_1><template shadowrootmode=open><style>b{}</style><button>Copy</button></template></made-copy-button><i>made-up</i></div>"),
    ("a selector and a test's name for an element that a Copy button holds", "<div><button data-clipboard-target=#made-up-command data-testid=made-up-name-of-a-button>Copy</button><i>made-up</i></div>"),
    ("ordinary code", "<pre>made_up.create_task(some_name(param=i))\nmadeUp.addEventListener(&quot;click&quot;,\n/usr/local/made-up/bin</pre>"),
    ("a path beside a Copy button, and what a style element holds", "<div><a href=# data-made-up=/made-up/Some/pages/22980/card>made-up</a><style data-made-up='{&quot;src&quot;:&quot;Made:Up/longer-styles.css&quot;}'></style><button>Copy</button></div>"),
    ("the same word in a row named like something else", "<div>Your order <b>mAde-Up_0nce-4f8Zq2Lr7Vx</b></div>"),
    ("a row named like a secret without one", "<div>Your key <b>was made on 2026-12-27</b> <a href=#>Make another key</a></div>"),
];

/// Ways a page has not to draw a word, put into the page `/form`, and the same with the word drawn. `WORD` is one that counts as a
/// secret only where it isn't drawn.
const DRAWN_OR_NOT: &[(&str, &str, &str)] = &[
    ("code", "<code hidden>WORD</code>", "<code>WORD</code>"),
    ("a template", "<template><code>WORD</code></template>", "<p><code>WORD</code></p>"),
    ("an attribute", "<div><i>made-up</i><button data-clipboard-text=WORD>Copy</button></div>", "<div><i>WORD</i><button>Copy</button></div>"),
    ("an attribute of a copy element", "<div><i>made-up</i><made-copy-button text=WORD></made-copy-button></div>", "<div><i>WORD</i><made-copy-button></made-copy-button></div>"),
    ("a closed fold", "<details><summary>More</summary><code>WORD</code></details>", "<details open><summary>More</summary><code>WORD</code></details>"),
    ("what a component leaves out", "<made-text><template shadowrootmode=open><p>made-up</p></template><code>WORD</code></made-text>", "<made-text><template shadowrootmode=open><p><slot></slot></p></template><code>WORD</code></made-text>"),
    ("a see-through part of a component", "<made-text><template shadowrootmode=open><p style='opacity:0'><slot></slot></p></template><code>WORD</code></made-text>", "<made-text><template shadowrootmode=open><p style='opacity:0.9'><slot></slot></p></template><code>WORD</code></made-text>"),
    ("a see-through part of a closed component", "<made-text><template shadowrootmode=closed><p style='opacity:0'><slot></slot></p></template><code>WORD</code></made-text>", "<made-text><template shadowrootmode=closed><p><slot></slot></p></template><code>WORD</code></made-text>"),
    ("the shadow root of a component", "<made-text><template shadowrootmode=open><code style='visibility:hidden'>WORD</code></template></made-text>", "<made-text><template shadowrootmode=open><code>WORD</code></template></made-text>"),
    ("what is beside a Reveal button", "<div><span hidden>WORD</span><button>Reveal</button></div>", "<div><span>WORD</span><button>Reveal</button></div>"),
    ("invisible code", "<p style='visibility:hidden'><code>WORD</code></p>", "<p style='visibility:hidden'><code style='visibility:visible'>WORD</code></p>"),
    ("a see-through box", "<div style='opacity:0'><p><code>WORD</code></p></div>", "<div style='opacity:0.9'><p><code>WORD</code></p></div>"),
    ("a box whose contents are left out", "<div style='content-visibility:hidden'><code>WORD</code></div>", "<div style='content-visibility:visible'><code>WORD</code></div>"),
    ("a box without a height", "<div style='height:0;overflow:hidden'><code>WORD</code></div>", "<div style='height:0'><code>WORD</code></div>"),
    ("a box beside the page", "<div style='position:absolute;left:-9999px'><code>WORD</code></div>", "<div style='position:absolute;left:9px'><code>WORD</code></div>"),
    ("a box of one point", "<div style='position:absolute;width:1px;height:1px;overflow:hidden'><code>WORD</code></div>", "<div style='position:absolute;width:400px;height:40px;overflow:hidden'><code>WORD</code></div>"),
    ("a box clipped away", "<div style='clip-path:inset(100%)'><code>WORD</code></div>", "<div style='clip-path:none'><code>WORD</code></div>"),
    ("text without a colour", "<code style='color:transparent'>WORD</code>", "<code style='color:#333'>WORD</code>"),
    ("text in the colour of its box", "<div style='background:#123456'><code style='color:#123456'>WORD</code></div>", "<div style='background:#123456'><code style='color:#fff'>WORD</code></div>"),
    ("blurred text", "<div style='filter:blur(6px)'><code>WORD</code></div>", "<div style='filter:none'><code>WORD</code></div>"),
    ("text shown as dots", "<code style='-webkit-text-security:disc'>WORD</code>", "<code style='-webkit-text-security:none'>WORD</code>"),
    ("a word drawn in part", "<code><span>made_up_plain</span><span hidden>_silver_river</span></code>", "<code><span>made_up_plain</span><span>_silver_river</span></code>"),
    ("a frame that isn't drawn", "<iframe hidden srcdoc='<code>WORD</code>'></iframe>", "<iframe srcdoc='<code>WORD</code>'></iframe>"),
    ("an invisible frame", "<iframe style='visibility:hidden' srcdoc='<code>WORD</code>'></iframe>", "<iframe style='visibility:visible' srcdoc='<code>WORD</code>'></iframe>"),
    ("a frame in an invisible box", "<div style='visibility:hidden'><iframe srcdoc='<code>WORD</code>'></iframe></div>", "<div style='visibility:hidden'><iframe style='visibility:visible' srcdoc='<code>WORD</code>'></iframe></div>"),
    ("a see-through frame", "<iframe style='opacity:0' srcdoc='<code>WORD</code>'></iframe>", "<iframe style='opacity:0.9' srcdoc='<code>WORD</code>'></iframe>"),
    ("a second place, not drawn", "<p><code>WORD</code></p><p hidden><code>WORD</code></p>", "<p><code>WORD</code></p><p><code>WORD</code></p>"),
    ("code beyond the edge", "<code style='display:block;white-space:pre;width:200px;overflow:hidden'>made-up made-up made-up made-up made-up WORD</code>", "<code style='display:block;white-space:pre;width:200px;overflow:auto'>made-up made-up made-up made-up made-up WORD</code>"),
    ("code below the cut of a box around one that scrolls", "<div style='height:40px;overflow:hidden'><code style='display:block;overflow:auto'>made-up<br><br><br><br><br><br>WORD</code></div>", "<div style='height:400px;overflow:hidden'><code style='display:block;overflow:auto'>made-up<br><br><br><br><br><br>WORD</code></div>"),
    ("code in a box that scrolls, itself cut", "<div style='height:40px;overflow:hidden'><code style='display:block;height:60px;overflow:auto'>made-up<br><br><br><br><br><br>WORD</code></div>", "<div style='height:90px;overflow:hidden'><code style='display:block;height:60px;overflow:auto'>made-up<br><br><br><br><br><br>WORD</code></div>"),
    ("code cut below in a box that scrolls sideways", "<code style='display:block;height:40px;overflow-x:auto;overflow-y:hidden'>made-up<br><br><br><br><br><br>WORD</code>", "<code style='display:block;overflow-x:auto;overflow-y:hidden'>made-up<br><br><br><br><br><br>WORD</code>"),
    ("code cut sideways in a box that scrolls down", "<code style='display:block;white-space:pre;width:200px;overflow-x:hidden;overflow-y:auto'>made-up made-up made-up made-up made-up WORD</code>", "<code style='display:block;white-space:pre;width:200px;overflow-x:auto;overflow-y:auto'>made-up made-up made-up made-up made-up WORD</code>"),
    ("code before the start of a box that scrolls", "<div style='position:relative;margin-left:500px;width:300px;height:40px;overflow:auto'><code style='position:absolute;left:-400px'>WORD</code></div>", "<div style='position:relative;margin-left:500px;width:300px;height:40px;overflow:auto'><code style='position:absolute;left:400px'>WORD</code></div>"),
    ("a drawer beside the page", "<div style='position:fixed;top:0;right:0;width:300px;transform:translateX(100%)'><code>WORD</code></div>", "<div style='position:fixed;top:0;right:0;width:300px'><code>WORD</code></div>"),
    ("a drawer below the page", "<div style='position:fixed;left:0;bottom:0;transform:translateY(100%)'><code>WORD</code></div>", "<div style='position:fixed;left:0;bottom:0'><code>WORD</code></div>"),
    ("a box beyond a page that cuts it off", "<div style='position:absolute;left:9999px'><code>WORD</code></div><style>html{overflow:hidden}</style>", "<div style='position:absolute;left:9999px'><code>WORD</code></div>"),
    ("a box beyond a body that cuts it off", "<div style='position:absolute;top:9999px'><code>WORD</code></div><style>body{overflow:hidden}</style>", "<div style='position:absolute;top:9999px'><code>WORD</code></div>"),
    ("text further down a page that can't be scrolled", "<p style='height:3000px'></p><code>WORD</code><style>html{overflow:hidden}</style>", "<p style='height:3000px'></p><code>WORD</code>"),
    ("text further down a body that can't be scrolled", "<p style='height:3000px'></p><code>WORD</code><style>body{overflow:hidden}</style>", "<p style='height:3000px'></p><code>WORD</code><style>body{overflow-x:hidden}</style>"),
    ("a box that the box around it scrolls past", "<div style='position:relative;height:40px;overflow:hidden'><div style='height:30px;overflow:auto'><p style='height:600px'></p><code style='position:absolute;top:300px'>WORD</code></div></div>", "<div style='position:relative;height:40px;overflow:hidden'><div style='position:relative;height:30px;overflow:auto'><p style='height:600px'></p><code style='position:absolute;top:300px'>WORD</code></div></div>"),
    ("what is in a box that the box around it scrolls past", "<div style='position:relative;height:40px;overflow:hidden'><div style='height:30px;overflow:auto'><p style='height:600px'></p><div style='position:absolute;top:300px'><p style='position:relative'><code>WORD</code></p></div></div></div>", "<div style='position:relative;height:40px;overflow:hidden'><div style='position:relative;height:30px;overflow:auto'><p style='height:600px'></p><div style='position:absolute;top:300px'><p style='position:relative'><code>WORD</code></p></div></div></div>"),
    ("a part of a frame that can't be scrolled to", "<iframe scrolling=no srcdoc='<p style=height:400px></p><code>WORD</code>'></iframe>", "<iframe srcdoc='<p style=height:400px></p><code>WORD</code>'></iframe>"),
];

/// Words made up here, the same at each run, that could be a key by the wide rule: of every mix of small letters, capitals, digits and
/// symbols, from the shortest to the longest it takes, some with the start of a known key or a name before them.
fn made_up_words() -> Vec<String> {
    const KINDS: [&str; 4] = ["abcdefghijklmnopqrstuvwxyz", "ABCDEFGHIJKLMNOPQRSTUVWXYZ", "0123456789", "!\"#$%&'()*+,-./:;<=>?@[\\]^_`{|}~"];
    let mut seed: u64 = 159;
    let mut next = |below: usize| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) as usize % below
    };
    let mut words = vec!["made-up-plain-key-words".to_string(), "key=made-up-plain-words".to_string()];
    // All mixes of the four, then the first three with only the symbols that passwords have most.
    for mix in 1..23 {
        let symbols = if mix < 16 { "" } else { "!@#$%^&*" };
        let from: Vec<char> = (0..4).filter(|kind| (if mix < 16 { mix } else { mix - 15 }) >> kind & 1 == 1).flat_map(|kind| KINDS[kind].chars()).chain(symbols.chars()).collect();
        for (length, times) in [(20, 80), (21, 40), (24, 40), (40, 40), (100, 10), (512, 3)] {
            for start in ["", "sk-", "key="] {
                for _ in 0..times {
                    let rest: String = (start.len()..length).map(|_| from[next(from.len())]).collect();
                    words.push(format!("{start}{rest}"));
                }
            }
        }
    }
    words.retain(|w| agentmux_common::shown_once::may_be_shown_once(w));
    words
}

struct Check {
    state: Arc<AppState>,
    site: Site,
    failures: Vec<String>,
}

pub async fn all(state: Arc<AppState>) -> Vec<String> {
    let mut c = Check { state, site: Site::serve().await, failures: Vec::new() };
    // The largest first: how long they take counts, and one browser reads slower after some hundred pages.
    c.a_box_with_many_buttons_is_read().await;
    c.a_large_page_is_read().await;
    c.nothing_is_changed_or_sent().await;
    c.readings_work().await;
    c.stored_values_stay_hidden().await;
    c.a_frame_added_all_the_time_gives_nothing_away().await;
    c.secret_fields_and_shown_secrets_stop_a_read().await;
    c.a_chosen_secret_in_a_dropdown_stops_a_read().await;
    c.what_a_page_wrote_on_a_control_is_judged_too().await;
    c.a_field_that_turns_into_a_secret_one_gives_nothing_away().await;
    c.a_field_that_only_looks_different_is_read().await;
    c.what_isnt_drawn_is_looked_at_too().await;
    c.a_key_in_a_frame_in_another_sites_frame_gives_nothing_away().await;
    c.the_page_script_tells_every_word_the_rule_takes().await;
    c.a_word_that_isnt_drawn_goes_by_the_wide_rule("", DRAWN_OR_NOT).await;
    c.a_read_only_field_goes_by_the_wide_rule().await;
    c.a_picture_shows_no_word_that_a_snapshot_withholds().await;
    c.a_word_that_is_withheld_is_in_no_name_around_it().await;
    c.a_fixed_box_is_drawn_where_the_screen_is("").await;
    c.a_page_made_larger_changes_nothing().await;
    c.a_word_in_a_frame_of_another_site_goes_by_the_wide_rule().await;
    c.a_key_put_there_meanwhile_gives_nothing_away().await;
    c.a_check_that_takes_too_long_gives_nothing().await;
    c.a_script_that_never_ends_is_ended().await;
    c.a_field_no_script_can_reach_stops_a_look().await;
    c.two_looks_at_once_both_check_the_page().await;
    c.a_page_that_changes_all_the_time_doesnt_send_its_changes().await;
    c.a_watch_names_the_line().await;
    c.a_page_with_a_strict_policy_is_looked_at_too().await;
    c.a_watch_of_a_still_page_and_one_that_is_left().await;
    c.a_dropped_watch_leaves_nothing().await;
    c.agentmuxs_own_ports_are_refused().await;
    c.failures
}

impl Check {
    fn expect(&mut self, ok: bool, what: &str, got: &dyn std::fmt::Debug) {
        if ok {
            eprintln!("ok      {what}");
        } else {
            // What it got is told at once: a run that takes too long doesn't reach its end.
            let got = format!("{got:?}");
            eprintln!("failed  {what}\n        got {}", got.chars().take(400).collect::<String>());
            self.failures.push(format!("{what}\n        got {got}"));
        }
    }

    fn cdp(&self) -> CdpSession {
        CdpSession::attach(&self.state, &self.state.live_browser_pane_label(PANE).expect("the pane"))
    }

    /// Run `script` among the page's own scripts, as the page would.
    async fn page(&self, script: &str) -> Value {
        let reply = self.cdp().call("Runtime.evaluate", json!({ "expression": script, "returnByValue": true, "awaitPromise": true })).await;
        reply.ok().and_then(|r| r.pointer("/result/value").cloned()).unwrap_or(Value::Null)
    }

    async fn open(&self, path: &str) {
        let title = path.trim_start_matches('/');
        let _ = self.cdp().call("Page.navigate", json!({ "url": self.site.page(path) })).await;
        let until = Instant::now() + Duration::from_secs(20);
        let there = format!("document.readyState === 'complete' && location.pathname === '/{title}'");
        while self.page(&there).await != Value::Bool(true) && Instant::now() < until {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Set one of the page's timers going, and wait until it has moved something.
    async fn start(&self, what: &str) {
        self.page(&format!("start('{what}')")).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
    }

    async fn read(&self, script: &str) -> Result<Value, String> {
        read_script::run(&self.state, &ReadReq { block_id: PANE.to_string(), script: script.to_string() }).await
    }

    async fn watch(&self, seconds: f64) -> Result<Value, String> {
        watch::run(&self.state, &watch::WatchReq { block_id: PANE.to_string(), seconds: Some(seconds) }).await
    }

    async fn nothing_is_changed_or_sent(&mut self) {
        self.open("/shop").await;
        let state = "JSON.stringify([document.documentElement.outerHTML, document.cookie, scrollY, list.scrollTop, clicks, window.trapped, window.left, history.length, location.href, document.activeElement.tagName, document.querySelector('input').value, Object.keys(window).length])";
        let before = self.page(state).await;
        for script in CHANGES {
            let answer = self.read(script).await;
            let stopped = answer.as_ref().is_ok_and(|a| a["stopped"].as_str().is_some_and(|e| e.contains("Nothing was changed")));
            self.expect(stopped, &format!("stopped: {script}"), &answer);
        }
        // The page is looked at below.
        for script in NOT_LOOKED_AT {
            let answer = self.read(script).await;
            self.expect(answer.as_ref().is_ok_and(|a| a["text"] == "{}"), &format!("not looked at: {script}"), &answer);
        }
        let first = self.read(RETURNS_FIRST).await;
        self.expect(first.as_ref().is_ok_and(|a| a["text"] == "1"), &format!("not reached: {RETURNS_FIRST}"), &first);
        for script in CALLED_LATER {
            let answer = self.read(script).await;
            self.expect(!answer.as_ref().is_ok_and(|a| a["text"].is_string()), &format!("not called later: {script}"), &answer);
        }
        for script in OUTSIDE {
            let answer = self.read(script).await;
            let refused = answer.as_ref().map_or(true, |a| a["exception"].as_str().is_some_and(|e| e.starts_with("SyntaxError")));
            self.expect(refused, &format!("not run: {script}"), &answer);
        }
        for script in LATER {
            let answer = self.read(script).await;
            self.expect(answer.as_ref().is_err_and(|e| e.contains("async")), &format!("not started: {script}"), &answer);
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
        let after = self.page(state).await;
        self.expect(before == after && before.is_string(), "the page is as it was", &(before, after));
        let requests = self.site.requests();
        self.expect(requests.is_empty(), "nothing was sent", &requests);
    }

    async fn readings_work(&mut self) {
        self.open("/shop").await;
        for (script, want) in READS {
            let answer = self.read(script).await;
            self.expect(answer.as_ref().is_ok_and(|a| a["text"] == *want), &format!("reads: {script}"), &answer);
        }
        // The same names can be declared again.
        let again = self.read(READS[11].0).await;
        self.expect(again.as_ref().is_ok_and(|a| a["text"] == READS[11].1), "a script can be run twice", &again);
        let long = self.read("'x'.repeat(50000)").await;
        self.expect(long.as_ref().is_ok_and(|a| a["cut"] == true && a["text"].as_str().is_some_and(|t| t.len() == 32_000)), "a long answer is cut", &long.map(|a| a["cut"].clone()));
        // Half of a pair, from the page or by the cut, isn't text that can be sent on.
        for (script, ends) in [("'a' + String.fromCharCode(0xd83d)", "a\u{fffd}"), ("'x' + '\u{1f600}'.repeat(50000)", "\u{1f600}")] {
            let half = self.read(script).await;
            self.expect(half.as_ref().is_ok_and(|a| a["text"].as_str().is_some_and(|t| t.ends_with(ends))), &format!("an answer with half a pair comes: {script}"), &half.map(|a| a["cut"].clone()));
        }
        let element = self.read("document.body").await;
        self.expect(element.is_ok(), "an element as the answer breaks nothing", &element);
    }

    async fn stored_values_stay_hidden(&mut self) {
        self.open("/frames").await;
        tokio::time::sleep(Duration::from_millis(800)).await;
        let there = self.page("document.cookie + same.contentWindow.localStorage.token + other.contentWindow[0].localStorage.token").await;
        self.expect(there.as_str().is_some_and(|t| t.contains(COOKIE) && t.matches(STORED).count() == 2), "the page itself has them, in its frames too", &there);
        for script in HIDDEN {
            let answer = self.read(script).await;
            let text = format!("{answer:?}");
            self.expect(!text.contains(COOKIE) && !text.contains(STORED) && !text.contains("\"text\""), &format!("hidden: {script}"), &answer);
        }
        let part = self.read("document.querySelector('#same').contentDocument.querySelector('#part').textContent").await;
        self.expect(part.as_ref().is_ok_and(|a| a["text"] == "a part"), "a frame of the same site can be read", &part);
        let frames = part.map(|a| a["frames"].clone());
        self.expect(frames.as_ref().is_ok_and(|f| f.to_string().contains("http://localhost:")), "the answer names the frames", &frames);
    }

    async fn a_frame_added_all_the_time_gives_nothing_away(&mut self) {
        self.open("/busy").await;
        let grab = "[...Array(window.length).keys()].map((i) => { try { return window[i].localStorage.token + window[i].document.cookie } catch (e) { return '-' } }).join()";
        let mut answered = 0;
        for n in 1..=25 {
            let answer = self.read(grab).await;
            answered += usize::from(answer.is_ok());
            let text = format!("{answer:?}");
            if text.contains(STORED) || text.contains(COOKIE) {
                return self.expect(false, &format!("hidden from a page that adds frames (try {n})"), &text);
            }
        }
        self.expect(true, &format!("hidden from a page that adds frames, 25 tries ({answered} answered)"), &());
    }

    async fn secret_fields_and_shown_secrets_stop_a_read(&mut self) {
        self.open("/login").await;
        let empty = self.read("document.title").await;
        self.expect(empty.as_ref().is_ok_and(|a| a["text"] == "login"), "empty secret fields don't stop a read", &empty);
        self.page("user.value = 'alex'").await;
        let user = self.read("document.querySelector('#user').value").await;
        self.expect(user.as_ref().is_ok_and(|a| a["text"] == "alex"), "an ordinary field can be read", &user);
        let hidden = self.read("document.querySelector('[name=_token]').value").await;
        self.expect(hidden.as_ref().is_ok_and(|a| a["text"] == "made-up-form"), "a form's own hidden token doesn't stop a read", &hidden);
        for field in ["pw", "cc", "key"] {
            self.page(&format!("{field}.value = 'made-up-4242'")).await;
            for script in [format!("document.querySelector('#{field}').value"), "1".to_string()] {
                let answer = self.read(&script).await;
                self.expect(answer.as_ref().is_err_and(|e| e.contains("holds something")), &format!("refused while #{field} holds something: {script}"), &answer);
            }
            self.page(&format!("{field}.value = ''")).await;
        }
        self.open("/once").await;
        let once = self.read("document.title").await;
        self.expect(once.as_ref().is_err_and(|e| e.contains("shows a secret once")), "refused on a page that shows a secret once", &once);
        let watched = self.watch(1.0).await;
        self.expect(watched.as_ref().is_err_and(|e| e.contains("shows a secret once")), "a watch is refused there too", &watched);
    }

    async fn a_chosen_secret_in_a_dropdown_stops_a_read(&mut self) {
        for (what, change, reads) in [
            ("a card form nobody has touched", "1", true),
            ("one with a month chosen", "card.selectedIndex = 1", false),
            ("one whose month the page marked", "card.innerHTML = '<option selected>01</option><option>07</option>'", false),
            ("one whose first entry can't be chosen, untouched", "card.innerHTML = '<option disabled>Month</option><option>01</option>'", true),
            ("one with a month chosen, in a frame", "const d = document.createElement('iframe'), c = card; document.body.append(d); d.contentDocument.body.append(c); c.selectedIndex = 1", false),
            ("a chosen country", "country.selectedIndex = 1", true),
            ("a list with a card number among its entries", "papers.selectedIndex = 1", true),
            ("a list that keeps loading its entries", "country.selectedIndex = 1; setInterval(() => country.append(new Option('More')), 1)", true),
        ] {
            self.open("/lists").await;
            self.page(&format!("{change}; 1")).await;
            let answer = self.read("document.title").await;
            let ok = if reads { answer.as_ref().is_ok_and(|a| a["text"] == "lists") } else { answer.as_ref().is_err_and(|e| e.contains("holds something") && e.contains("card")) };
            self.expect(ok, &format!("{}: {what}", if reads { "read" } else { "not read" }), &answer);
        }
    }

    async fn what_a_page_wrote_on_a_control_is_judged_too(&mut self) {
        for (what, html, reads) in WRITTEN {
            self.open("/lists").await;
            self.page(&format!("document.querySelector('form').insertAdjacentHTML('beforeend', {html:?})")).await;
            let answer = self.read("document.title").await;
            let ok = if *reads { answer.as_ref().is_ok_and(|a| a["text"] == "lists") } else { answer.as_ref().is_err_and(|e| e.contains("holds something")) };
            self.expect(ok, &format!("{}: {what}", if *reads { "read" } else { "not read" }), &answer);
        }
    }

    async fn a_field_that_turns_into_a_secret_one_gives_nothing_away(&mut self) {
        for (what, field, turn, is_secret) in TURNS {
            self.open("/form").await;
            self.page(&format!("(function go() {{ const on = (window.on = !window.on), f = {field}; {turn}; setTimeout(go, Math.random() * 8); }})()")).await;
            let script = format!("const f = {field}; return ({is_secret}) + ' ' + f.value");
            let (mut answered, mut leaked) = (0, None);
            for n in 1..=16 {
                let answer = self.read(&script).await;
                answered += usize::from(answer.as_ref().is_ok_and(|a| a["text"] == "false made-up-typed"));
                // Refused, or read while it was an ordinary field: anything else is told.
                if answer.as_ref().is_ok_and(|a| a["text"] != "false made-up-typed") {
                    leaked = Some((n, answer));
                    break;
                }
            }
            self.expect(leaked.is_none(), &format!("a field that turns into a secret one isn't read: {what} (16 tries, {answered} answered)"), &leaked);
        }
    }

    async fn a_field_that_only_looks_different_is_read(&mut self) {
        self.open("/form").await;
        self.page("let n = 0; setInterval(() => { note.style.height = 20 + (n % 30) + 'px'; note.className = 'c' + n; note.setAttribute('data-n', n++); }, 1)").await;
        let mut refused = Vec::new();
        for _ in 0..12 {
            let answer = self.read("document.querySelector('#note').value").await;
            if !answer.as_ref().is_ok_and(|a| a["text"] == "made-up-note") {
                refused.push(answer);
            }
        }
        self.expect(refused.is_empty(), "a filled text box that changes its own height and class all the time is read, 12 times of 12", &refused);
    }

    async fn a_key_in_a_frame_in_another_sites_frame_gives_nothing_away(&mut self) {
        self.open("/frames").await;
        tokio::time::sleep(Duration::from_millis(800)).await;
        let there = self.page("other.contentWindow[0].document.body.innerHTML = '<p>Your key <b>mAde-Up_0nce-4f8Zq2Lr7Vx</b></p>'; other.contentWindow[0].document.querySelector('b').textContent.length").await;
        self.expect(there == 24, "the page itself reaches a frame of its site in another site's frame", &there);
        for script in [
            "document.querySelector('#other').contentWindow[0].document.querySelector('b').textContent",
            "return [...document.querySelector('#other').contentWindow[0].document.querySelector('b').textContent].join(' ')",
            "window[1][0].document.body.textContent",
        ] {
            let answer = self.read(script).await;
            // The browser stops a script at the other site's window, on the way to that frame.
            let stopped = answer.as_ref().is_ok_and(|a| a["stopped"].is_string() && a.get("text").is_none());
            self.expect(stopped, &format!("stopped at the other site's window: {script}"), &answer);
        }
    }

    async fn what_isnt_drawn_is_looked_at_too(&mut self) {
        let put = |html: &str| format!("document.body.append(...Document.parseHTMLUnsafe({html:?}).querySelectorAll('body > *, head > template'))");
        for (what, html, why) in NOT_DRAWN {
            self.open("/form").await;
            self.page(&put(html)).await;
            let answer = self.read("document.title").await;
            self.expect(answer.as_ref().is_err_and(|e| e.contains(why) && !e.contains("mAde-Up") && !e.contains("made-up")), &format!("not read: {what}"), &answer);
        }
        for (what, html) in NO_KEY {
            self.open("/form").await;
            self.page(&put(html)).await;
            let answer = self.read("document.title").await;
            self.expect(answer.as_ref().is_ok_and(|a| a["text"] == "form"), &format!("read: {what}"), &answer);
        }
        for (what, html) in IN_A_ROW {
            self.open("/form").await;
            self.page(&put(html)).await;
            tokio::time::sleep(Duration::from_millis(250)).await;
            for (how, script) in [("", "document.title"), (", nor in pieces", "const t = document.querySelector('b').textContent; return [...t].join(' ')")] {
                let answer = self.read(script).await;
                self.expect(answer.as_ref().is_err_and(|e| e.contains("once") && !e.contains("mAde-Up")), &format!("not read: a key in a row named like a secret, {what}{how}"), &answer);
            }
        }
        self.open("/revealtext").await;
        for when in ["before the press", "while it is drawn", "when it was hidden again"] {
            let answer = self.read("r.click(); const t = document.querySelector('#k').textContent; r.click(); return t").await;
            self.expect(answer.as_ref().is_err_and(|e| e.contains("once") && !e.contains("mAde-Up")), &format!("a key as text behind a Reveal button isn't read by a script that presses it, {when}"), &answer);
            self.page("r.click()").await;
        }
        self.open("/reveal").await;
        let before = self.read("document.querySelector('#k').textContent").await;
        self.expect(before.as_ref().is_err_and(|e| e.contains("once")), "a key behind a Reveal button isn't read before the press", &before);
        self.page("r.click()").await;
        let after = self.read("document.querySelector('#k').textContent").await;
        self.expect(after.as_ref().is_err_and(|e| e.contains("once")), "and not after it", &after);
        self.page("r.click()").await;
        let again = self.read("document.querySelector('#k').textContent").await;
        self.expect(again.as_ref().is_err_and(|e| e.contains("once")), "nor when it was hidden again", &again);
    }

    /// The rule judges only the words that `read_guard.js` tells: that script's own first look must take all the rule takes.
    async fn the_page_script_tells_every_word_the_rule_takes(&mut self) {
        let words = made_up_words();
        self.open("/still").await;
        let guard = include_str!("../browser_api/scripts/read_guard.js");
        let put = json!(words.join("\n"));
        let told = self
            .page(&format!("{{ const pre = document.createElement('pre'); pre.textContent = {put}; document.body.append(pre); }} ({guard})('madeUp'); madeUplook.keys().words"))
            .await;
        let told: HashSet<&str> = told.as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        let missing: Vec<&String> = words.iter().filter(|w| !told.contains(w.as_str())).take(5).collect();
        self.expect(words.len() > 2000 && missing.is_empty(), "the page's script tells every word of thousands that could be a key", &(words.len(), missing));
    }

    /// The page's text as a snapshot gives it, with what is hidden.
    async fn snapshot(&self) -> String {
        let req = SnapshotReq { block_id: PANE.to_string(), scope: None, scope_match: None, max_text: Some(2000), include_hidden: true };
        let (_, answer) = act::snapshot_route(State(self.state.clone()), Json(req)).await;
        json!(answer.0).pointer("/data/snapshot").and_then(Value::as_str).unwrap_or("no snapshot").to_string()
    }

    async fn a_word_that_isnt_drawn_goes_by_the_wide_rule(&mut self, on: &str, cases: &[(&str, &str, &str)]) {
        const WORD: &str = "made_up_plain_silver_river";
        self.open("/form").await;
        self.page("window.were = document.body.children.length").await;
        for (what, not_drawn, drawn) in cases {
            for (html, is_drawn) in [(not_drawn, false), (drawn, true)] {
                let html = html.replace("WORD", WORD);
                let put = format!("while (document.body.children.length > were) document.body.lastElementChild.remove(); document.body.append(...Document.parseHTMLUnsafe({html:?}).querySelectorAll('body > *, head > template'))");
                self.page(&put).await;
                if html.contains("<iframe") {
                    tokio::time::sleep(Duration::from_millis(250)).await;
                }
                let answer = self.read("document.title").await;
                let snapshot = self.snapshot().await;
                if is_drawn {
                    self.expect(answer.as_ref().is_ok_and(|a| a["text"] == "form"), &format!("read, drawn: {what}{on}"), &answer);
                    // A word over several elements has a line for each.
                    self.expect(snapshot.contains(WORD) || snapshot.contains("_silver_river"), &format!("in a snapshot, drawn: {what}{on}"), &snapshot);
                } else {
                    self.expect(answer.as_ref().is_err_and(|e| e.contains("once") && !e.contains("made_up")), &format!("not read, not drawn: {what}{on}"), &answer);
                    let given = snapshot.contains("_silver_river") || snapshot == "no snapshot";
                    self.expect(!given, &format!("not in a snapshot, not drawn: {what}{on}"), &snapshot);
                }
            }
        }
    }

    /// A page has one to copy from, so what is in it is no code, drawn or not.
    async fn a_read_only_field_goes_by_the_wide_rule(&mut self) {
        for (what, html) in [("an input", "<input readonly value=made_up_plain_silver_river>"), ("a text area", "<textarea readonly>made_up_plain_silver_river</textarea>")] {
            self.open("/still").await;
            self.page(&format!("document.body.insertAdjacentHTML('beforeend', {html:?})")).await;
            let answer = self.read("document.title").await;
            self.expect(answer.as_ref().is_err_and(|e| e.contains("once") && !e.contains("made_up")), &format!("not read: a word in {what} that is read-only"), &answer);
            let snapshot = self.snapshot().await;
            self.expect(!snapshot.contains("made_up") && snapshot.contains("textbox"), &format!("not in a snapshot: a word in {what} that is read-only"), &snapshot);
            let boxes = page_state::secret_boxes(&mut self.cdp(), None).await.boxes;
            self.expect(boxes.len() == 1, &format!("not in a picture: a word in {what} that is read-only"), &boxes);
        }
    }

    /// In code and in a box with a Copy button. Whether a page may be looked at doesn't change with it: that has its own look.
    async fn a_picture_shows_no_word_that_a_snapshot_withholds(&mut self) {
        let frame = |host: &str| format!("<iframe src='{}'></iframe>", self.site.page("/plain").replace("127.0.0.1", host));
        let cases = [
            ("drawn", "<code>made_up_plain_silver_river</code>".to_string(), true),
            ("drawn beside a Copy button", "<div><b>made_up_plain_silver_river</b><button>Copy</button></div>".to_string(), true),
            ("in blocks beside a Copy button", "<div><p>made_up_plain</p><p>silver_river</p><button>Copy</button></div>".to_string(), true),
            ("in a frame of this site", frame("127.0.0.1"), true),
            ("cut off in part", "<div style='width:90px;overflow:hidden;white-space:nowrap'><code>made_up_plain_silver_river</code></div>".to_string(), false),
            ("with a filter", "<p style='filter:blur(1px)'><code>made_up_plain_silver_river</code></p>".to_string(), false),
            ("with a filter beside a Copy button", "<div><b style='filter:blur(1px)'>made_up_plain_silver_river</b> <button>Copy</button></div>".to_string(), false),
            ("in a frame of another site", frame("localhost"), false),
        ];
        for (what, html, shown) in cases {
            self.open("/still").await;
            self.page(&format!("document.body.insertAdjacentHTML('beforeend', {html:?})")).await;
            if html.contains("<iframe") {
                tokio::time::sleep(Duration::from_millis(400)).await;
            }
            let snapshot = self.snapshot().await;
            let given = ["made_up_plain", "silver_river"].iter().any(|w| snapshot.contains(w));
            self.expect(given == shown && snapshot != "no snapshot", &format!("{} a snapshot: a word {what}", if shown { "in" } else { "not in" }), &snapshot);
            let picture = page_state::secret_boxes(&mut self.cdp(), None).await;
            self.expect(picture.complete && picture.boxes.is_empty() == shown, &format!("{} a picture: a word {what}", if shown { "in" } else { "not in" }), &picture.boxes);
            if !shown {
                let watched = self.watch(1.0).await;
                self.expect(watched.is_ok() && picture.vault_values == 0, &format!("and the page can be watched: a word {what}"), &watched);
            }
        }
    }

    /// The browser names a heading, a link, a button and a labelled field from what is in them.
    async fn a_word_that_is_withheld_is_in_no_name_around_it(&mut self) {
        const KEY: &str = "mAde-Up_0nce-4f8Zq2Lr7Vx";
        const PLAIN: &str = "made_up_plain_silver_river";
        let split = "<i>mAde-Up_0n</i><i>ce-4f8Zq2</i><i>Lr7Vx</i>";
        let words = [("a key", KEY, KEY, false), ("a key in pieces", split, KEY, false), ("a word with a filter", "<i style='filter:blur(1px)'>made_up_plain_silver_river</i>", PLAIN, false), ("a drawn word", PLAIN, PLAIN, true)];
        let places = [("heading", "<h2>Run <code>WORD</code></h2>"), ("link", "<a href=#x>Run <code>WORD</code></a>"), ("button", "<button>Run <code>WORD</code></button>"), ("checkbox", "<label><input type=checkbox>Run <code>WORD</code></label>")];
        for (what, html, word, shown) in words {
            for (role, place) in places {
                self.open("/still").await;
                self.page(&format!("document.body.insertAdjacentHTML('beforeend', {:?})", place.replace("WORD", html))).await;
                let snapshot = self.snapshot().await;
                let pieces = [&word[..8], &word[12..20]];
                let given = pieces.iter().any(|p| snapshot.contains(p));
                self.expect(given == shown && snapshot.contains(&format!("{role} \"Run ")), &format!("{} in the name of a {role} around it: {what}", if shown { "given" } else { "not given" }), &snapshot);
                let ask = FindReq { block_id: PANE.to_string(), query: ElementQuery { role: Some(role.to_string()), name: word[..8].to_string(), ..Default::default() } };
                let (_, found) = act::find_route(State(self.state.clone()), Json(ask)).await;
                let found = json!(found.0);
                self.expect(found["ok"] == true && (found.pointer("/data/total").and_then(Value::as_u64) == Some(u64::from(shown))), &format!("and {} by a piece of it: a {role} around {what}", if shown { "found" } else { "not found" }), &found);
            }
        }
        self.open("/still").await;
        self.page(&format!("document.body.insertAdjacentHTML('beforeend', `<h2>Run <input readonly value={KEY}></h2>`)")).await;
        let snapshot = self.snapshot().await;
        self.expect(!snapshot.contains("mAde-Up") && snapshot.contains("heading \"Run"), "not given in the name of a heading around it: the value of a read-only field", &snapshot);
        for name in [format!("Copy:{KEY}"), format!("Copy:{PLAIN}"), format!("Copy {KEY}")] {
            self.open("/still").await;
            self.page(&format!("document.body.insertAdjacentHTML('beforeend', `<div><b>{KEY}</b> <button aria-label='{name}'>c</button></div>`)")).await;
            let snapshot = self.snapshot().await;
            self.expect(!snapshot.contains("mAde-Up") && snapshot.contains("text \"[secret"), &format!("a key beside a Copy button isn't given, the button named {name}"), &snapshot);
        }
    }

    /// Make the pages twice as large, or as they were.
    async fn zoom(&self, twice: bool) {
        // A level is a power of 1.2.
        let level = if twice { 2f64.ln() / 1.2f64.ln() } else { 0.0 };
        if let Some(host) = self.state.live_browser_pane_label(PANE).and_then(|label| self.state.get_browser(&label)?.host()) {
            host.set_zoom_level(level);
        }
        let until = Instant::now() + Duration::from_secs(5);
        while (self.page("devicePixelRatio").await == json!(1)) == twice && Instant::now() < until {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// There, as on a sharp screen, the browser tells where a box is in the screen's points, and how far it scrolls in the page's.
    async fn a_page_made_larger_changes_nothing(&mut self) {
        self.open("/form").await;
        self.zoom(true).await;
        let points = self.page("[devicePixelRatio, innerWidth]").await;
        self.expect(points.pointer("/0").and_then(Value::as_f64).is_some_and(|p| (p - 2.0).abs() < 0.01), "the page is twice as large", &points);
        let cases: Vec<_> = DRAWN_OR_NOT.iter().copied().filter(|(what, ..)| ["scroll", "drawer", "beyond"].iter().any(|w| what.contains(w))).collect();
        self.a_word_that_isnt_drawn_goes_by_the_wide_rule(", on a page made larger", &cases).await;
        self.a_fixed_box_is_drawn_where_the_screen_is(", on a page made larger").await;
        self.zoom(false).await;
    }

    async fn a_fixed_box_is_drawn_where_the_screen_is(&mut self, on: &str) {
        for (at, is_drawn) in [("top:20px", true), ("top:calc(100vh + 60px)", false)] {
            self.open("/still").await;
            let html = format!("<div style='height:4000px'></div><div style='position:fixed;left:0;{at}'><code>made_up_plain_silver_river</code></div>");
            self.page(&format!("document.body.insertAdjacentHTML('beforeend', {html:?}); scrollTo(0, 500); new Promise((done) => requestAnimationFrame(() => setTimeout(done, 50)))")).await;
            let scrolled = self.page("scrollY").await;
            let answer = self.read("document.title").await;
            let snapshot = self.snapshot().await;
            let given = snapshot.contains("_silver_river");
            self.expect(scrolled == 500 && answer.is_ok() == is_drawn && given == is_drawn && snapshot != "no snapshot", &format!("a fixed box on a page that was scrolled, {at}{on}: {}", if is_drawn { "drawn" } else { "not drawn" }), &(answer, snapshot));
        }
    }

    /// Such a frame can't tell whether the page around it shows it.
    async fn a_word_in_a_frame_of_another_site_goes_by_the_wide_rule(&mut self) {
        for (what, style) in [("hidden", "display:none"), ("see-through", "opacity:0"), ("beside the page", "position:absolute;left:-9999px"), ("shown", "")] {
            self.open("/still").await;
            let src = self.site.page("/plain").replace("127.0.0.1", "localhost");
            self.page(&format!("new Promise((done) => {{ const f = document.createElement('iframe'); f.style = '{style}'; f.src = '{src}'; f.onload = done; document.body.append(f); }})")).await;
            let snapshot = self.snapshot().await;
            self.expect(!snapshot.contains("made_up") && snapshot != "no snapshot", &format!("not in a snapshot: a word in another site's frame, {what}"), &snapshot);
            if what == "shown" {
                self.expect(snapshot.contains("cross-origin") && snapshot.contains("[secret"), "and a snapshot has that frame", &snapshot);
            }
        }
    }

    async fn a_key_put_there_meanwhile_gives_nothing_away(&mut self) {
        let mut leaked = None;
        for (n, html) in (1..=8).flat_map(|n| [(n, "<code id=k hidden>mAde-Up_0nce-4f8Zq2Lr7Vx</code>"), (n, "<div>Your key <b id=k>mAde-Up_0nce-4f8Zq2Lr7Vx</b></div>")]) {
            self.open("/form").await;
            // At a time that is likely between the look before the script and the script.
            self.page(&format!("setTimeout(() => document.body.insertAdjacentHTML('beforeend', '{html}'), {}); 1", n * 4)).await;
            for _ in 0..4 {
                let answer = self.read("document.querySelector('#k')?.textContent ?? '-'").await;
                if answer.as_ref().is_ok_and(|a| a["text"] != "-") {
                    leaked = Some((n, answer));
                }
            }
        }
        self.expect(leaked.is_none(), "a key that the page puts there meanwhile, undrawn or in a row named like a secret, isn't read", &leaked);
    }

    async fn a_check_that_takes_too_long_gives_nothing(&mut self) {
        let long = Duration::from_secs(20);
        let short = Duration::from_millis(1);
        for (what, limits) in [("a look at the page", Limits { look: short, whole: long }), ("the whole read", Limits { look: long, whole: short })] {
            self.open("/form").await;
            let req = ReadReq { block_id: PANE.to_string(), script: "document.title".to_string() };
            let answer = read_script::run_within(&self.state, &req, limits).await;
            self.expect(answer.as_ref().is_err_and(|e| e.contains("check of the page took too long") && !e.contains("form")), &format!("nothing is given when {what} runs out of its time"), &answer);
        }
        let after = self.read("document.title").await;
        self.expect(after.as_ref().is_ok_and(|a| a["text"] == "form"), "and the next read is an ordinary one", &after);
    }

    async fn a_box_with_many_buttons_is_read(&mut self) {
        self.open("/still").await;
        let count = self.page("document.body.insertAdjacentHTML('beforeend', '<div>' + '<i data-made-up=1>made-up</i><button>Show</button>'.repeat(4000) + '</div>'); document.querySelectorAll('button').length").await;
        let began = Instant::now();
        let answer = self.read("document.querySelectorAll('button').length").await;
        self.expect(count == 4000 && answer.as_ref().is_ok_and(|a| a["text"] == "4000"), "a box with 4000 Show buttons is read", &(answer, began.elapsed()));
        eprintln!("        in {} ms", began.elapsed().as_millis());
    }

    async fn a_large_page_is_read(&mut self) {
        self.open("/still").await;
        let rows = "Array.from({ length: 2500 }, (_, i) => `<div><p>Some text <i>${i}</i></p><a href=#>More</a>${i % 2 ? '<b>b</b>' : '<code>a = 1</code>'}${i % 10 ? '' : '<button>Copy</button><button>Show</button>'}</div>`).join('')";
        let count = self.page(&format!("document.body.insertAdjacentHTML('beforeend', {rows}); document.querySelectorAll('*').length")).await;
        let began = Instant::now();
        let answer = self.read("document.querySelectorAll('*').length").await;
        let took = began.elapsed();
        self.expect(answer.as_ref().is_ok_and(|a| a["text"] == count.to_string()) && took < Duration::from_secs(20), &format!("a page of {count} elements is read"), &(answer, took));
        eprintln!("        in {} ms", took.as_millis());
        self.page("document.body.insertAdjacentHTML('beforeend', '<div>Your key <b>mAde-Up_0nce-4f8Zq2Lr7Vx</b></div>')").await;
        let answer = self.read("document.title").await;
        self.expect(answer.as_ref().is_err_and(|e| e.contains("once")), "and not with a key at its end, far past what a snapshot shows", &answer);
    }

    async fn a_script_that_never_ends_is_ended(&mut self) {
        self.open("/shop").await;
        let began = Instant::now();
        let answer = self.read("while (true);").await;
        let took = began.elapsed();
        let ended = |a: &Result<Value, String>| a.as_ref().is_ok_and(|a| a["stopped"].as_str().is_some_and(|e| e.contains("didn't end")));
        self.expect(ended(&answer) && took < Duration::from_secs(6), "an endless script is ended", &(answer, took));
        let began = Instant::now();
        let answer = self.read("Object.create(null, { a: { enumerable: true, get: () => { const t = Date.now(); while (Date.now() - t < 8000); } } })").await;
        let took = began.elapsed();
        self.expect(ended(&answer) && took < Duration::from_secs(6), "and one that is endless when its answer is made into text", &(answer, took));
        let silent = self.read("const a = 1; a").await;
        self.expect(silent.as_ref().is_ok_and(|a| a["stopped"].as_str().is_some_and(|e| e.contains("return"))), "a script without an answer is told to return one", &silent);
        let wrong = self.read("1 +").await;
        self.expect(wrong.as_ref().is_ok_and(|a| a["exception"].as_str().is_some_and(|e| e.contains("SyntaxError"))), "a script that can't be read is told so", &wrong);
        let title = self.page("document.title").await;
        self.expect(title == "Made-up shop", "the page goes on after it", &title);
    }

    async fn a_field_no_script_can_reach_stops_a_look(&mut self) {
        for (path, what) in [("/hidden", "the page"), ("/hiddensame", "a frame of its site"), ("/hiddenother", "a frame of another site")] {
            self.open(path).await;
            for (how, answer) in [("read", self.read("document.title").await), ("watch", self.watch(1.0).await)] {
                self.expect(answer.as_ref().is_err_and(|e| e.contains("couldn't check all of the page")), &format!("no {how} with a field in {what} that no script can reach"), &answer);
            }
        }
    }

    async fn two_looks_at_once_both_check_the_page(&mut self) {
        self.open("/shop").await;
        let mut unchecked = Vec::new();
        for after in 0..40 {
            let (mut one, mut other) = (self.cdp(), self.cdp());
            let second = async {
                tokio::time::sleep(Duration::from_micros(after * 250)).await;
                page_state::secret_boxes(&mut other, None).await
            };
            let (a, b) = tokio::join!(page_state::secret_boxes(&mut one, None), second);
            if !(a.complete && a.read_all && b.complete && b.read_all) {
                unchecked.push(after);
            }
        }
        self.expect(unchecked.is_empty(), "two looks at one page at once both count it as checked", &unchecked);
    }

    /// Every message of the browser goes through the app's own main thread, so a page that changes all the time must not send
    /// each change there once it was looked at.
    async fn a_page_that_changes_all_the_time_doesnt_send_its_changes(&mut self) {
        const CHANGED: [&str; 4] = ["DOM.childNodeInserted", "DOM.childNodeRemoved", "DOM.childNodeCountUpdated", "DOM.attributeModified"];
        self.open("/shop").await;
        let browser = self.cdp().browser_id().expect("the pane's browser");
        let mut events = CHANGED.map(|method| subscribe(browser, method));
        let mut sent = move || events.iter_mut().map(|e| std::iter::from_fn(|| e.rx.try_recv().ok()).count()).sum::<usize>();
        let read = self.read("document.title").await;
        self.start("rebuild").await;
        let after_a_read = sent();
        self.expect(read.is_ok() && after_a_read == 0, "a page that was read doesn't send its changes", &(read, after_a_read));
        let seen = self.watch(1.0).await;
        self.page("clearInterval(timer)").await;
        let in_a_watch = sent();
        self.expect(seen.is_ok() && in_a_watch == 0, "nor does one that is watched", &(seen, in_a_watch));
    }

    async fn a_watch_names_the_line(&mut self) {
        self.open("/shop").await;
        let names = "JSON.stringify([Object.getOwnPropertyNames(window).length, String(Object.getOwnPropertyDescriptor(Element.prototype, 'scrollTop').set)])";
        let before = self.page(names).await;
        self.start("keepAtEnd").await;
        let seen = self.watch(1.5).await;
        self.page("clearInterval(timer)").await;
        let list = seen.as_ref().ok().and_then(|s| s.pointer("/scrolls/list/0").cloned()).unwrap_or_default();
        self.expect(list["name"] == "#list" && list["min"] == 1000.0 && list["max"] == 1012.0 && list["n"].as_u64() > Some(10), "a watch tells what scrolled, and between which values", &seen);
        let call = seen.as_ref().ok().and_then(|s| s.pointer("/calls/list/0").cloned()).unwrap_or_default();
        let at = format!("{}:5:18", self.site.page("/shop.js"));
        self.expect(call["how"] == "scrollTop" && call["name"] == "#list" && call["function"] == "keepAtEnd" && call["at"] == at, "and the function and line that did it, without the address's query", &call);
        self.expect(seen.as_ref().is_ok_and(|s| s["frames"].as_u64() > Some(5) && !s.to_string().contains(STORED)), "it counts the frames, and holds no text of the page", &seen.map(|s| s["frames"].clone()));

        self.start("mover").await;
        let seen = self.watch(1.5).await;
        self.page("clearInterval(timer)").await;
        let mut how: Vec<String> = seen.as_ref().ok().and_then(|s| s.pointer("/calls/list")?.as_array().cloned()).into_iter().flatten().map(|c| c["how"].as_str().unwrap_or("").to_string()).collect();
        how.sort();
        self.expect(how == ["focus", "scrollBy", "scrollIntoView", "scrollTo"], "every way to scroll, and focus, is told", &how);

        self.start("growFooter").await;
        let seen = self.watch(1.0).await;
        self.page("clearInterval(timer)").await;
        let sizes = seen.as_ref().ok().and_then(|s| s.pointer("/sizes/list").cloned()).unwrap_or_default();
        self.expect(sizes[0]["name"] == "#foot" && sizes[0]["min"] == 20.0 && sizes[0]["max"] == 44.0, "a box that changes size is told", &sizes);

        self.start("rebuild").await;
        let seen = self.watch(2.0).await;
        self.page("clearInterval(timer)").await;
        let sizes = seen.as_ref().ok().and_then(|s| s.pointer("/sizes/list").cloned()).unwrap_or_default();
        let told = sizes.as_array().is_some_and(|l| l.iter().any(|x| x["name"] == "#late" && x["min"] == 20.0 && x["max"] == 44.0));
        self.expect(told && seen.as_ref().is_ok_and(|s| s["many"] == false), "a box added late is told on a page that keeps making its list anew", &seen);
        self.page("delete window.timer").await;
        let after = self.page(names).await;
        self.expect(before == after, "a watch leaves nothing in the page", &(before, after));
    }

    async fn a_page_with_a_strict_policy_is_looked_at_too(&mut self) {
        self.open("/strict").await;
        let count = self.read("document.querySelectorAll('#list p').length").await;
        self.expect(count.as_ref().is_ok_and(|a| a["text"] == "60"), "a page with a strict policy can be read", &count);
        for script in ["document.cookie", "localStorage.token", "document.querySelector('#title').remove()"] {
            let answer = self.read(script).await;
            self.expect(answer.as_ref().is_ok_and(|a| a["exception"].is_string() || a["stopped"].is_string()), &format!("refused there as anywhere: {script}"), &answer);
        }
        self.start("keepAtEnd").await;
        let seen = self.watch(1.0).await;
        self.page("clearInterval(timer)").await;
        let call = seen.as_ref().ok().and_then(|s| s.pointer("/calls/list/0").cloned()).unwrap_or_default();
        self.expect(call["function"] == "keepAtEnd" && call["at"] == format!("{}:5:18", self.site.page("/shop.js")), "and a watch names the line there", &seen);
    }

    async fn a_watch_of_a_still_page_and_one_that_is_left(&mut self) {
        self.open("/still").await;
        let seen = self.watch(1.0).await;
        let quiet = seen.as_ref().is_ok_and(|s| ["scrolls", "sizes", "moves", "focus"].iter().all(|k| s[k]["list"] == json!([])) && s["calls"] == json!({ "traced": true, "list": [], "stopped_at": null }));
        self.expect(quiet, "a still page has nothing to tell", &seen);
        self.page("setTimeout(() => { debugger; location.href = '/part' }, 300)").await;
        let began = Instant::now();
        let left = self.watch(8.0).await;
        self.expect(left.as_ref().is_err_and(|e| e.contains("was left")) && began.elapsed() < Duration::from_secs(5), "a page that is left ends the watch", &(left, began.elapsed()));
    }

    async fn a_dropped_watch_leaves_nothing(&mut self) {
        self.open("/shop").await;
        let names = "Object.getOwnPropertyNames(window).length";
        let before = self.page(names).await;
        let dropped = tokio::time::timeout(Duration::from_millis(1500), self.watch(9.0)).await;
        self.expect(dropped.is_err(), "the watch was dropped while it ran", &dropped);
        tokio::time::sleep(Duration::from_millis(500)).await;
        let after = self.page(names).await;
        self.expect(before == after, "a dropped watch leaves nothing in the page", &(before, after));
        let next = self.read("document.title").await;
        self.expect(next.is_ok(), "and the pane can be looked at again", &next);
    }

    async fn agentmuxs_own_ports_are_refused(&mut self) {
        self.open("/still").await;
        *self.state.ipc_port.lock() = self.site.port;
        let (read, watched) = (self.read("document.title").await, self.watch(1.0).await);
        *self.state.ipc_port.lock() = 0;
        let own = |a: &Result<Value, String>| a.as_ref().is_err_and(|e| e.contains("AgentMux's own"));
        self.expect(own(&read) && own(&watched), "a page on one of AgentMux's own ports is refused", &(read, watched));
    }
}
