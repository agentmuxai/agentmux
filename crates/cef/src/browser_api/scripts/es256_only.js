// For one passkey registration step: the page's `navigator.credentials.create` asks for ES256 only, the one kind the
// Vault can keep, whichever kind the site lists first. A site that takes no ES256 is answered as by an authenticator
// that has none of its kinds: nothing is made. `keep` false gives the page its own `create` back. Covers this window
// and the frames of its process that it may look into; running it again changes nothing.
function (keep, root) {
    const MARK = Symbol.for("agentmux.es256-only");
    const apply = win => {
        try {
            const proto = win.CredentialsContainer && win.CredentialsContainer.prototype;
            if (proto) {
                let ours = proto[MARK];
                if (keep && !ours) {
                    const real = proto.create;
                    ours = { real, on: true };
                    ours.wrapped = function create(options) {
                        const publicKey = ours.on && options && options.publicKey;
                        const kinds = publicKey && publicKey.pubKeyCredParams;
                        if (kinds && kinds.length) {
                            const es256 = Array.from(kinds).filter(kind => kind && Number(kind.alg) === -7);
                            if (!es256.length) {
                                const why = "this authenticator makes ES256 passkeys only";
                                return win.Promise.reject(new win.DOMException(why, "NotSupportedError"));
                            }
                            const narrowed = Object.assign({}, publicKey, { pubKeyCredParams: es256 });
                            options = Object.assign({}, options, { publicKey: narrowed });
                        }
                        return real.call(this, options);
                    };
                    proto.create = ours.wrapped;
                    Object.defineProperty(proto, MARK, { value: ours, configurable: true });
                } else if (keep) {
                    ours.on = true;
                } else if (ours) {
                    ours.on = false;
                    if (proto.create === ours.wrapped) {
                        proto.create = ours.real;
                        delete proto[MARK];
                    }
                }
            }
            for (let i = 0; i < win.frames.length; i++) apply(win.frames[i]);
        } catch (e) {
            // A frame of another origin: its own session covers it when it has one.
        }
    };
    apply(root || window);
}
