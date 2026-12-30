// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::message_origin::MessageOrigin;
use crate::backend::reactive::sanitize::user_turn_message;

fn waiting() -> Option<WaitingPrompt> {
    let agent = RecordOrigin::new(MessageOrigin::from_sender("agent1"));
    let parts = [
        ("[JEKT:FROM=agent1 TO=me]\nfirst".to_string(), Some(agent.clone())),
        (user_turn_message("typed\n\nin two parts"), Some(RecordOrigin::new(MessageOrigin::user()))),
        ("[JEKT:FROM=agent1 TO=me]\nsecond".to_string(), Some(agent)),
    ];
    parts.into_iter().fold(None, |all, (text, record)| Some(WaitingPrompt::new(text, record).behind(all)))
}

#[test]
fn it_goes_as_one_prompt_in_the_order_it_came() {
    let all = waiting().unwrap();
    let at = |text: &str| all.find(text).unwrap();
    assert!(at("first\n\n[USER:") < at("typed\n\nin two parts\n\n[JEKT:") && all.ends_with("\nsecond"), "{}", &*all);
    assert_eq!(all.source(), None, "from two places");
}

#[test]
fn the_persons_words_and_the_other_agents_messages_are_taken_apart_again() {
    let mut all = waiting();
    assert_eq!(WaitingPrompt::take_typed(&mut all), ["typed\n\nin two parts"]);
    assert_eq!(all.as_deref(), Some("[JEKT:FROM=agent1 TO=me]\nfirst\n\n[JEKT:FROM=agent1 TO=me]\nsecond"));
    assert_eq!(all.as_ref().and_then(|a| a.source()).map(|s| s.origin.clone()), Some(MessageOrigin::from_sender("agent1")));
    let others = WaitingPrompt::take_others(&mut all, true);
    assert_eq!(others.iter().map(|o| o.text.as_str()).collect::<Vec<_>>(), ["[JEKT:FROM=agent1 TO=me]\nfirst", "[JEKT:FROM=agent1 TO=me]\nsecond"]);
    assert_eq!(all, None, "nothing waits any more");
}

#[test]
fn a_text_with_no_record_stays_where_it_is() {
    let mut all = Some(WaitingPrompt::from(user_turn_message("sent again")));
    assert!(WaitingPrompt::take_typed(&mut all).is_empty() && WaitingPrompt::take_others(&mut all, false).is_empty());
    assert!(all.is_some());
}
