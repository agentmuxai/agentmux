// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What the service answers to one request. The pipe layer finds out who is asking and passes the verdict of the
//! caller rules in; nothing here looks at a process. Anything that fails answers with the name of what failed and
//! leaves the stored key exactly as it was.

use crate::store::{valid_user, Store};
use crate::wrap::Wrap;
use agentmux_common::keysvc::blob::Blob;
use agentmux_common::keysvc::policy::Verdict;
use agentmux_common::keysvc::protocol::{valid_account, Request, Response};
use agentmux_common::keysvc::version::Version;

pub struct Handler<W, S> {
    wrap: W,
    store: S,
    version: Version,
    floor: Version,
}

impl<W: Wrap, S: Store> Handler<W, S> {
    pub fn new(wrap: W, store: S, version: Version, floor: Version) -> Self {
        Handler {
            wrap,
            store,
            version,
            floor,
        }
    }

    /// The answer to `request` from the caller of `user` (the account's SID text) whom the rules judged as `verdict`.
    pub fn handle(&self, user: &str, verdict: Verdict, request: &Request) -> Response {
        if !valid_user(user) {
            return error("not an account");
        }
        if let Request::Status {} = request {
            return self.status(user);
        }
        if let Verdict::Refuse(rule) = verdict {
            return Response::Refused {
                rule: rule.name().into(),
            };
        }
        match request {
            Request::Status {} => self.status(user),
            Request::Get { account } => self.with_account(account, || self.get(user)),
            Request::Put { account, value } => self.with_account(account, || self.put(user, value)),
            Request::Delete { account } => self.with_account(account, || self.delete(user)),
            Request::Update { .. } => error("updating the service is not available yet"),
            Request::Register { .. } => error("registering a server is not available yet"),
        }
    }

    fn with_account(&self, account: &str, then: impl FnOnce() -> Response) -> Response {
        if valid_account(account) {
            then()
        } else {
            error("not a key this service keeps")
        }
    }

    fn status(&self, user: &str) -> Response {
        let kept = match self.store.read(user).map(|b| b.map(|b| Blob::decode(&b))) {
            Ok(Some(Ok(blob))) => Some(blob.layers.has_tpm()),
            Ok(None) => None,
            _ => return error("the key file could not be read"),
        };
        Response::Status {
            version: self.version.to_string(),
            floor: self.floor.to_string(),
            kept: kept.is_some(),
            tpm: kept == Some(true),
        }
    }

    fn get(&self, user: &str) -> Response {
        let bytes = match self.store.read(user) {
            Ok(Some(b)) => b,
            Ok(None) => return error("no key is kept"),
            Err(e) => return error(&e),
        };
        let Ok(blob) = Blob::decode(&bytes) else {
            return error("the key file is not valid");
        };
        match self.wrap.unwrap(user, &blob.payload).map(String::from_utf8) {
            Ok(Ok(value)) => Response::Value { value },
            _ => error("the key could not be opened"),
        }
    }

    fn put(&self, user: &str, value: &str) -> Response {
        let blob = |wrapped| Blob {
            layers: self.wrap.layers(),
            payload: wrapped,
        };
        let written = self
            .wrap
            .wrap(user, value.as_bytes())
            .and_then(|w| blob(w).encode().map_err(|e| e.to_string()))
            .and_then(|bytes| self.store.write(user, &bytes));
        match written {
            Ok(()) => Response::Done,
            Err(e) => error(&e),
        }
    }

    fn delete(&self, user: &str) -> Response {
        match self.store.delete(user) {
            Ok(_) => Response::Done,
            Err(e) => error(&e),
        }
    }
}

fn error(message: &str) -> Response {
    Response::Error {
        message: message.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::FileStore;
    use crate::wrap::Reversible;
    use agentmux_common::keysvc::policy::Rule;
    use agentmux_common::keysvc::protocol::ACCOUNT;

    const USER: &str = "S-1-5-21-1-2-3-1001";
    const OTHER: &str = "S-1-5-21-1-2-3-1002";

    fn handler(dir: &std::path::Path) -> Handler<Reversible, FileStore> {
        Handler::new(
            Reversible,
            FileStore::new(dir.to_path_buf()),
            Version([0, 60, 83, 0]),
            Version([0, 60, 0, 0]),
        )
    }

    fn get() -> Request {
        Request::Get {
            account: ACCOUNT.into(),
        }
    }

    fn put(value: &str) -> Request {
        Request::Put {
            account: ACCOUNT.into(),
            value: value.into(),
        }
    }

    #[test]
    fn a_key_put_by_the_server_comes_back_and_only_for_that_user() {
        let dir = tempfile::tempdir().unwrap();
        let h = handler(dir.path());
        assert_eq!(
            h.handle(USER, Verdict::Allow, &put("secret")),
            Response::Done
        );
        assert_eq!(
            h.handle(USER, Verdict::Allow, &get()),
            Response::Value {
                value: "secret".into()
            }
        );
        assert!(matches!(
            h.handle(OTHER, Verdict::Allow, &get()),
            Response::Error { .. }
        ));
    }

    #[test]
    fn a_refused_caller_gets_the_rule_and_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let h = handler(dir.path());
        h.handle(USER, Verdict::Allow, &put("secret"));
        let no = Verdict::Refuse(Rule::Signature);
        for request in [
            get(),
            put("other"),
            Request::Delete {
                account: ACCOUNT.into(),
            },
        ] {
            assert_eq!(
                h.handle(USER, no, &request),
                Response::Refused {
                    rule: Rule::Signature.name().into()
                }
            );
        }
        assert_eq!(
            h.handle(USER, Verdict::Allow, &get()),
            Response::Value {
                value: "secret".into()
            }
        );
    }

    #[test]
    fn status_says_whether_a_key_is_kept_and_never_what_it_is() {
        let dir = tempfile::tempdir().unwrap();
        let h = handler(dir.path());
        let status = |h: &Handler<Reversible, FileStore>| {
            h.handle(USER, Verdict::Refuse(Rule::Image), &Request::Status {})
        };
        let Response::Status {
            kept,
            version,
            floor,
            ..
        } = status(&h)
        else {
            panic!("not a status")
        };
        assert!(!kept);
        assert_eq!(
            (version.as_str(), floor.as_str()),
            ("0.60.83.0", "0.60.0.0")
        );
        h.handle(USER, Verdict::Allow, &put("secret"));
        assert!(matches!(
            status(&h),
            Response::Status {
                kept: true,
                tpm: false,
                ..
            }
        ));
    }

    #[test]
    fn a_delete_removes_the_key_and_a_get_after_it_finds_none() {
        let dir = tempfile::tempdir().unwrap();
        let h = handler(dir.path());
        h.handle(USER, Verdict::Allow, &put("secret"));
        assert_eq!(
            h.handle(
                USER,
                Verdict::Allow,
                &Request::Delete {
                    account: ACCOUNT.into()
                }
            ),
            Response::Done
        );
        assert!(matches!(
            h.handle(USER, Verdict::Allow, &get()),
            Response::Error { .. }
        ));
    }

    #[test]
    fn a_damaged_key_file_is_an_error_and_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let h = handler(dir.path());
        std::fs::write(dir.path().join(format!("{USER}.key")), b"garbage").unwrap();
        assert!(matches!(
            h.handle(USER, Verdict::Allow, &get()),
            Response::Error { .. }
        ));
        assert!(matches!(
            h.handle(USER, Verdict::Allow, &Request::Status {}),
            Response::Error { .. }
        ));
        assert_eq!(
            std::fs::read(dir.path().join(format!("{USER}.key"))).unwrap(),
            b"garbage"
        );
    }

    #[test]
    fn another_key_name_and_a_bad_user_are_turned_away() {
        let dir = tempfile::tempdir().unwrap();
        let h = handler(dir.path());
        let other = Request::Get {
            account: "something-else".into(),
        };
        assert!(matches!(
            h.handle(USER, Verdict::Allow, &other),
            Response::Error { .. }
        ));
        assert!(matches!(
            h.handle("..", Verdict::Allow, &get()),
            Response::Error { .. }
        ));
    }
}
