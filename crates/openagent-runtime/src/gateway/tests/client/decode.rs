//! Unit tests for incremental UTF-8 carryover, bounded SSE framing, and
//! bounded body reads (`gateway::client::decode`).

use crate::gateway::client::{
    BoundedSse, DecodeLoopError, GatewayError, Utf8Carryover, bounded_body,
};
use crate::gateway::sse::{SseDecoder, SseFrame};

#[test]
fn utf8_carryover_round_trips_every_boundary() {
    let sample = "ascii é — 中 🚀 end";
    let bytes = sample.as_bytes();

    // 1 byte at a time.
    let mut one = Utf8Carryover::new();
    let mut out = String::new();
    for b in bytes {
        out.push_str(&one.push(std::slice::from_ref(b)));
    }
    out.push_str(&one.finish());
    assert_eq!(out, sample);

    // Every uniform chunk size 1..=5.
    for chunk_size in 1..=5 {
        let mut dec = Utf8Carryover::new();
        let mut acc = String::new();
        for chunk in bytes.chunks(chunk_size) {
            acc.push_str(&dec.push(chunk));
        }
        acc.push_str(&dec.finish());
        assert_eq!(acc, sample, "failed for chunk_size={chunk_size}");
    }

    // Every single 2-way split across the entire byte sequence.
    for split in 0..=bytes.len() {
        let mut dec = Utf8Carryover::new();
        let mut acc = String::new();
        acc.push_str(&dec.push(&bytes[..split]));
        // Empty chunk mid-carry must preserve pending bytes.
        assert_eq!(dec.push(&[]), "");
        acc.push_str(&dec.push(&bytes[split..]));
        acc.push_str(&dec.finish());
        assert_eq!(acc, sample, "failed for split={split}");
    }

    // Every 3-way split on a representative multi-byte sequence.
    let multi = "é—中🚀a".as_bytes();
    for i in 0..=multi.len() {
        for j in i..=multi.len() {
            let mut dec = Utf8Carryover::new();
            let mut acc = String::new();
            acc.push_str(&dec.push(&multi[..i]));
            acc.push_str(&dec.push(&multi[i..j]));
            acc.push_str(&dec.push(&multi[j..]));
            acc.push_str(&dec.finish());
            assert_eq!(acc, "é—中🚀a", "failed for split=({i}, {j})");
        }
    }
}

#[test]
fn utf8_invalid_bytes_become_replacement() {
    // Standalone invalid byte 0xFF followed by valid UTF-8.
    let mut dec = Utf8Carryover::new();
    let mut out = dec.push(&[0xFF]);
    out.push_str(&dec.push("oké".as_bytes()));
    out.push_str(&dec.finish());
    assert_eq!(out, "\u{FFFD}oké");

    // Truncated 3-byte lead byte carried across boundary, then ASCII arrives.
    let mut dec = Utf8Carryover::new();
    let mut out = dec.push(&[0xE2]);
    assert_eq!(out, "");
    assert_eq!(dec.push(&[]), "");
    out.push_str(&dec.push(b"abc"));
    out.push_str(&dec.finish());
    assert_eq!(out, "\u{FFFD}abc");

    // Carried 2-byte incomplete 3-byte prefix followed by ASCII.
    let mut dec = Utf8Carryover::new();
    let mut out = dec.push(&[0xE2, 0x80]);
    assert_eq!(out, "");
    out.push_str(&dec.push(b"z"));
    out.push_str(&dec.finish());
    assert_eq!(out, "\u{FFFD}z");

    // Trailing incomplete lead byte flushed on finish().
    let mut dec = Utf8Carryover::new();
    let mut out = dec.push(b"hi");
    out.push_str(&dec.push(&[0xF0, 0x9F]));
    assert_eq!(out, "hi");
    assert_eq!(dec.finish(), "\u{FFFD}");
    // Second finish() is a no-op.
    assert_eq!(dec.finish(), "");

    // Decoder remains usable after invalid sequence + carried bytes.
    let mut dec = Utf8Carryover::new();
    let mut out = dec.push(&[0xE2]);
    out.push_str(&dec.push(&[0xFF]));
    out.push_str(&dec.push("🚀".as_bytes()));
    out.push_str(&dec.finish());
    assert_eq!(out, "\u{FFFD}\u{FFFD}🚀");

    // Matches String::from_utf8_lossy on mixed valid/invalid carried sequences.
    let mut dec = Utf8Carryover::new();
    let mixed = [
        0xC3_u8, 0xA9, 0xE2, 0x80, 0xFF, b'a', 0xF0, 0x9F, 0x9A, 0x80,
    ];
    let mut out = String::new();
    for b in mixed {
        out.push_str(&dec.push(std::slice::from_ref(&b)));
    }
    out.push_str(&dec.finish());
    assert_eq!(out, String::from_utf8_lossy(&mixed));
}

#[test]
fn sse_line_over_cap_is_protocol_error() {
    let cap = 32;
    let mut sse = BoundedSse::new(cap, 1024);
    let oversized = vec![b'x'; cap + 1];
    let res = sse.push_chunk(&oversized);
    assert!(
        matches!(res, Err(GatewayError::Protocol(_))),
        "expected Protocol error for line over cap, got {res:?}"
    );
    // Subsequent calls after failure continue returning Protocol error.
    assert!(matches!(
        sse.push_chunk(b"\n"),
        Err(GatewayError::Protocol(_))
    ));
    assert!(matches!(sse.finish(), Err(GatewayError::Protocol(_))));

    // Split across multiple chunks without newline.
    let mut sse = BoundedSse::new(cap, 1024);
    assert_eq!(sse.push_chunk(&vec![b'x'; cap]), Ok(Vec::new()));
    let res = sse.push_chunk(b"x");
    assert!(
        matches!(res, Err(GatewayError::Protocol(_))),
        "expected Protocol error when chunk crosses cap, got {res:?}"
    );

    // Trailing `\r` followed by another non-`\n` byte counts `\r` toward line cap.
    let mut sse = BoundedSse::new(cap, 1024);
    assert_eq!(sse.push_chunk(&vec![b'x'; cap]), Ok(Vec::new()));
    assert_eq!(sse.push_chunk(b"\r"), Ok(Vec::new()));
    let res = sse.push_chunk(b"y");
    assert!(
        matches!(res, Err(GatewayError::Protocol(_))),
        "expected Protocol error when non-LF follows CR at cap, got {res:?}"
    );
}

#[test]
fn sse_frame_over_cap_is_protocol_error() {
    let max_frame = 20;
    let mut sse = BoundedSse::new(64, max_frame);
    // Line 1: 10 bytes ("0123456789")
    assert_eq!(sse.push_chunk(b"data: 0123456789\n"), Ok(Vec::new()));
    // Line 2: 10 bytes + 1 byte '\n' joiner = 21 bytes > 20.
    let res = sse.push_chunk(b"data: 0123456789\n");
    assert!(
        matches!(res, Err(GatewayError::Protocol(_))),
        "expected Protocol error for frame over cap, got {res:?}"
    );
    assert!(matches!(sse.finish(), Err(GatewayError::Protocol(_))));

    // Single line data exceeding max_frame while still within max_line.
    let mut sse = BoundedSse::new(64, max_frame);
    let payload = format!("data: {}\n", "a".repeat(max_frame + 1));
    let res = sse.push_chunk(payload.as_bytes());
    assert!(
        matches!(res, Err(GatewayError::Protocol(_))),
        "expected Protocol error for single data line over frame cap, got {res:?}"
    );
}

#[test]
fn sse_exact_cap_boundary_is_allowed() -> Result<(), GatewayError> {
    let max_line = 16;
    let max_frame = 15;

    // Exact line cap with LF succeeds.
    let mut sse = BoundedSse::new(max_line, 64);
    let lf_line = format!("data: {}\n\n", "x".repeat(max_line - 6));
    assert_eq!(lf_line.len(), max_line + 2);
    let mut frames = sse.push_chunk(lf_line.as_bytes())?;
    frames.extend(sse.finish()?);
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].data.len(), max_line - 6);

    // Exact line cap with CRLF (including split between CR and LF) succeeds.
    let mut sse = BoundedSse::new(max_line, 64);
    let body = format!("data: {}\r", "y".repeat(max_line - 6));
    assert_eq!(sse.push_chunk(body.as_bytes())?, Vec::new());
    let mut frames = sse.push_chunk(b"\n\r\n")?;
    frames.extend(sse.finish()?);
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].data.len(), max_line - 6);

    // max_line + 1 with LF fails.
    let mut sse = BoundedSse::new(max_line, 64);
    let over_lf = format!("data: {}\n", "x".repeat(max_line - 5));
    assert!(matches!(
        sse.push_chunk(over_lf.as_bytes()),
        Err(GatewayError::Protocol(_))
    ));

    // max_line + 1 with CRLF fails.
    let mut sse = BoundedSse::new(max_line, 64);
    let over_crlf = format!("data: {}\r\n", "x".repeat(max_line - 5));
    assert!(matches!(
        sse.push_chunk(over_crlf.as_bytes()),
        Err(GatewayError::Protocol(_))
    ));

    // Exact frame cap on 1 line succeeds.
    let mut sse = BoundedSse::new(64, max_frame);
    let one_line = format!("data: {}\n\n", "a".repeat(max_frame));
    let mut frames = sse.push_chunk(one_line.as_bytes())?;
    frames.extend(sse.finish()?);
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].data.len(), max_frame);

    // Exact frame cap across 2 lines (7 + 1 joiner + 7 = 15) succeeds.
    let mut sse = BoundedSse::new(64, max_frame);
    let mut frames = sse.push_chunk(b"data: 1234567\ndata: 8901234\n\n")?;
    frames.extend(sse.finish()?);
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].data, "1234567\n8901234");
    assert_eq!(frames[0].data.len(), max_frame);

    // Frame cap + 1 across 2 lines (7 + 1 joiner + 8 = 16) fails.
    let mut sse = BoundedSse::new(64, max_frame);
    assert!(matches!(
        sse.push_chunk(b"data: 1234567\ndata: 89012345\n\n"),
        Err(GatewayError::Protocol(_))
    ));

    // After flushing an exact-cap frame, the next frame starts from 0 bytes.
    let mut sse = BoundedSse::new(64, max_frame);
    let mut frames = sse.push_chunk(b"data: 1234567\ndata: 8901234\n\n")?;
    frames.extend(sse.push_chunk(b"data: 1234567\ndata: 8901234\n\n")?);
    frames.extend(sse.finish()?);
    assert_eq!(frames.len(), 2);

    Ok(())
}

#[test]
fn sse_handles_crlf_keepalive_and_multiline_data() -> Result<(), GatewayError> {
    // Reference output from the unmodified SseDecoder.
    let mut ref_dec = SseDecoder::new();
    let mut expected = ref_dec.push_chunk(": keepalive\r\nevent: content_blo");
    expected.extend(ref_dec.push_chunk("ck_delta\r\ndata: {\"a\":1}\r\ndata: {\"b\":2}\r\n\r\n"));
    expected.extend(ref_dec.push_chunk("data: [DONE]"));
    expected.extend(ref_dec.finish());
    assert_eq!(
        expected,
        vec![
            SseFrame {
                event: Some("content_block_delta".to_owned()),
                data: "{\"a\":1}\n{\"b\":2}".to_owned(),
            },
            SseFrame {
                event: None,
                data: "[DONE]".to_owned(),
            },
        ]
    );

    // Same split as sse.rs:92.
    let mut bounded = BoundedSse::new(1024, 4096);
    let mut actual = bounded.push_chunk(b": keepalive\r\nevent: content_blo")?;
    actual.extend(bounded.push_chunk(b"ck_delta\r\ndata: {\"a\":1}\r\ndata: {\"b\":2}\r\n\r\n")?);
    actual.extend(bounded.push_chunk(b"data: [DONE]")?);
    actual.extend(bounded.finish()?);
    assert_eq!(actual, expected);

    // 1-byte chunks including multi-byte UTF-8 data.
    let utf8_input = ": ping\r\nevent: delta\r\ndata: {\"t\":\"é—中🚀\"}\r\n\r\ndata: [DONE]";
    let mut ref_utf8 = SseDecoder::new();
    let mut expected_utf8 = ref_utf8.push_chunk(utf8_input);
    expected_utf8.extend(ref_utf8.finish());

    for chunk_size in [1_usize, 2, 3, 5, 7, 13, utf8_input.len()] {
        let mut sse = BoundedSse::new(1024, 4096);
        let mut got = Vec::new();
        for chunk in utf8_input.as_bytes().chunks(chunk_size) {
            got.extend(sse.push_chunk(chunk)?);
        }
        got.extend(sse.finish()?);
        assert_eq!(got, expected_utf8, "mismatch for chunk_size={chunk_size}");
    }

    Ok(())
}

#[test]
fn bounded_body_rejects_over_cap() -> Result<(), GatewayError> {
    assert_eq!(bounded_body(&[], 0)?, Vec::<u8>::new());
    assert_eq!(bounded_body(b"abcd", 4)?, b"abcd".to_vec());
    assert!(matches!(
        bounded_body(b"abcde", 4),
        Err(GatewayError::Protocol(_))
    ));
    Ok(())
}

#[test]
fn sse_empty_data_lines_over_cap_is_protocol_error() {
    // 4_097 empty `data:\n` lines fit well inside a 4 MiB byte cap (only 4_096
    // joiner newlines), yet amplify `SseDecoder::data_lines: Vec<String>` headers.
    let mut sse = BoundedSse::new(1024, 4 * 1024 * 1024);
    let mut res = Ok(Vec::new());
    for _ in 0..4_097 {
        res = sse.push_chunk(b"data:\n");
        if res.is_err() {
            break;
        }
    }
    assert!(
        matches!(res, Err(GatewayError::Protocol(_))),
        "expected Protocol error for excessive empty data: lines, got {res:?}"
    );

    // Explicit data-line limit rejects on line max + 1 and allows flush + reuse
    // past the high-water mark (256 lines).
    let mut limited = BoundedSse::with_data_line_limit(1024, 4096, 10);
    for _ in 0..10 {
        assert_eq!(limited.push_chunk(b"data:\n"), Ok(Vec::new()));
    }
    assert!(matches!(
        limited.push_chunk(b"data:\n"),
        Err(GatewayError::Protocol(_))
    ));

    let mut reusable = BoundedSse::with_data_line_limit(1024, 4096, 512);
    for _ in 0..300 {
        assert_eq!(reusable.push_chunk(b"data: a\n"), Ok(Vec::new()));
    }
    let flushed = reusable.push_chunk(b"\ndata: ok\n\n");
    assert!(matches!(flushed, Ok(ref frames) if frames.len() == 2 && frames[1].data == "ok"));
}

#[test]
fn sse_push_chunk_with_stops_immediately_on_consumer_error() {
    let chunk = b"data: f1\n\ndata: f2\n\ndata: f3\n\ndata: f4\n\ndata: f5\n\n";
    let mut sse = BoundedSse::new(1024, 4096);
    let mut seen = Vec::new();
    let res = sse.push_chunk_with(chunk, |frame| {
        seen.push(frame.data);
        if seen.len() == 2 {
            Err("stop-after-two")
        } else {
            Ok(())
        }
    });
    assert_eq!(res, Err(DecodeLoopError::Consumer("stop-after-two")));
    assert_eq!(seen, vec!["f1", "f2"]);
}
