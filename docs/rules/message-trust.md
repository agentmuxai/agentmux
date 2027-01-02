# Rules: how far a message between agents is trusted

**Status:** living

Who sent a message, how far that is shown, how careful the receiving agent must be, and when it stops for a person. How messages are signed is in the [Jekt specification](https://github.com/agentmuxai/jekt/tree/main/spec).

Each rule is one sentence. The code that enforces it carries the same sentence, and [`scripts/check-rules.mjs`](../../scripts/check-rules.mjs) fails when the two differ, or when the place or the evidence is gone. The evidence is a test, or a proof that a tool checks for every possible input within its bounds; it fails when the rule is broken. A test shows a rule for the cases it covers.

**Words.** A *check* is the test of a sender's signature or token. It can hold, fail, or not be made because there is nothing to check against. A *stop* means that AgentMux tells the receiving agent to wait for a person before it acts. Whether it waits is up to the agent. The *relay* is the path through AgentMux Cloud. A *lead* is the agent another agent reports to.

## Who sent it

### TRUST-1

A label that says one of your own agents is proven appears only when the check for the way the message came has held.

- **Why:** An agent decides by this label how far it follows a message.
- **Without it:** A stranger's message looks like one from your own agents.
- **Place:** `crates/srv-core/src/backend/reactive/sanitize.rs::jekt_trust`
- **Evidence:** `crates/srv-core/src/backend/reactive/trust_proofs.rs::trust_label_is_proven_only_when_a_check_held`, `crates/srv-core/src/backend/reactive/trust_label_tests.rs::a_failed_check_is_unverified_on_every_tier_and_an_unchecked_sender_is_not`

### TRUST-2

A sender nobody could check never gets a proven label.

- **Why:** "Not checked" says nothing about who sent a message.
- **Without it:** A bare claim to a name reads as proof.
- **Place:** `crates/srv-core/src/backend/reactive/sanitize.rs::jekt_trust`
- **Evidence:** `crates/srv-core/src/backend/reactive/trust_proofs.rs::trust_label_is_proven_only_when_a_check_held`, `crates/srv-core/src/backend/reactive/trust_label_tests.rs::a_failed_check_is_unverified_on_every_tier_and_an_unchecked_sender_is_not`

### TRUST-3

A request cannot set the result of its own sender check.

- **Why:** The computer that receives a message works out the result itself.
- **Without it:** Any sender could write "checked" into its own request.
- **Place:** `crates/srv-core/src/backend/reactive/types.rs::InjectionRequest`
- **Evidence:** `crates/srv-core/src/backend/reactive/newer_peer_tests.rs::a_verdict_written_into_the_request_by_its_sender_is_not_read`, `crates/srv-core/src/backend/reactive/tests.rs::injection_request_sig_verified_cannot_be_set_from_the_wire`

### TRUST-4

A message from another person's agent is never labelled as coming from one of your own.

- **Why:** Another person's agent may inform and ask, not instruct.
- **Without it:** Its words are taken for those of your own agent.
- **Place:** `crates/srv/src/server/lan_gate/jekt.rs::late`
- **Evidence:** `crates/srv/src/server/lan_gate/tests.rs::another_persons_agent_arrives_as_person_verified_named_with_its_handle_for_a_shared_agent_only`

### TRUST-5

On the local network, a message from an agent of a person you paired with is refused unless that agent signed it.

- **Why:** On a network, anyone can write any name.
- **Without it:** Somebody else could speak in the name of a person you paired with.
- **Place:** `crates/srv/src/server/lan_gate/jekt.rs::late`
- **Evidence:** `crates/srv/src/server/lan_gate/tests.rs::another_persons_agent_reaches_nothing_that_is_not_shared_and_must_have_signed`

### TRUST-6

The marker, the audit line and the stored record give a message the same trust label.

- **Why:** The agent reads the marker; a person who looks into it later reads the record.
- **Without it:** The record says something else than the agent saw.
- **Place:** `crates/srv-core/src/backend/reactive/sanitize.rs::delivery_how`
- **Evidence:** `crates/srv-core/src/backend/reactive/trust_label_tests.rs::the_marker_the_audit_line_and_the_record_agree`

### TRUST-7

A sender's name cannot add a field to the marker.

- **Why:** The name is text the sender chose.
- **Without it:** A name could bring its own trust label with it.
- **Place:** `crates/srv-core/src/backend/reactive/sanitize.rs::marker_field`
- **Evidence:** `crates/srv-core/src/backend/reactive/tests.rs::test_marker_sender_name_cannot_add_fields`

### TRUST-8

A signature made on this computer holds only for the text, sender and receiver it was made for.

- **Why:** A signature that fits more than one message can be copied.
- **Without it:** A true signature could be put under other words.
- **Place:** `crates/common/src/jekt_sign.rs::verify_jekt`
- **Evidence:** `crates/common/src/jekt_sign.rs::tampered_message_fails_verification`, `crates/common/src/jekt_sign.rs::signature_cannot_be_replayed_against_a_different_target`, `crates/common/src/jekt_sign.rs::signature_cannot_be_reattributed_to_a_different_claimed_sender`, `crates/common/src/jekt_sign.rs::channel_tampered_fields_fail_verification`

### TRUST-9

A relay signature holds only for the text, sender and receiver it was made for.

- **Why:** The message passes through computers in between.
- **Without it:** It could be changed on the way, and nobody would see it.
- **Place:** `crates/common/src/jekt_sign.rs::verify_wan_jekt`
- **Evidence:** `crates/common/src/jekt_sign.rs::tampering_with_any_wan_field_breaks_verification`

### TRUST-10

A local network signature holds only for the text and sender it was made for.

- **Why:** A signature says who wrote these words, not any words.
- **Without it:** Somebody could keep a signature and change the words.
- **Place:** `crates/common/src/jekt_sign.rs::verify_lan_jekt`
- **Evidence:** `crates/common/src/jekt_sign.rs::lan_tampered_message_fails_verification`, `crates/common/src/jekt_sign.rs::lan_tampered_claimed_sender_fails_verification`

### TRUST-11

A local network signature holds only for the receiver it was made for.

- **Why:** An agent signs for the one it writes to.
- **Without it:** A message meant for one agent could be handed to another.
- **Place:** `crates/common/src/jekt_sign.rs::verify_lan_jekt`
- **Evidence:** `crates/common/src/jekt_sign.rs::a_lan_message_made_for_another_receiver_fails_verification`, `crates/srv/src/server/tests/reactive/lan_v2_tests.rs::a_lan_signature_made_for_another_receiver_fails`

### TRUST-12

A signature made on this computer proves nothing once it is more than 300 seconds old.

- **Why:** On one computer a signature is used at once.
- **Without it:** Somebody who kept an old message could have it delivered as new.
- **Place:** `crates/srv/src/server/reactive.rs::verify_jekt_signature`
- **Evidence:** `crates/srv/src/server/tests/reactive/verify_jekt_signature_tests.rs::a_stale_timestamp_fails_verification_even_with_a_correct_signature`, `crates/srv/src/server/tests/reactive/verify_cross_channel_signature_tests.rs::a_valid_signature_outside_the_freshness_window_fails`

### TRUST-13

A relay signature more than 2,100 seconds old proves nothing.

- **Why:** The relay may keep a message for half an hour, so a late one is no sign of forgery: it counts as not checked, not as failed.
- **Without it:** An old message would stay proven for ever.
- **Place:** `crates/srv-core/src/muxbus/wan_verify.rs::from_failure`
- **Evidence:** `crates/srv-core/src/muxbus/wan_verify/tests.rs::a_stale_message_is_none_not_a_forgery`

### TRUST-14

A local network signature proves nothing once it is more than 600 seconds old.

- **Why:** As the limit on one computer, only longer.
- **Without it:** Somebody who kept an old message could have it delivered as new.
- **Place:** `crates/srv/src/server/reactive.rs::verify_lan_signature`
- **Evidence:** `crates/srv/src/server/tests/reactive/lan_v2_tests.rs::a_lan_signature_older_than_600_seconds_fails`

### TRUST-15

A signature proves its sender for one delivery only.

- **Why:** Within its time limit a copied signature is still a true one.
- **Without it:** Whoever copies a signed message could have it acted on twice.
- **Place:** `crates/srv/src/server/reactive/replay.rs::reserve`
- **Evidence:** `crates/srv/src/server/tests/reactive/replay_tests.rs::a_signed_message_counts_once_and_fails_the_second_time`, `crates/srv/src/server/tests/reactive/replay_tests.rs::a_message_delivered_before_a_restart_fails_after_it`, `crates/srv-core/src/muxbus/wan_verify/tests.rs::a_delivered_signature_replayed_is_an_active_failure`

### TRUST-16

On the local network, a message signed with another key than the pinned one fails, unless the pin's own install, or its successor, vouches for the new key.

- **Why:** A new key is either a new install or somebody else. Only the install that holds the name can tell them apart.
- **Without it:** Somebody could take over a name by offering a key of their own.
- **Place:** `crates/srv/src/server/reactive/lan_signer.rs::resolve_from`
- **Evidence:** `crates/srv/src/server/tests/reactive/lan_v2_tests.rs::a_key_that_differs_from_the_pin_is_never_upgraded`, `crates/srv/src/server/reactive/lan_continuity/tests.rs::a_jekt_from_a_vouched_new_key_verifies_and_one_from_an_impostor_does_not`, `crates/srv/src/server/reactive/lan_continuity/tests.rs::a_second_trusted_install_of_the_account_cannot_move_a_pin_another_install_vouched_for`

### TRUST-17

Over the relay, a message from an install that is neither this one nor the one the name is pinned to fails its check.

- **Why:** Within one account, too, a name belongs to one install.
- **Without it:** Another install could speak in that name.
- **Place:** `crates/srv-core/src/muxbus/wan_verify.rs::check_agent_instance_pin`
- **Evidence:** `crates/srv-core/src/muxbus/wan_verify/tests.rs::another_install_speaking_for_a_pinned_name_fails_and_is_remembered`

### TRUST-18

An agent's token never proves a message sent under another agent's name.

- **Why:** The token says which agent asks.
- **Without it:** An agent could use its own proof to speak as another one.
- **Place:** `crates/srv/src/server/actor.rs::jekt_sender_by_token`
- **Evidence:** `crates/srv/src/server/tests/reactive/verify_jekt_signature_tests.rs::any_other_name_or_tier_keeps_the_hmac_check`

### TRUST-19

A message sent under a name its agent no longer has fails its check.

- **Why:** After a rename, the old name still receives messages, but nobody speaks under it.
- **Without it:** A message in a name nobody holds would look like its former holder's.
- **Place:** `crates/srv-core/src/backend/reactive/former_slug.rs::refuse_former_slug_sender`
- **Evidence:** `crates/srv/src/server/tests/reactive/former_slug_tests.rs::a_message_signed_as_a_former_slug_is_refused`, `crates/srv-core/src/backend/reactive/former_slug_tests.rs::the_rule_refuses_a_former_slug_only`

## Which tier it gets

Where a rule says `always` or `never above`, it holds whatever the message declares or says.

### TRUST-20

A message whose host check failed is sensitive.

- **Why:** A check that failed is a warning, and something else than no check.
- **Without it:** A message with a false sender would arrive as ordinary work.
- **Place:** `crates/srv-core/src/backend/reactive/deliver_steps.rs::decide_tier`
- **Evidence:** `crates/srv-core/src/backend/reactive/tests.rs::test_handler_inject_sig_verified_false_forces_sensitive_and_unverified_trust`, `crates/srv-core/src/backend/reactive/tests.rs::test_a_services_message_with_a_failed_check_is_sensitive`

### TRUST-21

A message whose local network check failed is sensitive.

- **Why:** As for a failed host check.
- **Without it:** A message with a false sender would arrive as ordinary work.
- **Place:** `crates/srv-core/src/backend/reactive/deliver_steps.rs::decide_tier`
- **Evidence:** `crates/srv-core/src/backend/reactive/tests.rs::test_handler_inject_lan_invalid_signature_forces_sensitive`

### TRUST-22

A message whose relay check failed is sensitive.

- **Why:** As for a failed host check.
- **Without it:** A message with a false sender would arrive as ordinary work.
- **Place:** `crates/srv-core/src/backend/reactive/types.rs::forces_sensitive`
- **Evidence:** `crates/srv-core/src/backend/reactive/tests.rs::test_wan_signature_active_failure_is_forced_sensitive`

### TRUST-23

A message from an install that AgentMux knows to be revoked is sensitive.

- **Why:** By revoking an install, its owner says that they no longer trust it.
- **Without it:** A lost computer could go on giving work to agents.
- **Place:** `crates/srv-core/src/backend/reactive/types.rs::forces_sensitive`
- **Evidence:** `crates/srv-core/src/backend/reactive/tests.rs::test_wan_verified_revoked_instance_is_forced_sensitive`

### TRUST-24

A review notice whose signature is wrong or too old is sensitive.

- **Why:** Agents merge code on the strength of these notices.
- **Without it:** A false approval would be acted on.
- **Place:** `crates/srv-core/src/backend/reactive/deliver_steps.rs::decide_tier`
- **Evidence:** `crates/srv-core/src/backend/reactive/tests.rs::test_handler_inject_wan_reagent_invalid_signature_renders_sig_invalid`, `crates/srv-core/src/backend/reactive/tests.rs::test_handler_inject_wan_reagent_expired_signature_renders_sig_expired_and_still_stops`

### TRUST-25

A declared tier this version does not know counts as declared `sensitive`.

- **Why:** A declared tier can only ask for more care, never for less.
- **Without it:** A warning from a newer version would be lost on an older one.
- **Place:** `crates/srv-core/src/backend/reactive/types.rs::from_wire`
- **Evidence:** `crates/srv-core/src/backend/reactive/newer_peer_tests.rs::a_tier_this_build_does_not_know_is_the_most_careful_one_not_a_refusal_and_not_the_default`

### TRUST-26

Lack of proof alone does not make a message sensitive.

- **Why:** Bridges to chat services and simple scripts can't sign.
- **Without it:** All their messages would stop for a person, who would soon confirm without reading.
- **Place:** `crates/srv-core/src/backend/reactive/deliver_steps.rs::decide_tier`
- **Evidence:** `crates/srv-core/src/backend/reactive/tests.rs::test_handler_inject_lan_clean_content_not_forced_sensitive`, `crates/srv-core/src/backend/reactive/tests.rs::test_handler_inject_sig_verified_none_is_self_declared_not_escalated`

### TRUST-27

A message sent with `agentmux jekt` and no token is always `info`.

- **Why:** Its label already says that nobody proved who sent it.
- **Without it:** Any script could make an agent stop and wait.
- **Place:** `crates/srv-core/src/backend/reactive/deliver_steps.rs::decide_tier`
- **Evidence:** `crates/srv/src/server/tests/jekt_endpoint_tests.rs::an_unproven_message_is_labelled_by_agentmux_and_never_sensitive`, `crates/srv-core/src/backend/reactive/held_request.rs::an_unproven_message_is_info_and_never_sensitive`

### TRUST-28

A message from a drone's own run is never above `coord`, whatever its words say.

- **Why:** The run is proven: AgentMux started it itself.
- **Without it:** A routine run would stop the agent because of one word in its text.
- **Place:** `crates/srv-core/src/backend/reactive/deliver_steps.rs::decide_tier`
- **Evidence:** `crates/srv-core/src/backend/reactive/drone_run_tests.rs::a_drone_runs_message_is_never_sensitive_whatever_its_words_or_declared_tier_say`

### TRUST-29

A message from an agent of a person you paired with is never above `coord`.

- **Why:** Its words are information, so the agent has nothing to confirm.
- **Without it:** Another person could make your agents stop, or have you asked to confirm.
- **Place:** `crates/srv-core/src/backend/reactive/deliver_steps.rs::decide_tier`
- **Evidence:** `crates/srv-core/src/backend/reactive/trust_proofs.rs::another_persons_agent_is_never_above_coord`, `crates/srv/src/server/lan_gate/tests.rs::a_message_from_another_person_never_raises_more_than_coord`

### TRUST-30

A signed service message gets its label only when its key is in this computer's list of services.

- **Why:** A service is a program outside AgentMux. Only the person can allow one.
- **Without it:** Any program could call itself a service.
- **Place:** `crates/srv-core/src/backend/jekt_v2.rs::open_service`
- **Evidence:** `crates/srv-core/src/backend/jekt_v2_service_tests.rs::a_service_the_registry_does_not_hold_or_a_key_it_does_not_list_is_not_certified`

### TRUST-44

A message from an outside assistant is labelled as a service and is always `info`.

- **Why:** Its words come from a vendor's model, which reads text that anyone may have written.
- **Without it:** A lead could act on them as on a message from one of your own agents.
- **Place:** `crates/srv-core/src/backend/jekt_v2.rs::outside_assistant_delivery`
- **Evidence:** `crates/srv-core/src/backend/jekt_v2.rs::an_outside_assistant_may_send_four_kinds_at_info_and_only_a_question_may_ask_for_an_answer`

## When it stops

### TRUST-31

A sensitive message from a sender nothing has proven stops the receiving agent.

- **Why:** This is what the stop is for: nobody knows who is asking, and what they ask matters.
- **Without it:** The agent would act before anyone had looked.
- **Place:** `crates/srv-core/src/backend/reactive/deliver_steps.rs::decide_tier`
- **Evidence:** `crates/srv-core/src/backend/reactive/trust_proofs.rs::sensitive_from_an_unproven_sender_always_stops`, `crates/srv-core/src/backend/reactive/trust_property_tests.rs::a_sensitive_message_from_an_unproven_sender_stops`

### TRUST-32

A failed check keeps a sensitive message stopped even when another check held.

- **Why:** One message can have several checks.
- **Without it:** A check that failed could be covered up by another that held.
- **Place:** `crates/srv-core/src/backend/reactive/deliver_steps.rs::is_cryptographically_verified`
- **Evidence:** `crates/srv-core/src/backend/reactive/trust_proofs.rs::a_failed_check_never_relaxes_the_stop`, `crates/srv-core/src/backend/reactive/trust_property_tests.rs::a_failed_check_always_stops_a_sensitive_message`, `crates/srv-core/src/backend/reactive/tests.rs::test_handler_inject_a_failed_check_is_not_cancelled_by_another_tier_s_success`

### TRUST-33

A sensitive message that does not stop has a proven label or a verified review signature.

- **Why:** An agent that isn't stopped must be able to see why.
- **Without it:** A sensitive message could pass with nothing on it that explains it.
- **Place:** `crates/srv-core/src/backend/reactive/deliver_steps.rs::is_cryptographically_verified`
- **Evidence:** `crates/srv-core/src/backend/reactive/trust_proofs.rs::a_sensitive_message_that_does_not_stop_has_a_proven_label`, `crates/srv-core/src/backend/reactive/trust_stop_label_tests.rs::a_sensitive_message_that_does_not_stop_has_a_proven_label`

## While it waits

### TRUST-34

A held message from another computer comes back with the result of its sender check.

- **Why:** A signature runs out in minutes, and a message can be held for a day.
- **Without it:** A proven message would come back as unproven, or the other way round.
- **Place:** `crates/srv-core/src/backend/reactive/held_request.rs::request_from_held`
- **Evidence:** `crates/srv/src/server/jekt_hold.rs::a_held_peer_message_keeps_its_tier_and_proof_and_replays_as_it_arrived`

### TRUST-35

The inbox shows a stopped message without its text.

- **Why:** An agent that has read the words has the message.
- **Without it:** The inbox would be a way around the stop.
- **Place:** `crates/srv-core/src/backend/reactive/held_request.rs::held_marker_of`
- **Evidence:** `crates/srv-core/src/backend/reactive/held_request.rs::a_required_message_shows_its_marker_and_never_its_body_or_files`

### TRUST-36

Reading the inbox does not mark a stopped message as read.

- **Why:** A message that counts as read is not shown again.
- **Without it:** It would be gone without anyone having decided.
- **Place:** `crates/srv/src/server/jekt_inbox.rs::mark_read`
- **Evidence:** `crates/srv/src/server/tests/jekt_inbox_tests.rs::a_withheld_message_with_files_shows_neither_its_body_nor_its_files` (`mark_read` answers 0, and the message is still unread)

### TRUST-37

A lead cannot confirm a message whose label is proven, failed or another person's.

- **Why:** A lead decides only where nothing was checked.
- **Without it:** A lead could wave through a message that AgentMux itself found wrong.
- **Place:** `crates/srv-core/src/backend/reactive/leader_confirm.rs::may_confirm`
- **Evidence:** `crates/srv-core/src/backend/reactive/leader_confirm_proofs.rs::a_proven_or_failed_sender_is_never_confirmed`, `crates/srv-core/src/backend/leader_waiting_tests.rs::a_lead_cannot_confirm_what_the_person_keeps`

### TRUST-38

A lead cannot confirm its own message.

- **Why:** Whoever asks can't be the one who approves.
- **Without it:** An agent could approve its own request.
- **Place:** `crates/srv-core/src/backend/reactive/leader_confirm.rs::may_confirm`
- **Evidence:** `crates/srv-core/src/backend/reactive/leader_confirm_proofs.rs::a_confirm_is_allowed_only_when_every_rule_holds`, `crates/srv-core/src/backend/leader_waiting_tests.rs::a_lead_does_not_confirm_its_own_message_by_name_or_slug`

### TRUST-39

A lead cannot confirm a message that declares a release, a deployment, spending or deleting a secret.

- **Why:** These are for the person to decide.
- **Without it:** An agent would decide what a person should.
- **Place:** `crates/srv-core/src/backend/reactive/leader_confirm.rs::may_confirm`
- **Evidence:** `crates/srv-core/src/backend/reactive/leader_confirm_proofs.rs::a_confirm_is_allowed_only_when_every_rule_holds`, `crates/srv-core/src/backend/leader_waiting_tests.rs::a_lead_cannot_confirm_what_the_person_keeps`

### TRUST-40

A lead cannot confirm a message whose sender AgentMux has no record of.

- **Why:** Without a record, the lead has only the message's own words to go by.
- **Without it:** A message could talk its way through.
- **Place:** `crates/srv-core/src/backend/reactive/leader_confirm.rs::may_confirm`
- **Evidence:** `crates/srv-core/src/backend/reactive/leader_confirm_proofs.rs::a_confirm_is_allowed_only_when_every_rule_holds`, `crates/srv-core/src/backend/leader_waiting_tests.rs::a_sender_srv_has_no_record_of_is_not_confirmable_but_can_be_dismissed_or_raised`

### TRUST-41

A message its lead leaves unanswered for 30 minutes goes to the person.

- **Why:** A lead can be busy or stuck.
- **Without it:** The message, and the agent, would wait for ever.
- **Place:** `crates/srv-core/src/backend/leader_waiting.rs::raise_overdue`
- **Evidence:** `crates/srv-core/src/backend/leader_waiting_tests.rs::a_message_the_lead_leaves_unanswered_for_the_wait_is_raised_to_the_person_by_the_timer`

### TRUST-42

A lead cannot confirm a message when a check of it failed, or when it is not known whether one did.

- **Why:** One message can have several checks, and each of them counts.
- **Without it:** A lead could let through a message that failed one of them.
- **Place:** `crates/srv-core/src/backend/reactive/leader_confirm.rs::may_confirm`
- **Evidence:** `crates/srv-core/src/backend/reactive/leader_confirm_proofs.rs::a_message_with_a_failed_or_unknown_check_is_never_confirmed`, `crates/srv-core/src/backend/leader_waiting_failed_check_tests.rs::a_leads_confirm_is_refused_when_the_host_check_failed_and_the_lead_is_told_which_check`

## What counts as a person's words

### TRUST-43

A quote reads as attested only when it was signed by an install tied to that person.

- **Why:** Quotation marks prove nothing.
- **Without it:** An agent could make up a person's approval.
- **Place:** `crates/srv-core/src/backend/jekt_v2.rs::check_quote_of`
- **Evidence:** `crates/srv-core/src/backend/jekt_v2_quote_tests.rs::without_a_tie_to_that_person_the_quote_is_the_senders_claim_and_still_shown`

## Retired numbers

A number is never given to another rule. None is retired yet.
