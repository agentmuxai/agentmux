// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use agentmux_common::jekt_sign::{generate_wan_keypair, WanKeyRecord};

use super::*;

/// An agent's WAN keypair and the recipient a sender builds from its checked offer.
fn agent(seed: u8, name: &str) -> (Recipient, [u8; 32], [u8; 32]) {
    let (public, private) = generate_wan_keypair([seed; 32]);
    let record = WanKeyRecord::certify(&[9; 32], name, "stable", &public, "starpower", 1_792_000_000).unwrap();
    let offer = jekt_seal::offer(&record.instance_id, name, &public, &private).unwrap();
    (jekt_seal::check_offer(&offer, &record, name).unwrap(), public, private)
}

/// `n` bytes of text that deflate hardly at all: random 7-bit characters.
fn noise(n: usize) -> String {
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    (0..n)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            char::from(((state >> 32) & 0x7f) as u8)
        })
        .collect()
}

/// `n` bytes of ordinary prose.
fn prose(n: usize) -> String {
    let words = ["the", "handoff", "covers", "each", "step", "of", "the", "migration", "and", "who", "owns", "it", "until", "review", "ends."];
    words.iter().cycle().flat_map(|w| [*w, " "]).flat_map(str::chars).take(n).collect()
}

#[test]
fn a_body_sealed_to_an_agent_opens_for_that_agent_and_reads_as_written() {
    let (to, public, private) = agent(1, "lazo");
    for body in ["hello", "", "naïve — 日本語 ✓", "[JEKT:FROM=x TO=y]\nline two\n", &prose(MAX_BODY_BYTES), &noise(5000)] {
        let sealed = seal(body, &to, "lazo").unwrap();
        assert!(is_sealed(&sealed));
        assert_eq!(open(&sealed, &public, &private, "lazo").as_deref(), Ok(body));
    }
}

#[test]
fn the_sealed_string_does_not_contain_the_text() {
    let (to, ..) = agent(1, "lazo");
    let sealed = seal("a distinctive sentence about the plan", &to, "lazo").unwrap();
    assert!(!sealed.contains("distinctive") && !sealed.contains("plan"), "{sealed}");
}

#[test]
fn every_seal_is_fresh() {
    let (to, ..) = agent(1, "lazo");
    assert_ne!(seal("same", &to, "lazo").unwrap(), seal("same", &to, "lazo").unwrap());
}

#[test]
fn the_length_shows_only_in_steps_of_256_bytes() {
    let (to, ..) = agent(1, "lazo");
    let len = |text: String| seal(&text, &to, "lazo").unwrap().len();
    assert_eq!(len(noise(10)), len(noise(100)));
    assert_eq!(len(String::new()), len(noise(200)));
    assert!(len(noise(300)) > len(noise(200)), "the next step");
}

#[test]
fn it_opens_only_for_its_agent_its_key_and_untouched() {
    let (to, public, private) = agent(1, "lazo");
    let sealed = seal("for lazo", &to, "lazo").unwrap();

    // The name is compared however it was typed.
    assert_eq!(open(&sealed, &public, &private, " Lazo ").as_deref(), Ok("for lazo"));
    // Another agent's name: the seal is for lazo.
    assert_eq!(open(&sealed, &public, &private, "lark"), Err(OpenError::Failed));
    // Another install's copy of the agent, or the right fingerprint with another key.
    let (other_public, other_private) = generate_wan_keypair([2; 32]);
    assert_eq!(open(&sealed, &other_public, &other_private, "lazo"), Err(OpenError::OtherKey));
    assert_eq!(open(&sealed, &public, &other_private, "lazo"), Err(OpenError::Failed));
    // A changed character in the sealed key (past its fingerprint) or in the text part.
    for at in [PREFIX.len() + SEALED_KEY_PREFIX.len() + 43 + 1 + 20, sealed.len() - 5] {
        let mut bytes = sealed.clone().into_bytes();
        bytes[at] = if bytes[at] == b'A' { b'B' } else { b'A' };
        assert_eq!(open(std::str::from_utf8(&bytes).unwrap(), &public, &private, "lazo"), Err(OpenError::Failed), "at {at}");
    }
    // Cut short, or not a sealed body at all.
    assert_eq!(open(&sealed[..sealed.len() - 3], &public, &private, "lazo"), Err(OpenError::Failed));
    assert_eq!(open("hello", &public, &private, "lazo"), Err(OpenError::Failed));
    assert_eq!(open(PREFIX, &public, &private, "lazo"), Err(OpenError::Failed));
}

#[test]
fn a_message_of_the_longest_a_send_can_be_goes_through_when_it_is_ordinary_text() {
    let (to, public, private) = agent(1, "lazo");
    let text = prose(MAX_BODY_BYTES);
    assert!(text.len() > MAX_FRAME_BYTES, "longer than a frame, so it only fits deflated");
    let sealed = seal(&text, &to, "lazo").unwrap();
    assert!(sealed.len() <= MAX_RELAY_MESSAGE_BYTES, "{} chars", sealed.len());
    assert_eq!(open(&sealed, &public, &private, "lazo"), Ok(text));
}

#[test]
fn text_that_barely_deflates_fits_a_little_past_the_frame() {
    let (to, public, private) = agent(1, "lazo");
    let text = noise(8000);
    let sealed = seal(&text, &to, "lazo").unwrap();
    assert!(sealed.len() <= MAX_RELAY_MESSAGE_BYTES, "{} chars", sealed.len());
    assert_eq!(open(&sealed, &public, &private, "lazo"), Ok(text));
}

#[test]
fn the_longest_frame_fits_the_relay_and_the_next_step_up_does_not() {
    let (to, public, private) = agent(1, "lazo");
    // A frame the full length: the marker byte and the text as it is.
    let text = noise(MAX_FRAME_BYTES - 1);
    let sealed = seal_frame(&[&[PLAIN][..], text.as_bytes()].concat(), &to, "lazo").unwrap();
    assert!(sealed.len() <= MAX_RELAY_MESSAGE_BYTES, "{} chars", sealed.len());
    assert_eq!(open(&sealed, &public, &private, "lazo"), Ok(text));
    // The sealed string is the length the limit was worked out from, and one more step would pass the relay's size.
    assert_eq!(sealed.len(), sealed_chars(MAX_FRAME_BYTES + 2));
    assert!(sealed_chars(MAX_FRAME_BYTES + 2 + PAD_TO) > MAX_RELAY_MESSAGE_BYTES);
    assert_eq!(WRAPPED_KEY_CHARS, jekt_seal::wrap(&[1; 32], &to, "c", "t").unwrap().len());
}

#[test]
fn a_message_that_cannot_be_made_to_fit_is_refused_with_its_size_and_the_limit() {
    let (to, ..) = agent(1, "lazo");
    let long = noise(9000);
    let err = seal(&long, &to, "lazo").unwrap_err();
    let SealError::TooLong { len, deflated, max } = err.clone() else { panic!("{err:?}") };
    assert_eq!((len, max), (9000, MAX_FRAME_BYTES - 1));
    assert!(deflated > max && deflated <= 9000, "{deflated}");
    let said = err.to_string();
    assert!(said.contains("9000 bytes") && said.contains(&format!("at most {max}")), "{said}");

    // Over what any send can be.
    let err = seal(&"a".repeat(MAX_BODY_BYTES + 1), &to, "lazo").unwrap_err();
    assert_eq!(err.to_string(), format!("the message is {} bytes; a message can be at most {MAX_BODY_BYTES}", MAX_BODY_BYTES + 1));
}

#[test]
fn a_frame_that_inflates_past_a_message_does_not_open() {
    let (to, public, private) = agent(1, "lazo");
    // Anyone can seal to a public key: a small deflated frame that holds a megabyte is not a message.
    let mut deflater = DeflateEncoder::new(vec![DEFLATED], Compression::default());
    deflater.write_all(&vec![b'a'; 1 << 20]).unwrap();
    let bomb = deflater.finish().unwrap();
    assert!(bomb.len() < 2000);
    let sealed = seal_frame(&bomb, &to, "lazo").unwrap();
    assert_eq!(open(&sealed, &public, &private, "lazo"), Err(OpenError::Failed));
    // Nor does a frame with a marker this build does not know, or text that is not text.
    for frame in [vec![7u8, b'x'], vec![PLAIN, 0xff, 0xfe], Vec::new()] {
        let sealed = seal_frame(&frame, &to, "lazo").unwrap();
        assert_eq!(open(&sealed, &public, &private, "lazo"), Err(OpenError::Failed), "{frame:?}");
    }
}
