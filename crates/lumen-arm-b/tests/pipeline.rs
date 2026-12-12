//! Arm B Track 0 rules at the layer level.

use lumen_arm_b::{Budget, Config, Context, Item, Layer};
use lumen_detector::TAG;
use lumen_track0::{Block, KIND_PARAGRAPH};

fn cfg() -> Config {
    Config {
        budget: Budget::quarter_of(400, 40_000),
        background_as_text: false,
    }
}

fn para(text: &str) -> Vec<u8> {
    let mut v = b"\x1b_".to_vec();
    v.extend_from_slice(&TAG);
    v.push(KIND_PARAGRAPH);
    let body_len = u32::try_from(text.len() + 2).unwrap_or(0);
    v.extend_from_slice(&body_len.to_be_bytes());
    v.extend_from_slice(&u16::try_from(text.len()).unwrap_or(0).to_be_bytes());
    v.extend_from_slice(text.as_bytes());
    v
}

fn no_ctx() -> Context {
    Context::default()
}

#[test]
fn block_goes_to_the_container_only_while_the_terminal_has_one_open() {
    let mut l = Layer::new(cfg());
    assert_eq!(
        l.feed(&para("a"), no_ctx()),
        vec![Item::Background(Block::Paragraph("a".into()))]
    );
    l.open_container();
    assert_eq!(
        l.feed(&para("b"), no_ctx()),
        vec![Item::Block(Block::Paragraph("b".into()))]
    );
    l.close_container();
    assert_eq!(
        l.feed(&para("c"), no_ctx()),
        vec![Item::Background(Block::Paragraph("c".into()))]
    );
}

#[test]
fn background_can_be_forced_to_text() {
    let mut l = Layer::new(Config {
        background_as_text: true,
        ..cfg()
    });
    let items = l.feed(&para("x"), no_ctx());
    assert!(matches!(items.as_slice(), [Item::Text(_)]), "{items:?}");
}

#[test]
fn alt_screen_and_tmux_or_screen_render_frames_as_text() {
    for ctx in [
        Context {
            alt_screen: true,
            ..Context::default()
        },
        Context {
            tmux_or_screen: true,
            ..Context::default()
        },
    ] {
        let mut l = Layer::new(cfg());
        l.open_container();
        let items = l.feed(&para("hi"), ctx);
        assert!(
            matches!(items.as_slice(), [Item::Text(t)] if t.contains("hi")),
            "{items:?}"
        );
    }
}

#[test]
fn ordinary_output_passes_through_around_frames() {
    let mut l = Layer::new(cfg());
    l.open_container();
    let mut s = b"before".to_vec();
    s.extend(para("p"));
    s.extend_from_slice(b"after");
    assert_eq!(
        l.feed(&s, no_ctx()),
        vec![
            Item::Output(b"before".to_vec()),
            Item::Block(Block::Paragraph("p".into())),
            Item::Output(b"after".to_vec()),
        ]
    );
}

#[test]
fn bad_sealed_unknown_and_truncated_frames_are_only_text() {
    let mut l = Layer::new(cfg());
    l.open_container();
    // Sealed-range type byte (0x01) is never accepted by the unsealed layer.
    let mut sealed = b"\x1b_".to_vec();
    sealed.extend_from_slice(&TAG);
    sealed.extend_from_slice(&[0x01, 0, 0, 0, 1, b'x']);
    let items = l.feed(&sealed, no_ctx());
    assert!(matches!(items.as_slice(), [Item::Text(_)]), "{items:?}");
    // Malformed payload of a known type.
    let mut bad = para("ok");
    let last = bad.len() - 1;
    bad[last - 3] = 0xff;
    let items = l.feed(&bad, no_ctx());
    assert!(
        items
            .iter()
            .all(|i| !matches!(i, Item::Block(_) | Item::Background(_))),
        "{items:?}"
    );
    // Truncated at end of stream.
    let cut = para("truncate me");
    l.feed(&cut[..cut.len() - 4], no_ctx());
    let items = l.finish();
    assert!(matches!(items.as_slice(), [Item::Text(_)]), "{items:?}");
}

#[test]
fn budget_degrades_the_command_to_text_with_one_notice() {
    let mut l = Layer::new(Config {
        budget: Budget {
            max_frames: 3,
            max_bytes: 10_000,
        },
        background_as_text: false,
    });
    l.open_container();
    let mut notices = 0;
    let mut blocks = 0;
    let mut texts = 0;
    for _ in 0..10 {
        for item in l.feed(&para("x"), no_ctx()) {
            match item {
                Item::Degraded => notices += 1,
                Item::Block(_) => blocks += 1,
                Item::Text(_) => texts += 1,
                _ => {}
            }
        }
    }
    assert_eq!((blocks, notices, texts), (3, 1, 7));
    // A new command gets a fresh budget.
    l.close_container();
    l.open_container();
    assert!(matches!(
        l.feed(&para("y"), no_ctx()).as_slice(),
        [Item::Block(_)]
    ));
}

#[test]
fn byte_budget_also_degrades() {
    let mut l = Layer::new(Config {
        budget: Budget {
            max_frames: 1000,
            max_bytes: 20,
        },
        background_as_text: false,
    });
    l.open_container();
    let items = l.feed(&para(&"z".repeat(100)), no_ctx());
    assert_eq!(items.first(), Some(&Item::Degraded));
}

#[test]
fn rejected_header_is_charged_and_shown_as_escaped_text() {
    let mut l = Layer::new(Config {
        budget: Budget {
            max_frames: 2,
            max_bytes: 100_000,
        },
        background_as_text: false,
    });
    l.open_container();
    let mut huge = b"\x1b_".to_vec();
    huge.extend_from_slice(&TAG);
    huge.extend_from_slice(&[KIND_PARAGRAPH, 0xff, 0xff, 0xff, 0xff]);
    let mut outputs = 0;
    let mut notices = 0;
    for _ in 0..5 {
        let items = l.feed(&huge, no_ctx());
        // The header is escaped text, never output.
        assert!(
            items.iter().all(|i| !matches!(i, Item::Output(_))),
            "{items:?}"
        );
        outputs += items.iter().filter(|i| matches!(i, Item::Text(_))).count();
        notices += items.iter().filter(|i| matches!(i, Item::Degraded)).count();
    }
    assert!(outputs >= 5);
    assert_eq!(
        notices, 1,
        "one notice when rejected headers spend the budget"
    );
    // After the budget is spent, a valid block in the same command is text.
    assert!(
        l.feed(&para("late"), no_ctx())
            .iter()
            .all(|i| !matches!(i, Item::Block(_)))
    );
}

#[test]
fn text_items_never_contain_control_characters() {
    let mut l = Layer::new(cfg());
    let mut s = b"\x1b_".to_vec();
    s.extend_from_slice(&TAG);
    s.extend_from_slice(&[0x80, 0, 0, 0, 5, 0, 3, 0x1b, b']', b'x']);
    for item in l.feed(&s, no_ctx()) {
        if let Item::Text(t) = item {
            assert!(t.chars().all(|c| !c.is_control()), "{t:?}");
        }
    }
}

#[test]
fn truncated_frame_spending_the_budget_gives_the_notice_too() {
    let mut l = Layer::new(Config {
        budget: Budget {
            max_frames: 1000,
            max_bytes: 10,
        },
        background_as_text: false,
    });
    l.open_container();
    let cut = para(&"q".repeat(50));
    let mut items = l.feed(&cut[..cut.len() - 5], no_ctx());
    items.extend(l.finish());
    assert_eq!(
        items.iter().filter(|i| matches!(i, Item::Degraded)).count(),
        1,
        "{items:?}"
    );
}

mod sealed {
    use super::{Budget, Config, Context, Item, Layer, TAG, cfg, para};
    use lumen_sealed::{
        Direction, DirectionKeys, HEADER_LEN, LayerId, LayerRoot, Receiver, Sender,
    };

    const LAYER: LayerId = LayerId(7);
    const CAP: u8 = 2;

    fn cap_of(_kind: u8) -> u8 {
        CAP
    }

    fn keys() -> DirectionKeys {
        DirectionKeys::derive(&LayerRoot::new([9; 32]), LAYER, Direction::ToTerminal)
    }

    fn layer() -> Layer {
        let mut l = Layer::new(cfg());
        l.attach_sealed(Receiver::new(keys(), LAYER, Direction::ToTerminal), cap_of);
        l.open_container();
        l
    }

    fn at(now_ms: u64) -> Context {
        Context {
            now_ms,
            ..Context::default()
        }
    }

    /// A detector frame carrying a sealed frame for `plain`. `carry` keeps only
    /// that many body bytes, so the detector's length disagrees with the header.
    fn frame(seq: u64, kind: u8, plain: &[u8], carry: Option<usize>) -> Vec<u8> {
        let mut sender = Sender::new(keys(), LAYER, Direction::ToTerminal, seq);
        let Ok(mut payload) = sender.seal(kind, CAP, plain) else {
            unreachable!("sealing a short payload succeeds")
        };
        if let Some(n) = carry {
            payload.truncate(HEADER_LEN + n);
        }
        let mut v = b"\x1b_".to_vec();
        v.extend_from_slice(&TAG);
        v.push(kind);
        v.extend_from_slice(&u32::try_from(payload.len()).unwrap_or(0).to_be_bytes());
        v.extend(payload);
        v
    }

    /// The same frame with one body byte changed, so the header still verifies
    /// and the AEAD check fails.
    fn tampered(seq: u64, kind: u8, plain: &[u8]) -> Vec<u8> {
        let mut v = frame(seq, kind, plain, None);
        let at = 2 + TAG.len() + 1 + 4 + HEADER_LEN;
        v[at] ^= 1;
        v
    }

    #[test]
    fn verified_header_yields_a_sealed_item_and_charges_nothing() {
        let mut l = Layer::new(Config {
            budget: Budget {
                max_frames: 1,
                max_bytes: 1000,
            },
            background_as_text: false,
        });
        l.attach_sealed(Receiver::new(keys(), LAYER, Direction::ToTerminal), cap_of);
        l.open_container();
        for seq in 1..=20 {
            let items = l.feed(&frame(seq, 3, b"body", None), at(0));
            assert!(
                matches!(items.as_slice(), [Item::Sealed { header, body }] if header.seq == seq && body == b"body"),
                "{items:?}"
            );
        }
        // The unverified budget is untouched, so Track 0 still works.
        assert!(matches!(
            l.feed(&para("x"), at(0)).as_slice(),
            [Item::Block(_)]
        ));
    }

    #[test]
    fn without_keys_a_sealed_range_frame_is_text() {
        let mut l = Layer::new(cfg());
        l.open_container();
        let items = l.feed(&frame(1, 3, b"b", None), at(0));
        assert!(matches!(items.as_slice(), [Item::Text(_)]), "{items:?}");
    }

    #[test]
    fn forged_replayed_and_wrong_kind_frames_show_their_header_as_text_and_never_count_toward_the_pin()
     {
        let mut l = layer();
        assert!(matches!(
            l.feed(&frame(5, 3, b"a", None), at(0)).as_slice(),
            [Item::Sealed { .. }]
        ));
        // Replay of an accepted sequence number.
        let items = l.feed(&frame(5, 3, b"a", None), at(1));
        assert!(
            items
                .iter()
                .all(|i| matches!(i, Item::Text(_) | Item::Output(_))),
            "{items:?}"
        );
        assert!(
            items.iter().any(|i| matches!(i, Item::Text(_))),
            "{items:?}"
        );
        // Tag broken.
        let mut bad = frame(6, 3, b"a", None);
        let tag_byte = 2 + TAG.len() + 1 + 4 + 20;
        bad[tag_byte] ^= 1;
        let items = l.feed(&bad, at(2));
        assert!(
            items
                .iter()
                .all(|i| matches!(i, Item::Text(_) | Item::Output(_))),
            "{items:?}"
        );
        assert!(
            items.iter().any(|i| matches!(i, Item::Text(_))),
            "{items:?}"
        );
        // A flood of such frames never pins the layer.
        for i in 0..50 {
            let _ = l.feed(&bad, at(3 + i));
        }
        assert!(!l.is_pinned());
    }

    #[test]
    fn authenticated_length_mismatch_counts_as_an_abort_and_four_in_a_minute_pin() {
        let mut l = layer();
        let mut pinned = 0;
        for i in 0..5u64 {
            // Authentic header that declares 99 bytes but carries 4.
            let items = l.feed(&frame(10 + i, 3, b"body", Some(4)), at(i * 1000));
            assert!(
                items.iter().all(|x| !matches!(x, Item::Sealed { .. })),
                "{items:?}"
            );
            pinned += items.iter().filter(|x| matches!(x, Item::Pinned)).count();
            assert_eq!(l.is_pinned(), i >= 3, "after abort {}", i + 1);
        }
        assert_eq!(pinned, 1, "the pin notice appears once");
        // Pinned: both sealed and Track 0 frames are text; ordinary output flows.
        let mut s = b"hello".to_vec();
        s.extend(para("p"));
        s.extend(frame(100, 3, b"ok", None));
        let items = l.feed(&s, at(10_000));
        assert_eq!(items[0], Item::Output(b"hello".to_vec()));
        assert!(
            items[1..].iter().all(|x| matches!(x, Item::Text(_))),
            "{items:?}"
        );
    }

    #[test]
    fn aborts_spread_over_more_than_the_window_do_not_pin() {
        let mut l = layer();
        for i in 0..10u64 {
            let _ = l.sealed_abort(i * 25_000);
            assert!(!l.is_pinned(), "abort {i}");
        }
    }

    #[test]
    fn body_failures_reported_by_the_sealed_stage_pin_after_more_than_three() {
        let mut l = layer();
        for i in 0..3 {
            assert_eq!(l.sealed_abort(i), Vec::<Item>::new());
        }
        assert_eq!(l.sealed_abort(3), vec![Item::Pinned]);
        assert_eq!(
            l.sealed_abort(4),
            Vec::<Item>::new(),
            "pin notice only once"
        );
    }

    #[test]
    fn unauthenticated_flood_over_the_header_cap_never_pins_the_layer() {
        let mut l = layer();
        let bad = {
            let mut b = frame(1, 3, b"a", None);
            let i = 2 + TAG.len() + 1 + 4 + 20;
            b[i] ^= 1;
            b
        };
        // Well over the cap, every second, for ten seconds.
        for s in 0..10u64 {
            for _ in 0..4100 {
                let _ = l.feed(&bad, at(10 + s * 1000));
            }
            assert!(!l.is_pinned(), "second {s}");
        }
        // The layer still accepts a genuine sealed frame in a new second.
        let items = l.feed(&frame(2, 3, b"ok", None), at(20_000));
        assert!(
            matches!(items.as_slice(), [Item::Sealed { .. }]),
            "{items:?}"
        );
    }

    #[test]
    fn a_body_that_fails_the_aead_check_is_a_failed_frame_and_counts_toward_the_pin() {
        let mut l = layer();
        let mut pinned = 0;
        for i in 0..5u64 {
            let items = l.feed(&tampered(1 + i, 3, b"secret"), at(i * 1000));
            assert!(
                items.iter().all(|x| !matches!(x, Item::Sealed { .. })),
                "{items:?}"
            );
            if i < 4 {
                // Shown once as a failed frame, never as ordinary output.
                assert!(
                    items.iter().any(|x| matches!(x, Item::Text(_))),
                    "{items:?}"
                );
                assert!(
                    items.iter().all(|x| !matches!(x, Item::Output(_))),
                    "{items:?}"
                );
            }
            pinned += items.iter().filter(|x| matches!(x, Item::Pinned)).count();
            assert_eq!(l.is_pinned(), i >= 3, "after failure {}", i + 1);
        }
        assert_eq!(pinned, 1);
    }

    #[test]
    fn a_frame_sealed_for_another_capability_does_not_open() {
        let mut l = Layer::new(cfg());
        l.attach_sealed(Receiver::new(keys(), LAYER, Direction::ToTerminal), |_| {
            CAP + 1
        });
        l.open_container();
        let items = l.feed(&frame(1, 3, b"x", None), at(0));
        assert!(
            items.iter().all(|x| !matches!(x, Item::Sealed { .. })),
            "{items:?}"
        );
        assert!(
            items.iter().any(|x| matches!(x, Item::Text(_))),
            "{items:?}"
        );
    }

    #[test]
    fn plaintext_is_not_in_the_text_shown_for_a_failed_frame() {
        let mut l = layer();
        let items = l.feed(&tampered(1, 3, b"hunter2-password"), at(0));
        for item in items {
            if let Item::Text(t) = item {
                assert!(!t.contains("hunter2"), "{t}");
            }
        }
    }

    #[test]
    fn body_checks_are_capped_per_second_without_spending_sequence_numbers() {
        let mut l = layer();
        let mut sealed = 0;
        let mut seqs = Vec::new();
        for seq in 1..=300u64 {
            for item in l.feed(&frame(seq, 3, b"a", None), at(5)) {
                if let Item::Sealed { header, .. } = item {
                    sealed += 1;
                    seqs.push(header.seq);
                }
            }
        }
        assert_eq!(sealed, 256, "256 bodies are opened in one second");
        assert!(!l.is_pinned(), "the cap is not an authenticated abort");
        // The refused frames were not verified, so their sequence numbers are
        // still usable in the next second.
        let items = l.feed(&frame(257, 3, b"a", None), at(1_500));
        assert!(
            items
                .iter()
                .any(|x| matches!(x, Item::Sealed { header, .. } if header.seq == 257)),
            "{items:?}"
        );
    }
}

mod hidden {
    use super::{Context, Item, Layer, TAG, cfg};
    use lumen_sealed::{Direction, DirectionKeys, LayerId, LayerRoot, Receiver, Sender};

    fn cap_of(_kind: u8) -> u8 {
        2
    }

    #[test]
    fn a_forged_header_with_a_large_length_cannot_hide_the_frames_after_it() {
        let layer = LayerId(7);
        let keys = || DirectionKeys::derive(&LayerRoot::new([9; 32]), layer, Direction::ToTerminal);
        let mut l = Layer::new(cfg());
        l.attach_sealed(Receiver::new(keys(), layer, Direction::ToTerminal), cap_of);
        l.open_container();
        // A forged sealed-range frame header that declares a large payload.
        let mut s = b"\x1b_".to_vec();
        s.extend_from_slice(&TAG);
        s.push(3);
        s.extend_from_slice(&5000u32.to_be_bytes());
        s.extend_from_slice(&[0u8; 100]);
        // A genuine frame within that many bytes after it.
        let Ok(payload) = Sender::new(keys(), layer, Direction::ToTerminal, 1).seal(3, 2, b"ok")
        else {
            unreachable!("sealing a short payload succeeds")
        };
        s.extend_from_slice(b"\x1b_");
        s.extend_from_slice(&TAG);
        s.push(3);
        s.extend_from_slice(&u32::try_from(payload.len()).unwrap_or(0).to_be_bytes());
        s.extend(payload);
        let items = l.feed(&s, Context::default());
        assert!(
            items.iter().any(
                |i| matches!(i, Item::Sealed { header, body } if header.seq == 1 && body == b"ok")
            ),
            "{items:?}"
        );
    }
}

fn raw_frame(kind: u8, body: &[u8]) -> Vec<u8> {
    let mut v = b"\x1b_".to_vec();
    v.extend_from_slice(&TAG);
    v.push(kind);
    v.extend_from_slice(&u32::try_from(body.len()).unwrap_or(0).to_be_bytes());
    v.extend_from_slice(body);
    v
}

fn image_start_body() -> Vec<u8> {
    let mut b = 1u32.to_be_bytes().to_vec();
    b.push(1);
    for n in [4u32, 4, 10] {
        b.extend_from_slice(&n.to_be_bytes());
    }
    b.extend_from_slice(&[0, 3]);
    b.extend_from_slice(b"cat");
    b
}

#[test]
fn image_frames_are_blocks_in_the_container_and_text_outside_it() {
    let mut data = 1u32.to_be_bytes().to_vec();
    data.extend_from_slice(&0u32.to_be_bytes());
    data.extend_from_slice(b"\x89PNG");
    let mut l = Layer::new(cfg());
    let start = raw_frame(lumen_track0::KIND_IMAGE_START, &image_start_body());
    let more = raw_frame(lumen_track0::KIND_IMAGE_DATA, &data);
    // No container: nothing is kept for the strip, the frames show as text.
    for f in [&start, &more] {
        let items = l.feed(f, no_ctx());
        assert!(matches!(items.as_slice(), [Item::Text(_)]), "{items:?}");
    }
    l.open_container();
    assert_eq!(
        l.feed(&start, no_ctx()),
        vec![Item::Block(Block::ImageStart {
            id: 1,
            format: 1,
            width: 4,
            height: 4,
            length: 10,
            alt: "cat".into()
        })]
    );
    assert_eq!(
        l.feed(&more, no_ctx()),
        vec![Item::Block(Block::ImageData {
            id: 1,
            offset: 0,
            data: b"\x89PNG".to_vec()
        })]
    );
    // The alternate screen renders every unsealed frame as text, image or not.
    let mut alt = no_ctx();
    alt.alt_screen = true;
    assert!(matches!(l.feed(&start, alt).as_slice(), [Item::Text(_)]));
}

#[test]
fn a_vector_frame_is_drawn_on_the_alternate_screen_only_and_never_under_a_multiplexer() {
    let frame = raw_frame(lumen_track0::KIND_VECTOR, &[2, 0, 0, 0, 1]);
    let is_text = |items: &[Item]| matches!(items, [Item::Text(_)]);
    let mut l = Layer::new(cfg());
    l.open_container();
    let alt = Context {
        alt_screen: true,
        ..Context::default()
    };
    assert!(matches!(
        l.feed(&frame, alt).as_slice(),
        [Item::Block(Block::Vector(_))]
    ));
    assert!(is_text(&l.feed(&frame, Context::default())));
    let muxed = Context {
        alt_screen: true,
        tmux_or_screen: true,
        ..Context::default()
    };
    assert!(is_text(&l.feed(&frame, muxed)));
    // A drawing replaced for longer than the per-command budget allows is
    // still drawn: only the other frames count against that budget.
    let mut busy = Layer::new(cfg());
    busy.open_container();
    for i in 0..5_000 {
        assert!(
            matches!(
                busy.feed(&frame, alt).as_slice(),
                [Item::Block(Block::Vector(_))]
            ),
            "frame {i}"
        );
    }
    // A malformed vector frame is charged like any other frame, so it cannot
    // be sent for free: the command degrades to text.
    let bad = raw_frame(lumen_track0::KIND_VECTOR, &[9, 0, 0, 0, 1]);
    let mut flood = Layer::new(cfg());
    flood.open_container();
    let mut degraded = false;
    for _ in 0..500 {
        degraded |= flood.feed(&bad, alt).contains(&Item::Degraded);
    }
    assert!(degraded);
    // A well-formed grid frame the terminal would show as text is charged too:
    // off the alternate screen, under a multiplexer, or with no container.
    let grid = lumen_vector_wire::encode(&lumen_vector_wire::Frame {
        id: 1,
        action: lumen_vector_wire::Action::Delete,
    })
    .unwrap_or_default();
    let grid = raw_frame(lumen_track0::KIND_VECTOR, &grid);
    for (ctx, open) in [(Context::default(), true), (muxed, true), (alt, false)] {
        let mut l = Layer::new(cfg());
        if open {
            l.open_container();
        }
        let mut degraded = false;
        for _ in 0..500 {
            degraded |= l.feed(&grid, ctx).contains(&Item::Degraded);
        }
        assert!(degraded, "{ctx:?}");
    }
    // With no container open, even on the alternate screen, it is text.
    let mut closed = Layer::new(cfg());
    assert!(is_text(&closed.feed(&frame, alt)));
}
