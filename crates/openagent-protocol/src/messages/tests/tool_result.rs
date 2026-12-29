use crate::messages::{
    MAX_TOOL_RESULT_DECODED_IMAGE_BYTES, MAX_TOOL_RESULT_IMAGES, MAX_TOOL_RESULT_PARTS,
    MAX_TOOL_RESULT_TEXT_BYTES, MAX_TOOL_RESULT_WIRE_BYTES_PER_TURN,
    OMITTED_IMAGE_TOOL_RESULT_PLACEHOLDER, ToolResultBlock, ToolResultContent, ToolResultPart,
};

/// Encodes arbitrary bytes into canonical RFC 4648 base64 (test helper, zero deps).
fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0];
        let b1 = chunk.get(1).copied().unwrap_or(0);
        let b2 = chunk.get(2).copied().unwrap_or(0);
        let n = (u32::from(b0) << 16) | (u32::from(b1) << 8) | u32::from(b2);
        out.push(TABLE[((n >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

#[test]
fn tool_result_content_strict_serde_accepts_legacy_string_and_rejects_empty_array()
-> Result<(), Box<dyn std::error::Error>> {
    // Legacy string round-trips as bare JSON string.
    let legacy = ToolResultBlock::new("call_1", "plain output");
    let serialized = serde_json::to_value(&legacy)?;
    assert_eq!(serialized["content"], serde_json::json!("plain output"));
    let parsed: ToolResultBlock = serde_json::from_value(serialized)?;
    assert_eq!(
        parsed.content,
        ToolResultContent::Text("plain output".to_owned())
    );

    // Valid multimodal array serializes and round-trips without leaking base64 in as_text().
    let img_b64 = encode_base64(b"png-bytes-test");
    let multi_json = serde_json::json!({
        "toolCallId": "call_2",
        "content": [
            { "type": "text", "text": "screenshot captured" },
            { "type": "image", "media_type": "image/png", "data": img_b64 }
        ]
    });
    let multi: ToolResultBlock = serde_json::from_value(multi_json)?;
    assert!(multi.validate().is_ok());
    let text_view = multi.content.as_text();
    assert!(text_view.contains("screenshot captured"));
    assert!(text_view.contains(OMITTED_IMAGE_TOOL_RESULT_PLACEHOLDER));
    assert!(!text_view.contains(&img_b64));

    // Empty array MUST be rejected.
    let empty = serde_json::json!([]);
    assert!(
        serde_json::from_value::<ToolResultContent>(empty).is_err(),
        "empty ToolResultContent array must be rejected"
    );

    // SVG MIME MUST be rejected.
    let svg = serde_json::json!([{
        "type": "image",
        "media_type": "image/svg+xml",
        "data": encode_base64(b"<svg/>")
    }]);
    assert!(
        serde_json::from_value::<ToolResultContent>(svg).is_err(),
        "image/svg+xml must be rejected"
    );

    // Remote URL field MUST be rejected.
    let remote = serde_json::json!([{
        "type": "image",
        "media_type": "image/png",
        "data": img_b64,
        "url": "https://evil.example/a.png"
    }]);
    assert!(
        serde_json::from_value::<ToolResultContent>(remote).is_err(),
        "remote url field on ToolResultPart::Image must be rejected"
    );

    // Duplicate key MUST be rejected.
    let dup = format!(
        r#"[{{"type":"image","media_type":"image/png","data":"{img_b64}","data":"{img_b64}"}}]"#
    );
    assert!(
        serde_json::from_str::<ToolResultContent>(&dup).is_err(),
        "duplicate key on ToolResultPart::Image must be rejected"
    );

    // Invalid base64 (whitespace / bad padding) MUST be rejected.
    let bad_b64 = serde_json::json!([{
        "type": "image",
        "media_type": "image/png",
        "data": "not valid!!"
    }]);
    assert!(
        serde_json::from_value::<ToolResultContent>(bad_b64).is_err(),
        "invalid base64 must be rejected"
    );

    Ok(())
}

#[test]
fn multimodal_caps_allow_4x1mib_decoded_within_6mib_wire_and_reject_over_cap() {
    let one_mib = vec![0xABu8; MAX_TOOL_RESULT_DECODED_IMAGE_BYTES];
    let one_mib_b64 = encode_base64(&one_mib);
    assert!(
        one_mib_b64.len() * MAX_TOOL_RESULT_IMAGES <= MAX_TOOL_RESULT_WIRE_BYTES_PER_TURN,
        "4 x 1 MiB decoded must fit within 6 MiB base64 wire cap"
    );

    // 4 x 1 MiB images in one ToolResultBlock MUST pass validate().
    let four_images: Vec<ToolResultPart> = (0..MAX_TOOL_RESULT_IMAGES)
        .map(|_| ToolResultPart::Image {
            media_type: "image/png".to_owned(),
            data: one_mib_b64.clone(),
        })
        .collect();
    let ok_block = ToolResultBlock::new("call_4img", ToolResultContent::Blocks(four_images));
    assert_eq!(ok_block.validate(), Ok(()));

    // 5 images MUST be rejected.
    let five_images: Vec<ToolResultPart> = (0..=MAX_TOOL_RESULT_IMAGES)
        .map(|_| ToolResultPart::Image {
            media_type: "image/png".to_owned(),
            data: encode_base64(b"tiny"),
        })
        .collect();
    assert!(
        ToolResultBlock::new("call_5img", ToolResultContent::Blocks(five_images))
            .validate()
            .is_err(),
        "5 images must exceed MAX_TOOL_RESULT_IMAGES"
    );

    // 1 MiB + 1 byte decoded image MUST be rejected.
    let over_one_mib = vec![0xCDu8; MAX_TOOL_RESULT_DECODED_IMAGE_BYTES + 1];
    let over_img_block = ToolResultBlock::new(
        "call_big",
        ToolResultContent::Blocks(vec![ToolResultPart::Image {
            media_type: "image/jpeg".to_owned(),
            data: encode_base64(&over_one_mib),
        }]),
    );
    assert!(
        over_img_block.validate().is_err(),
        "image > 1 MiB decoded must be rejected"
    );

    // 17 text parts MUST be rejected.
    let too_many_parts: Vec<ToolResultPart> = (0..=MAX_TOOL_RESULT_PARTS)
        .map(|i| ToolResultPart::Text {
            text: format!("p{i}"),
        })
        .collect();
    assert!(
        ToolResultBlock::new("call_parts", ToolResultContent::Blocks(too_many_parts))
            .validate()
            .is_err(),
        "17 parts must exceed MAX_TOOL_RESULT_PARTS"
    );

    // Text > 256 KiB MUST be rejected independently of image bytes.
    let over_text = "x".repeat(MAX_TOOL_RESULT_TEXT_BYTES + 1);
    assert!(
        ToolResultBlock::new(
            "call_text",
            ToolResultContent::Blocks(vec![ToolResultPart::Text { text: over_text }])
        )
        .validate()
        .is_err(),
        "text > 256 KiB must be rejected"
    );
}
