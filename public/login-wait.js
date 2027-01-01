// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The page AgentMux Web opens at the click that starts a provider login, before the login's URL is
// known (frontend/web-host/web-api.ts). It waits on a same-origin BroadcastChannel named by the
// `c` query parameter, then goes to that http(s) URL with no opener, or closes when told to.
(function () {
    var id = new URLSearchParams(location.search).get("c");
    if (!id || typeof BroadcastChannel === "undefined") return;
    var channel = new BroadcastChannel("agentmux-login-window-" + id);
    // A login that never delivers its URL ends in a close message; this is for one that never got to say so.
    var giveUp = setTimeout(function () {
        window.close();
    }, 11 * 60 * 1000);
    channel.onmessage = function (e) {
        var d = e.data || {};
        if (d.type === "close") {
            window.close();
        } else if (d.type === "go" && typeof d.url === "string") {
            try {
                var u = new URL(d.url);
                if (u.protocol !== "https:" && u.protocol !== "http:") return;
                clearTimeout(giveUp);
                window.opener = null;
                location.replace(u.href);
            } catch (_) {
                // Not a URL.
            }
        }
    };
    channel.postMessage({ type: "ready" });
})();
