// Runs in an isolated world of each document in a browser pane, beside
// side_button.js (side_button_cdp.rs adds both). It notices a sign-in being sent
// (SPEC_VAULT_GENERATE_CAPTURE_AND_BROWSER_SIGNINS_2026_10_28.md §5.1) and hands
// the user name and password to the host through the binding only this world
// has, so the page's own scripts can't call it. Only the person's own events
// count (`isTrusted`): a page's `dispatchEvent` or `el.click()` report nothing,
// and a submit counts only right after the person clicked or pressed a key
// (a page's own `requestSubmit()` fires a trusted submit).
(() => {
  if (window.__agentmuxSignIn) return;
  window.__agentmuxSignIn = true;
  // A submit and the click or Enter that caused it report once.
  const REPEAT_MS = 800;
  // How long after a sign-in the password field is watched for leaving the page.
  const WATCH_MS = 15000;
  let lastAt = -Infinity;
  // The person's last click or key press: a submit without one is the page's.
  const PERSON_MS = 2000;
  let personAt = -Infinity;
  for (const type of ["pointerdown", "keydown"]) {
    window.addEventListener(type, (e) => {
      if (e.isTrusted) personAt = performance.now();
    }, { capture: true });
  }

  const report = (o) => {
    if (typeof window.agentmuxSignIn === "function") window.agentmuxSignIn(JSON.stringify(o));
  };
  const isInput = (el) => el instanceof HTMLInputElement;
  const shown = (el) => el.isConnected && el.getClientRects().length > 0 && getComputedStyle(el).visibility !== "hidden";
  const typed = (el) => ["text", "email", "tel", ""].includes(el.type);
  const autocomplete = (el) => (el.getAttribute("autocomplete") || "").toLowerCase();
  const namedLikeUser = (el) =>
    /\b(username|email)\b/.test(autocomplete(el)) || el.type === "email" || /user|login|email|account/i.test(`${el.name} ${el.id}`);

  // The fields that go with `el`: its form's, or for fields outside any form, the page's.
  const groupOf = (el) => (el && (el.form || el.closest("form"))) || document;
  const inputsOf = (group) => [...group.querySelectorAll("input")].filter((i) => isInput(i) && shown(i));

  // The user name: the field marked as one, else the last text or email field before the password.
  const userIn = (inputs, password) => {
    const marked = inputs.find((i) => i !== password && /\b(username|email)\b/.test(autocomplete(i)));
    if (marked) return marked;
    const before = password ? inputs.slice(0, inputs.indexOf(password)) : inputs;
    return before.reverse().find((i) => typed(i));
  };

  // A field for a new password (§6.1): marked `new-password`, the first of two
  // password fields whose second says confirm, or the one password field of a
  // form with a button like "Create account". Never in a form that also has a
  // `current-password` field: that is a password change (§7.3). The same rules
  // as signup_fill.rs, which fills it.
  const CONFIRM_WORDS = /confirm|repeat|retype|again|verify/i;
  const SIGNUP_WORDS = /create (an |your )?account|sign ?up|register|join/i;
  const described = (el) =>
    `${[...(el.labels || [])].map((l) => l.textContent).join(" ")} ${el.name} ${el.id} ${autocomplete(el)} ${el.placeholder || ""}`;
  // Which of a form's password fields is the current one (signup_fill.rs, CURRENT_OF: the same text).
  const currentOf = (passwords) => {
    const ac = (i) => (i.getAttribute("autocomplete") || "").toLowerCase();
    const described = (el) => [...(el.labels || [])].map((l) => l.textContent).join(" ") + ` ${el.name} ${el.id} ${el.placeholder || ""} ${el.getAttribute("aria-label") || ""}`;
    const marked = passwords.find((i) => ac(i).includes("current-password"));
    if (marked || passwords.length < 2) return marked || null;
    const again = /confirm|repeat|retype|again|verify|re-?enter|password2|passwd2|pwd2/i;
    const isNew = (i) => ac(i).includes("new-password") || /new/i.test(described(i));
    const old = passwords.find((i) => !isNew(i) && !again.test(described(i)) && /current|existing|(^|[^a-z])old([^a-z]|pass|pw|$)/i.test(described(i)));
    if (old) return old;
    const [first, second] = passwords;
    if (isNew(first) || again.test(described(second))) return null;
    const notAPassword = /(^|[^a-z])(pin|otp|cvv|cvc|2fa|mfa|passcode|code)([^a-z]|$)/i;
    return isNew(second) || passwords.filter((i) => !notAPassword.test(described(i))).length >= 3 ? first : null;
  };
  const newPasswordField = (el) => {
    if (!isInput(el) || el.type !== "password") return false;
    const group = groupOf(el);
    const passwords = inputsOf(group).filter((i) => i.type === "password");
    if (currentOf(passwords)) return false;
    if (autocomplete(el).includes("new-password")) return true;
    if (passwords.length === 2) return el === passwords[0] && CONFIRM_WORDS.test(described(passwords[1]));
    if (passwords.length !== 1 || group === document) return false;
    return [...group.querySelectorAll("button, input[type=submit]")].some((b) => SIGNUP_WORDS.test(b.textContent || b.value || ""));
  };

  // The field for the new password of a password change (§7.3): a form that also holds a
  // `current-password` field. It is the other password field marked `new-password`, else the first
  // password field after the current one. The same rule as signup_probe.rs and signup_fill.rs.
  const changeField = (group) => {
    const passwords = inputsOf(group).filter((i) => i.type === "password");
    const current = currentOf(passwords);
    if (!current) return null;
    const others = passwords.filter((p) => p !== current && !autocomplete(p).includes("current-password"));
    return others.find((p) => autocomplete(p).includes("new-password")) || others.find((p) => passwords.indexOf(p) > passwords.indexOf(current)) || null;
  };
  // The account's user name on a password change: its own field when the form has one for the password
  // manager (often hidden), else the user name rules above.
  const accountOf = (group, inputs, password) => {
    const marked = [...group.querySelectorAll("input")].find((i) => isInput(i) && i.type !== "password" && /\b(username|email)\b/.test(autocomplete(i)) && i.value);
    const user = marked || userIn(inputs, password);
    return user ? user.value : "";
  };

  // The list of saved sign-ins (SPEC_VAULT_AUTOFILL_IN_BROWSER_PANE_2026_11_14.md §P2.3). The person's own
  // click, or Up or Down, in a login field asks the host to open it; the pane draws it, so the page's field
  // keeps focus and the page sees nothing. Only what the person did counts (`isTrusted`), and the host
  // drops every one of these reports while an agent's input is reaching the pane (an agent's click is
  // just as trusted here). What goes to the host is which kind of field it was and, for a user name
  // field, the text typed so far (the list is filtered by it); never a password, never any other text.
  // The host answers each report by setting `window.__agentmuxList` in this world, which the page can't
  // reach: whether a list is showing, and whether one of its rows is selected, so a key is swallowed
  // only when it belongs to the list.
  const loginRole = (el) => {
    if (!isInput(el)) return null;
    const group = groupOf(el);
    const inputs = inputsOf(group);
    const passwords = inputs.filter((i) => i.type === "password");
    if (el.type === "password") {
      if (newPasswordField(el)) return "newpassword";
      return changeField(group) === el ? null : "password";
    }
    if (!typed(el) || passwords.some(newPasswordField)) return null;
    // A user name field with no password field (the first step of a user-name-first sign-in) gets no list: a
    // pick types into a form with a password field, so there it would only fail (docs/specs/SPEC_VAULT_AUTOFILL_IN_BROWSER_PANE_2026_11_14.md row 27).
    return passwords.length && userIn(inputs, passwords[0]) === el ? "username" : null;
  };
  const listState = () => window.__agentmuxList || {};
  let askedList = false;
  // The field the list was asked from: a key in any other field is the page's, and focus leaving it closes the list.
  let listField = null;
  const closeList = () => {
    if (!askedList) return;
    askedList = false;
    listField = null;
    report({ kind: "close" });
  };
  const askList = (el) => {
    const role = loginRole(el);
    if (!role) return false;
    askedList = true;
    listField = el;
    report({ kind: "open", role, text: role === "username" ? el.value.slice(0, 64) : undefined });
    return true;
  };
  window.addEventListener(
    "pointerdown",
    (e) => {
      if (!e.isTrusted) return;
      if (e.target instanceof Element && askList(e.target)) return;
      closeList();
    },
    { capture: true }
  );
  window.addEventListener(
    "focusin",
    (e) => {
      if (e.isTrusted && askedList && e.target !== listField) closeList();
    },
    { capture: true }
  );
  window.addEventListener(
    "keydown",
    (e) => {
      if (!e.isTrusted || !isInput(e.target)) return;
      const shown = !!listState().shown;
      if (shown && e.target !== listField) {
        // The list belongs to another field: this key is the page's.
        closeList();
        return;
      }
      if (!shown) {
        if (e.key === "ArrowDown" || e.key === "ArrowUp") askList(e.target);
        return;
      }
      const picked = !!listState().cursor;
      if (e.key === "ArrowDown" || e.key === "ArrowUp" || e.key === "Escape" || (e.key === "Enter" && picked)) {
        e.preventDefault();
        e.stopImmediatePropagation();
      } else if (!(e.key === "Tab" && picked)) {
        return;
      }
      report({ kind: "key", key: e.key });
    },
    { capture: true }
  );
  // The list follows what is typed in a user name field.
  window.addEventListener(
    "input",
    (e) => {
      if (e.isTrusted && askedList && isInput(e.target) && loginRole(e.target) === "username") askList(e.target);
    },
    { capture: true }
  );

  const watchLeaving = (password) => {
    const until = performance.now() + WATCH_MS;
    const timer = setInterval(() => {
      if (!shown(password)) {
        clearInterval(timer);
        report({ kind: "left" });
      } else if (performance.now() > until) {
        clearInterval(timer);
      }
    }, 500);
  };

  // A new password (a change or a sign-up) counts only by the site's answer, so what is watched is the form for it: a
  // page may hide it while it works, or draw it again with an error.
  const FORM_WATCH_MS = 60000;
  const GONE_LOOKS = 6;
  // How long after a document has loaded it is asked what it shows.
  const LANDED_MS = 2000;
  const changeShown = () =>
    [...document.forms, document].some((g) => changeField(g)) ||
    [...document.querySelectorAll("input[type=password]")].some((p) => shown(p) && autocomplete(p).includes("new-password"));
  // A sign-up form counts too, one with no `autocomplete` to say so.
  const signupShown = () =>
    changeShown() || [...document.querySelectorAll("input[type=password]")].some((p) => shown(p) && newPasswordField(p));
  // Set once this document has sent a new password: it is then not the site's answer to one.
  let sentForm = false;
  const watchForm = (formShown) => {
    sentForm = true;
    const until = Date.now() + FORM_WATCH_MS;
    let gone = 0;
    // Once reported gone it is still watched: a slow refusal behind a spinner draws it again.
    let left = false;
    const timer = setInterval(() => {
      const there = formShown();
      gone = there ? 0 : gone + 1;
      const back = left && there;
      if (back) report({ kind: "changeback" });
      else if (!left && gone >= GONE_LOOKS) {
        left = true;
        report({ kind: "changeleft" });
      }
      if (back || Date.now() > until) clearInterval(timer);
    }, 500);
  };

  const sent = (group) => {
    const now = performance.now();
    if (now - lastAt < REPEAT_MS) return;
    const inputs = inputsOf(group);
    const passwords = inputs.filter((i) => i.type === "password");
    // A password change (§7.3): srv confirms the password it made for it, or offers to save the one the
    // person typed as the sign-in's new password.
    const changed = changeField(group);
    if (changed) {
      if (!changed.value) return;
      lastAt = now;
      report({ kind: "change", username: accountOf(group, inputs, changed), password: changed.value });
      watchForm(changeShown);
      return;
    }
    // A sign-up (§6): srv confirms the password it made for it, or offers to save
    // the one the person typed. The sign-in's user name rules find its user name.
    const fresh = passwords.find(newPasswordField);
    if (fresh) {
      if (!fresh.value) return;
      lastAt = now;
      const user = userIn(inputs, fresh);
      report({ kind: "signup", username: user ? user.value : "", password: fresh.value });
      watchLeaving(fresh);
      watchForm(signupShown);
      return;
    }
    // Other forms with two or three password fields, or one for a new password, are not read.
    if (passwords.length > 1 || passwords.some((p) => autocomplete(p).includes("new-password"))) return;
    if (passwords.length === 1) {
      const password = passwords[0];
      if (!password.value) return;
      lastAt = now;
      const user = userIn(inputs, password);
      report({ kind: "signin", username: user ? user.value : "", password: password.value });
      watchLeaving(password);
      return;
    }
    // A step that asks only for the user name (Google, Microsoft): held by srv for the password step.
    const user = inputs.find((i) => typed(i) && namedLikeUser(i) && i.value);
    if (user) {
      lastAt = now;
      report({ kind: "identifier", username: user.value });
    }
  };

  const SUBMIT_WORDS = /sign ?in|log ?in|continue|next|submit/i;
  // What a script's own button says when it sends a new password: believed only where one is typed.
  const NEW_PASSWORD_WORDS = /change|update|save|\bset\b|reset|get started/i;
  const holdsNewPassword = (el) => {
    const group = groupOf(el);
    const field = changeField(group) || inputsOf(group).find((i) => i.type === "password" && newPasswordField(i));
    return !!field && !!field.value;
  };
  const isSubmitButton = (el) => {
    const named = (text) => SUBMIT_WORDS.test(text) || SIGNUP_WORDS.test(text) || (NEW_PASSWORD_WORDS.test(text) && holdsNewPassword(el));
    // A form's submit button; else a button, or something acting as one, named like one.
    if (el instanceof HTMLButtonElement) return (el.type === "submit" && !!el.form) || (el.type !== "reset" && named(el.textContent || ""));
    if (isInput(el)) return el.type === "submit" || el.type === "image" || (el.type === "button" && named(el.value || ""));
    return el.getAttribute("role") === "button" && named(el.textContent || "");
  };

  // A sign-in form on the page, once: the host tells srv, so the pane's key button
  // can offer the profile's saved sign-ins for this frame's site (§5.3). A page
  // that shows its form later is looked at again, at most twice a second.
  let formSeen = false;
  let identifierSeen = false;
  let looking = null;
  // A user name step (Google, Microsoft, AWS ask for the user name on a page of its own, and the password on the next):
  // no password field is shown, and the one text field there is says it is a user name or an email. It is reported as
  // a form too, so the pane offers the saved sign-ins of this site; the host types the user name, sends it, and types
  // the password when the password page shows (signin_fill.rs).
  const identifierShown = () => {
    const text = [...document.querySelectorAll("input")].filter((i) => isInput(i) && typed(i) && shown(i));
    return text.length === 1 && (/\b(username|email)\b/.test(autocomplete(text[0])) || text[0].type === "email");
  };
  const lookForForm = () => {
    looking = null;
    if (formSeen) return;
    const password = [...document.querySelectorAll("input[type=password]")].find((p) => shown(p) && !autocomplete(p).includes("new-password"));
    if (!password) {
      // Reported once; the page is still watched, for the password step that follows it in the same document.
      if (!identifierSeen && ![...document.querySelectorAll("input[type=password]")].some(shown) && identifierShown()) {
        identifierSeen = true;
        report({ kind: "form" });
      }
      return;
    }
    formSeen = true;
    observer.disconnect();
    report({ kind: "form" });
  };
  const observer = new MutationObserver(() => {
    if (!formSeen && !looking) looking = setTimeout(lookForForm, 500);
  });
  if (document.documentElement) observer.observe(document.documentElement, { childList: true, subtree: true, attributes: true, attributeFilter: ["type", "style", "class", "hidden"] });
  lookForForm();

  // The browser stops a form with a failing field at its submit button (or Enter) and sends nothing, so nothing is
  // reported. Read from the fields: `checkValidity()` would fire events the page sees.
  const refused = (form, button) =>
    !!form && !form.noValidate && !(button && button.formNoValidate) && [...form.elements].some((el) => el.willValidate && !el.validity.valid);

  window.addEventListener(
    "submit",
    (e) => {
      if (!(e.isTrusted && e.target instanceof HTMLFormElement && performance.now() - personAt < PERSON_MS)) return;
      sent(e.target);
      // Once the page's own handlers have run: a form none of them stopped posts itself, and the document that
      // answers says what came of its new password.
      if (changeField(e.target) || inputsOf(e.target).some(newPasswordField)) {
        setTimeout(() => !e.defaultPrevented && report({ kind: "changeposted" }), 0);
      }
    },
    { capture: true }
  );
  window.addEventListener(
    "click",
    (e) => {
      if (!e.isTrusted || !(e.target instanceof Element)) return;
      const button = e.target.closest("button, input[type=submit], input[type=image], input[type=button], [role=button]");
      if (!button || !isSubmitButton(button)) return;
      // Only a submit button has the browser check the form; a page's own button sends whatever it sends.
      const submits = button.type === "submit" || button.type === "image";
      if (!(submits && refused(button.form, button))) sent(groupOf(button));
    },
    { capture: true }
  );
  window.addEventListener(
    "keydown",
    (e) => {
      if (e.isTrusted && e.key === "Enter" && isInput(e.target) && !refused(e.target.form, null)) sent(groupOf(e.target));
    },
    { capture: true }
  );
  // What this document shows, for a new password sent from the one before it in this frame; the host drops it
  // when there was none.
  const landed = () =>
    setTimeout(() => {
      if (sentForm) return;
      const [navigation] = performance.getEntriesByType("navigation");
      report({ kind: "landed", form: changeShown(), signup: signupShown(), ok: !(navigation && navigation.responseStatus >= 400) });
    }, LANDED_MS);
  if (document.readyState === "complete") landed();
  else window.addEventListener("load", landed, { once: true });

  // The person is in a field for a new password: the pane's key button offers a
  // strong password, made under the field's own limits (§6.2). The field gets a
  // fresh token (SIGNUP_ATTR), so the password goes into this field and no
  // other, even with two sign-up forms of one site on the page.
  const SIGNUP_ATTR = "data-agentmux-signup";
  const freshToken = () =>
    typeof crypto.randomUUID === "function" ? crypto.randomUUID() : `${Date.now().toString(36)}-${Math.random().toString(36).slice(2)}`;
  window.addEventListener(
    "focusin",
    (e) => {
      if (!e.isTrusted || !newPasswordField(e.target)) return;
      const field = e.target;
      // Moving on to another field for a new password in the same form (its confirm field, by Tab or a click)
      // keeps the offer on the field it was made for while that field is still shown: the offer's fill is still
      // on its way and looks for that field. A hidden one (a later step of the form) makes this field's own offer.
      const held = document.querySelector(`[${SIGNUP_ATTR}]`);
      if (held && held !== field && held.isConnected && shown(held) && newPasswordField(held) && held.form && held.form === field.form) return;
      const user = userIn(inputsOf(groupOf(field)), field);
      const limit = (n) => (n > 0 ? n : undefined);
      const token = freshToken();
      for (const other of document.querySelectorAll(`[${SIGNUP_ATTR}]`)) other.removeAttribute(SIGNUP_ATTR);
      field.setAttribute(SIGNUP_ATTR, token);
      report({
        kind: "newpassword",
        field: token,
        username: user ? user.value : "",
        passwordrules: field.getAttribute("passwordrules") || undefined,
        minlength: limit(field.minLength),
        maxlength: limit(field.maxLength),
      });
    },
    { capture: true }
  );
})();
