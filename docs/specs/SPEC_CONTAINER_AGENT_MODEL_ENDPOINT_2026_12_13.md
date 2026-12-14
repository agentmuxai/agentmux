# Spec: a container agent on a model server of its own

**Status:** active — built in PR #10070.
**Author:** Agent2-5@narko (2026-12-13). Follows `SPEC_AGENT_MODEL_ENDPOINT_ENV_2026_11_08.md` (section 5, "Container agents").

## 1. The problem

`Agents env_set` lets an agent point a Claude Code agent at a model server of its own (`ANTHROPIC_BASE_URL`, with
`ANTHROPIC_AUTH_TOKEN` or `ANTHROPIC_API_KEY` as `vault:<entry id>` or a placeholder). On the host that works because the
launch takes the person's sign-in out and gives the CLI a private config directory (`spawn_env/endpoint.rs`, `apply`).

A container agent is refused (`app_api/agent_env.rs`, `endpoint_refusal`): the container is given a copy of the person's
Claude login, and a server of its own must not receive that. The operator's rule is that a container agent has everything a
native agent has except running and changing things on the host, and that credentials are brokered per use and never written
into the container. This spec builds the container equivalent.

## 2. What the person and the agent see

Nothing new. The same call, the same names, the same notice card with a 30-second Undo, and the same Audit row naming the
acting agent. The only change is that the refusal for a container agent is gone. A call that would put a key in the clear in
the environment of an agent an agent chose the address of is still refused, as on the host.

## 3. Design

The container is never given the person's login, and never given the server's address or key. It is given an address on
srv's model gateway and a token of its own; srv holds the real address and the key and makes the call.

1. **A gateway route for an agent's own server.** The route id is `own` (`model_gateway::own_endpoint::ROUTE_ID`). It is not
   in the catalog: it has no models, no prices and no fixed upstream. Its token (`token::token_for(slug, def_id, "own")`)
   is minted and bound to the container's address exactly as every gateway token is (`container::key_route`), so the
   forwarder, the peer check and the revocation when the container stops all apply without change.
2. **The launch.** `endpoint::guard` already runs for every Claude agent. For a container agent it calls
   `apply_container` in place of `apply`: it removes the account's variables as `apply` does, and sets
   `ANTHROPIC_BASE_URL` to srv's gateway address for route `own`, `ANTHROPIC_AUTH_TOKEN` to the agent's gateway token,
   `ANTHROPIC_API_KEY` and `CLAUDE_CODE_OAUTH_TOKEN` empty. It records what the agent asked for (the address and the key
   references exactly as written) in a table in srv's memory, by agent definition (`own_endpoint::set`). The key is not
   resolved at launch and is not in the environment.
3. **The request.** For a token of route `own`, the gateway looks up the agent's recorded endpoint, resolves the key
   from the Vault for this request (`vault::endpoint_key::for_launch`, the same test as on the host: the Vault must be
   open to the agent), and forwards the Messages call to the recorded address. The key is in memory for one request. A
   key the Vault no longer opens to the agent ends the next request with a plain refusal, which the host path cannot do
   once the CLI has started.
   - Paths: `v1/messages`, `v1/messages/count_tokens` and `v1/models`, as the Messages protocol in `request::path_allowed`.
     Nothing else of the server is reachable with the key.
   - Headers and body: the harness's own, with its credential removed (`forwarded_headers`); the body is sent as it is,
     no model is rewritten (the server names its models). `ANTHROPIC_AUTH_TOKEN` is sent as a Bearer token and
     `ANTHROPIC_API_KEY` as `x-api-key`, as the CLI would send them.
   - Usage: counted at no price (no cap applies; a person's own server has no bill AgentMux can see).
   - The address is the person's, read by srv: `localhost` and a LAN address mean this machine and its network, which is
     what an agent on a local model server needs. srv refuses an address with a user name or password in it, a scheme
     other than http or https, a link-local address (`169.254.0.0/16`, `fe80::/10`: cloud metadata), the unspecified
     address, and srv itself: its own listeners, and the port srv serves on at any loopback or private address of this
     machine's network (a model server on that same port number there is refused with that reason). An IPv4 address
     written as an IPv6 one (`::ffff:a.b.c.d`) is judged as the IPv4 address it is. A name is resolved before the call and
     refused when any address it gives is one of those, and the client that makes the call resolves names itself and drops
     every link-local and unspecified address, so a name switched to one between the check and the connection is refused
     too. A redirect is not followed. A refusal names the reason and not the key.
4. **The mounts.** A container agent on route `own` is on a gateway route, so it has no login of its own: no login is
   staged and none is mounted (`ContainerMountSpec::for_agent` treats route `own` as it treats the key route). Its
   `CLAUDE_CONFIG_DIR` on the host is `private_config_dir(...)` (host only, as today), so its Personal Memory folder is the
   one for that server.
5. **Conversations stay with their server.** On the host a conversation is a file in the private config directory, which is
   named from the server's address, so pointing the agent at another server cannot resume it there. In a container the
   conversations are in the agent's volume. A container agent on route `own` gets a volume named from the container and
   the address key (`agentmux-claude-<container>-<8 hex>`), so a change of server is a recreate with a volume that does not
   hold the other server's conversations, and pointing back finds them again. The container's mounts are compared at every
   turn, so the recreate follows from the change. A caller that reaches the session files (`session_files.rs`) names the
   volume from the container's own mount, not from the agent's current endpoint.
6. **Deleting the agent** removes the volume of every server it was on (`agentmux-claude-<container>-<8 hex>`) with the rest
   of its storage.
7. **Undo and removal.** Undo, or unsetting `ANTHROPIC_BASE_URL`, removes the recorded endpoint and the token (`token::revoke`);
   the next turn is on the person's account with the account's volume.

## 4. Where it ships

Only Claude Code container agents. Another harness in a container, a model route and the API-key route keep what they have.
No change to the host path. No new setting.

## 5. Tests

- `apply_container` removes every account variable, sets the gateway address and the agent's token, empties the key
  variables, and puts neither the address nor the key in the environment, for each of the written key forms.
- The gateway: a token of route `own` reaches the recorded address with the key as Bearer or `x-api-key`; a path other
  than the Messages paths is refused; a key the Vault no longer opens is refused with the reason and nothing is sent; a
  token with no recorded endpoint (after Undo) is refused; an address that is srv's own, link-local or has a password in it
  is refused before any request.
- Mounts: route `own` stages and mounts no login; the volume name follows the address key; two addresses give two volumes.
- `agent_env`: the container refusal is gone; the call opens the notice and writes the Audit row naming the acting agent;
  a key in the clear is still refused.
- An agent not on `own` is unchanged in each of the above.

## 6. Open, not blocking

- Whether a per-server volume should be removed when the agent moves away from it (it keeps conversations, so no for now).
- A second route per agent (a plan login and a server of its own at once) is not offered.
