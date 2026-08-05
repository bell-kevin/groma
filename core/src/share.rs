// SPDX-License-Identifier: AGPL-3.0-only

//! Share links: state to a URL fragment and back, entirely in Rust.
//!
//! Deliberately not `CompressionStream`. The `web-sys` binding for it sits
//! behind `--cfg=web_sys_unstable_apis`, which would put an unstable flag in
//! the build for something that fits in this file, cannot be round-trip
//! tested under `cargo test`, and would drag the round trip into a browser.
//!
//! The scheme is:
//!
//! 1. Quantise every value to a fixed precision and pack as zigzag LEB128
//!    varints, columnwise. Columnar order matters: depths delta-encode to a
//!    near-constant, and tip resistances from one sounding cluster, so
//!    grouping like with like leaves long runs of similar bytes.
//! 2. An LZSS pass over those bytes, 4096-byte window.
//! 3. base64url without padding, so the result is fragment-safe.
//!
//! The fragment never leaves the browser: it is not sent in an HTTP request.
//! That matters here, because the payload is the client's sounding.

use crate::analysis::{CptReading, SiteInputs};
use crate::error::CoreError;

/// Format magic, so a stale or foreign fragment is rejected rather than
/// silently misread.
const MAGIC: [u8; 2] = *b"Gr";
/// Payload format version.
const VERSION: u8 = 1;

/// Refuse to decode anything that would expand beyond this, so a hostile
/// fragment cannot exhaust memory.
const MAX_DECOMPRESSED: usize = 4 * 1024 * 1024;
/// Refuse more readings than any real sounding has.
const MAX_READINGS: usize = 100_000;

// --- quantisation ---------------------------------------------------------

/// Millimetres.
const DEPTH_SCALE: f64 = 1000.0;
/// Tip resistance in kPa (input is MPa).
const QC_SCALE: f64 = 1000.0;
/// Sleeve friction and pore pressure to 0.01 kPa.
const STRESS_SCALE: f64 = 100.0;
/// Accelerations to 0.0001 g.
const ACCEL_SCALE: f64 = 10_000.0;
/// Everything else to three decimals.
const GENERIC_SCALE: f64 = 1000.0;

fn quantise(value: f64, scale: f64) -> i64 {
    if !value.is_finite() {
        return 0;
    }
    (value * scale).round() as i64
}

fn dequantise(value: i64, scale: f64) -> f64 {
    (value as f64) / scale
}

// --- varints --------------------------------------------------------------

fn zigzag_encode(value: i64) -> u64 {
    ((value << 1) ^ (value >> 63)) as u64
}

fn zigzag_decode(value: u64) -> i64 {
    ((value >> 1) as i64) ^ -((value & 1) as i64)
}

fn push_varint(out: &mut Vec<u8>, mut value: u64) {
    loop {
        let byte = (value & 0x7f) as u8;
        value >>= 7;
        if value == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

fn read_varint(input: &[u8], cursor: &mut usize) -> Result<u64, CoreError> {
    let mut result = 0u64;
    let mut shift = 0u32;
    loop {
        let byte = *input.get(*cursor).ok_or(CoreError::OutOfRange {
            field: "Share link (ran off the end of the data)",
            value: *cursor as f64,
            min: 0.0,
            max: input.len() as f64,
        })?;
        *cursor += 1;
        result |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Ok(result);
        }
        shift += 7;
        if shift >= 64 {
            return Err(CoreError::OutOfRange {
                field: "Share link (malformed number)",
                value: shift.into(),
                min: 0.0,
                max: 63.0,
            });
        }
    }
}

fn push_signed(out: &mut Vec<u8>, value: i64) {
    push_varint(out, zigzag_encode(value));
}

fn read_signed(input: &[u8], cursor: &mut usize) -> Result<i64, CoreError> {
    Ok(zigzag_decode(read_varint(input, cursor)?))
}

// --- LZSS -----------------------------------------------------------------

const WINDOW: usize = 4096;
const MIN_MATCH: usize = 3;
const MAX_MATCH: usize = 18;

/// LZSS compress. Groups of eight tokens are preceded by a flag byte whose
/// bits say whether each token is a literal or a back-reference.
fn compress(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len() / 2 + 16);
    let mut position = 0usize;

    while position < input.len() {
        let group_start = out.len();
        out.push(0u8);
        let mut flags = 0u8;

        for bit in 0..8 {
            if position >= input.len() {
                break;
            }

            let window_start = position.saturating_sub(WINDOW);
            let mut best_length = 0usize;
            let mut best_offset = 0usize;
            let limit = MAX_MATCH.min(input.len() - position);

            if limit >= MIN_MATCH {
                let mut candidate = window_start;
                while candidate < position {
                    let mut length = 0usize;
                    while length < limit
                        && input.get(candidate + length) == input.get(position + length)
                    {
                        length += 1;
                    }
                    if length > best_length {
                        best_length = length;
                        best_offset = position - candidate;
                        if best_length == limit {
                            break;
                        }
                    }
                    candidate += 1;
                }
            }

            if best_length >= MIN_MATCH && best_offset > 0 && best_offset <= WINDOW {
                // Back-reference: 12 bits of offset, 4 bits of length.
                let encoded_offset = (best_offset - 1) as u16;
                let encoded_length = (best_length - MIN_MATCH) as u16;
                let packed = (encoded_offset << 4) | encoded_length;
                out.push((packed >> 8) as u8);
                out.push((packed & 0xff) as u8);
                position += best_length;
            } else {
                flags |= 1 << bit;
                if let Some(byte) = input.get(position) {
                    out.push(*byte);
                }
                position += 1;
            }
        }

        if let Some(slot) = out.get_mut(group_start) {
            *slot = flags;
        }
    }

    out
}

/// LZSS decompress, bounded so a hostile input cannot exhaust memory.
fn decompress(input: &[u8]) -> Result<Vec<u8>, CoreError> {
    let mut out: Vec<u8> = Vec::new();
    let mut cursor = 0usize;

    let malformed = |what: &'static str| CoreError::OutOfRange {
        field: what,
        value: 0.0,
        min: 0.0,
        max: 0.0,
    };

    while cursor < input.len() {
        let flags = *input
            .get(cursor)
            .ok_or_else(|| malformed("Share link (truncated)"))?;
        cursor += 1;

        for bit in 0..8 {
            if cursor >= input.len() {
                break;
            }
            if out.len() > MAX_DECOMPRESSED {
                return Err(malformed("Share link (unreasonably large)"));
            }

            if flags & (1 << bit) != 0 {
                let byte = *input
                    .get(cursor)
                    .ok_or_else(|| malformed("Share link (truncated literal)"))?;
                cursor += 1;
                out.push(byte);
            } else {
                let high = *input
                    .get(cursor)
                    .ok_or_else(|| malformed("Share link (truncated reference)"))?;
                let low = *input
                    .get(cursor + 1)
                    .ok_or_else(|| malformed("Share link (truncated reference)"))?;
                cursor += 2;
                let packed = (u16::from(high) << 8) | u16::from(low);
                let offset = ((packed >> 4) as usize) + 1;
                let length = ((packed & 0x0f) as usize) + MIN_MATCH;

                if offset > out.len() {
                    return Err(malformed("Share link (reference before the start)"));
                }
                let start = out.len() - offset;
                for step in 0..length {
                    let byte = *out
                        .get(start + step)
                        .ok_or_else(|| malformed("Share link (bad reference)"))?;
                    out.push(byte);
                }
            }
        }
    }

    Ok(out)
}

// --- base64url ------------------------------------------------------------

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

fn base64url_encode(input: &[u8]) -> String {
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let a = chunk.first().copied().unwrap_or(0);
        let b = chunk.get(1).copied().unwrap_or(0);
        let c = chunk.get(2).copied().unwrap_or(0);
        let triple = (u32::from(a) << 16) | (u32::from(b) << 8) | u32::from(c);

        let indices = [
            (triple >> 18) & 0x3f,
            (triple >> 12) & 0x3f,
            (triple >> 6) & 0x3f,
            triple & 0x3f,
        ];
        let emit = chunk.len() + 1;
        for index in indices.iter().take(emit) {
            if let Some(ch) = ALPHABET.get(*index as usize) {
                out.push(char::from(*ch));
            }
        }
    }
    out
}

fn base64url_decode(input: &str) -> Result<Vec<u8>, CoreError> {
    let invalid = CoreError::OutOfRange {
        field: "Share link (not valid base64url)",
        value: 0.0,
        min: 0.0,
        max: 0.0,
    };

    let mut values = Vec::with_capacity(input.len());
    for ch in input.chars() {
        let byte = match ch {
            'A'..='Z' => (ch as u8) - b'A',
            'a'..='z' => (ch as u8) - b'a' + 26,
            '0'..='9' => (ch as u8) - b'0' + 52,
            '-' => 62,
            '_' => 63,
            '=' => continue,
            _ => return Err(invalid),
        };
        values.push(byte);
    }

    let mut out = Vec::with_capacity(values.len() * 3 / 4);
    for chunk in values.chunks(4) {
        if chunk.len() == 1 {
            return Err(invalid);
        }
        let mut triple = 0u32;
        for (index, value) in chunk.iter().enumerate() {
            triple |= u32::from(*value) << (18 - 6 * index);
        }
        let byte_count = chunk.len() - 1;
        for index in 0..byte_count {
            out.push(((triple >> (16 - 8 * index)) & 0xff) as u8);
        }
    }
    Ok(out)
}

// --- state ----------------------------------------------------------------

/// Everything a share link carries.
#[derive(Debug, Clone, PartialEq)]
pub struct ShareState {
    /// Site and earthquake inputs.
    pub inputs: SiteInputs,
    /// The sounding.
    pub readings: Vec<CptReading>,
}

fn pack(state: &ShareState) -> Vec<u8> {
    let mut out = Vec::with_capacity(state.readings.len() * 6 + 32);
    out.push(VERSION);

    let inputs = &state.inputs;
    push_signed(&mut out, quantise(inputs.water_table_m, GENERIC_SCALE));
    push_signed(&mut out, quantise(inputs.a_max_g, ACCEL_SCALE));
    push_signed(&mut out, quantise(inputs.magnitude, STRESS_SCALE));
    push_signed(
        &mut out,
        quantise(inputs.unit_weight_above_kn_m3, STRESS_SCALE),
    );
    push_signed(
        &mut out,
        quantise(inputs.unit_weight_below_kn_m3, STRESS_SCALE),
    );
    push_signed(&mut out, quantise(inputs.c_fc, GENERIC_SCALE));
    push_signed(&mut out, quantise(inputs.ic_cutoff, GENERIC_SCALE));
    push_signed(&mut out, quantise(inputs.net_area_ratio, GENERIC_SCALE));

    push_varint(&mut out, state.readings.len() as u64);

    // Pore pressure presence is per reading, not per sounding: the parser
    // accepts a file where some rows carry u2 and others do not, so a single
    // flag would silently invent readings on the way back. One bit each,
    // which the LZSS pass collapses to nothing when it is uniform.
    let has_any_u2 = state.readings.iter().any(|r| r.u2_kpa.is_some());
    out.push(u8::from(has_any_u2));
    if has_any_u2 {
        let mut mask = 0u8;
        for (index, reading) in state.readings.iter().enumerate() {
            if reading.u2_kpa.is_some() {
                mask |= 1 << (index % 8);
            }
            if index % 8 == 7 {
                out.push(mask);
                mask = 0;
            }
        }
        if !state.readings.len().is_multiple_of(8) {
            out.push(mask);
        }
    }

    // Columnar. Depths delta-encode to a near-constant; the other columns
    // vary smoothly, so like bytes end up adjacent and the LZSS pass has
    // something to find.
    let mut previous_depth = 0i64;
    for reading in &state.readings {
        let depth = quantise(reading.depth_m, DEPTH_SCALE);
        push_signed(&mut out, depth - previous_depth);
        previous_depth = depth;
    }
    let mut previous_qc = 0i64;
    for reading in &state.readings {
        let qc = quantise(reading.qc_mpa, QC_SCALE);
        push_signed(&mut out, qc - previous_qc);
        previous_qc = qc;
    }
    let mut previous_fs = 0i64;
    for reading in &state.readings {
        let fs = quantise(reading.fs_kpa, STRESS_SCALE);
        push_signed(&mut out, fs - previous_fs);
        previous_fs = fs;
    }
    if has_any_u2 {
        let mut previous_u2 = 0i64;
        for reading in &state.readings {
            if let Some(value) = reading.u2_kpa {
                let u2 = quantise(value, STRESS_SCALE);
                push_signed(&mut out, u2 - previous_u2);
                previous_u2 = u2;
            }
        }
    }

    out
}

fn unpack(bytes: &[u8]) -> Result<ShareState, CoreError> {
    let mut cursor = 0usize;
    let version = *bytes.get(cursor).ok_or(CoreError::OutOfRange {
        field: "Share link (empty)",
        value: 0.0,
        min: 1.0,
        max: 1.0,
    })?;
    cursor += 1;
    if version != VERSION {
        return Err(CoreError::OutOfRange {
            field: "Share link version (this link was made by a different version of Groma)",
            value: f64::from(version),
            min: f64::from(VERSION),
            max: f64::from(VERSION),
        });
    }

    let inputs = SiteInputs {
        water_table_m: dequantise(read_signed(bytes, &mut cursor)?, GENERIC_SCALE),
        a_max_g: dequantise(read_signed(bytes, &mut cursor)?, ACCEL_SCALE),
        magnitude: dequantise(read_signed(bytes, &mut cursor)?, STRESS_SCALE),
        unit_weight_above_kn_m3: dequantise(read_signed(bytes, &mut cursor)?, STRESS_SCALE),
        unit_weight_below_kn_m3: dequantise(read_signed(bytes, &mut cursor)?, STRESS_SCALE),
        c_fc: dequantise(read_signed(bytes, &mut cursor)?, GENERIC_SCALE),
        ic_cutoff: dequantise(read_signed(bytes, &mut cursor)?, GENERIC_SCALE),
        net_area_ratio: dequantise(read_signed(bytes, &mut cursor)?, GENERIC_SCALE),
    };

    let count = read_varint(bytes, &mut cursor)? as usize;
    if count > MAX_READINGS {
        return Err(CoreError::OutOfRange {
            field: "Share link (implausible number of readings)",
            value: count as f64,
            min: 0.0,
            max: MAX_READINGS as f64,
        });
    }
    let has_any_u2 = *bytes.get(cursor).ok_or(CoreError::OutOfRange {
        field: "Share link (truncated)",
        value: cursor as f64,
        min: 0.0,
        max: bytes.len() as f64,
    })? != 0;
    cursor += 1;

    let mut present = vec![false; count];
    if has_any_u2 {
        let mask_bytes = count.div_ceil(8);
        for byte_index in 0..mask_bytes {
            let mask = *bytes.get(cursor).ok_or(CoreError::OutOfRange {
                field: "Share link (truncated pore pressure mask)",
                value: cursor as f64,
                min: 0.0,
                max: bytes.len() as f64,
            })?;
            cursor += 1;
            for bit in 0..8 {
                let index = byte_index * 8 + bit;
                if index < count {
                    if let Some(slot) = present.get_mut(index) {
                        *slot = mask & (1 << bit) != 0;
                    }
                }
            }
        }
    }

    let mut depths = Vec::with_capacity(count);
    let mut running = 0i64;
    for _ in 0..count {
        running += read_signed(bytes, &mut cursor)?;
        depths.push(dequantise(running, DEPTH_SCALE));
    }
    let mut qcs = Vec::with_capacity(count);
    running = 0;
    for _ in 0..count {
        running += read_signed(bytes, &mut cursor)?;
        qcs.push(dequantise(running, QC_SCALE));
    }
    let mut fss = Vec::with_capacity(count);
    running = 0;
    for _ in 0..count {
        running += read_signed(bytes, &mut cursor)?;
        fss.push(dequantise(running, STRESS_SCALE));
    }
    let mut u2s: Vec<Option<f64>> = Vec::with_capacity(count);
    if has_any_u2 {
        running = 0;
        for index in 0..count {
            if present.get(index).copied().unwrap_or(false) {
                running += read_signed(bytes, &mut cursor)?;
                u2s.push(Some(dequantise(running, STRESS_SCALE)));
            } else {
                u2s.push(None);
            }
        }
    } else {
        u2s.resize(count, None);
    }

    let mut readings = Vec::with_capacity(count);
    for index in 0..count {
        readings.push(CptReading {
            depth_m: depths.get(index).copied().unwrap_or(0.0),
            qc_mpa: qcs.get(index).copied().unwrap_or(0.0),
            fs_kpa: fss.get(index).copied().unwrap_or(0.0),
            u2_kpa: u2s.get(index).copied().flatten(),
        });
    }

    Ok(ShareState { inputs, readings })
}

/// Encode state to a URL-fragment-safe string.
#[must_use]
pub fn encode(state: &ShareState) -> String {
    let packed = pack(state);
    let compressed = compress(&packed);
    let mut framed = Vec::with_capacity(compressed.len() + 2);
    framed.extend_from_slice(&MAGIC);
    framed.extend_from_slice(&compressed);
    base64url_encode(&framed)
}

/// Decode a URL fragment back to state.
///
/// # Errors
///
/// Returns [`CoreError::OutOfRange`] naming the problem if the fragment is
/// not valid base64url, does not carry the expected magic, was written by a
/// different format version, or is truncated or otherwise malformed.
pub fn decode(fragment: &str) -> Result<ShareState, CoreError> {
    let trimmed = fragment.trim_start_matches('#').trim();
    if trimmed.is_empty() {
        return Err(CoreError::OutOfRange {
            field: "Share link (empty)",
            value: 0.0,
            min: 1.0,
            max: f64::INFINITY,
        });
    }
    let framed = base64url_decode(trimmed)?;
    if framed.len() < 2 || framed.first() != MAGIC.first() || framed.get(1) != MAGIC.get(1) {
        return Err(CoreError::OutOfRange {
            field: "Share link (not a Groma link)",
            value: 0.0,
            min: 0.0,
            max: 0.0,
        });
    }
    let compressed = framed.get(2..).unwrap_or_default();
    let packed = decompress(compressed)?;
    unpack(&packed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(count: usize) -> ShareState {
        ShareState {
            inputs: SiteInputs {
                water_table_m: 2.4,
                a_max_g: 0.37,
                magnitude: 7.1,
                unit_weight_above_kn_m3: 17.5,
                unit_weight_below_kn_m3: 19.8,
                c_fc: -0.29,
                ic_cutoff: 2.55,
                net_area_ratio: 0.8,
            },
            readings: (1..=count)
                .map(|i| CptReading {
                    depth_m: (i as f64) * 0.02,
                    qc_mpa: 3.0 + ((i % 17) as f64) * 0.1,
                    fs_kpa: 25.0 + ((i % 11) as f64) * 0.5,
                    u2_kpa: Some((i as f64) * 0.3),
                })
                .collect(),
        }
    }

    fn assert_round_trip(original: &ShareState) {
        let encoded = encode(original);
        let decoded = decode(&encoded).expect("decode should succeed");

        assert_eq!(decoded.readings.len(), original.readings.len());
        let i = &original.inputs;
        let o = &decoded.inputs;
        assert!((o.water_table_m - i.water_table_m).abs() < 1e-3);
        assert!((o.a_max_g - i.a_max_g).abs() < 1e-4);
        assert!((o.magnitude - i.magnitude).abs() < 1e-2);
        assert!((o.c_fc - i.c_fc).abs() < 1e-3);
        assert!((o.ic_cutoff - i.ic_cutoff).abs() < 1e-3);

        for (a, b) in original.readings.iter().zip(decoded.readings.iter()) {
            assert!((a.depth_m - b.depth_m).abs() < 1e-3, "depth drifted");
            assert!((a.qc_mpa - b.qc_mpa).abs() < 1e-3, "qc drifted");
            assert!((a.fs_kpa - b.fs_kpa).abs() < 1e-2, "fs drifted");
            match (a.u2_kpa, b.u2_kpa) {
                (Some(x), Some(y)) => assert!((x - y).abs() < 1e-2),
                (None, None) => {}
                _ => panic!("u2 presence changed"),
            }
        }
    }

    // --- primitives ---

    #[test]
    fn zigzag_round_trips_across_the_range() {
        for value in [0i64, 1, -1, 2, -2, 127, -128, i64::MAX, i64::MIN, 1_000_000] {
            assert_eq!(zigzag_decode(zigzag_encode(value)), value);
        }
    }

    #[test]
    fn varints_round_trip() {
        let mut buffer = Vec::new();
        let values = [0u64, 1, 127, 128, 300, 16_384, u64::MAX];
        for v in values {
            push_varint(&mut buffer, v);
        }
        let mut cursor = 0usize;
        for expected in values {
            assert_eq!(read_varint(&buffer, &mut cursor).unwrap(), expected);
        }
        assert_eq!(cursor, buffer.len());
    }

    #[test]
    fn a_truncated_varint_is_an_error_not_a_panic() {
        let mut cursor = 0usize;
        assert!(read_varint(&[0x80, 0x80], &mut cursor).is_err());
        let mut cursor = 0usize;
        assert!(read_varint(&[], &mut cursor).is_err());
    }

    #[test]
    fn base64url_round_trips_every_length_remainder() {
        for length in 0..=32 {
            let data: Vec<u8> = (0..length).map(|i| (i * 7 % 251) as u8).collect();
            let encoded = base64url_encode(&data);
            assert!(
                !encoded.contains('+') && !encoded.contains('/') && !encoded.contains('='),
                "not URL-safe: {encoded}"
            );
            assert_eq!(base64url_decode(&encoded).unwrap(), data);
        }
    }

    #[test]
    fn base64url_rejects_rubbish() {
        assert!(base64url_decode("not valid!").is_err());
        assert!(base64url_decode("A").is_err());
    }

    #[test]
    fn lzss_round_trips_including_pathological_inputs() {
        let cases: Vec<Vec<u8>> = vec![
            Vec::new(),
            vec![0u8],
            vec![7u8; 1],
            vec![0u8; 5000],
            (0..=255u8).collect(),
            b"abcabcabcabcabcabcabcabcabcabc".to_vec(),
            (0..3000).map(|i| (i % 7) as u8).collect(),
        ];
        for case in cases {
            let compressed = compress(&case);
            let decompressed = decompress(&compressed).expect("decompress");
            assert_eq!(
                decompressed,
                case,
                "round trip failed for {} bytes",
                case.len()
            );
        }
    }

    #[test]
    fn lzss_actually_compresses_repetitive_data() {
        let repetitive = vec![42u8; 4000];
        let compressed = compress(&repetitive);
        assert!(
            compressed.len() < repetitive.len() / 4,
            "4000 identical bytes compressed to {} bytes",
            compressed.len()
        );
    }

    #[test]
    fn decompress_rejects_a_reference_before_the_start() {
        // Flag byte says "back-reference", but there is no history yet.
        assert!(decompress(&[0x00, 0xff, 0xff]).is_err());
    }

    // --- whole round trip ---

    #[test]
    fn state_round_trips() {
        assert_round_trip(&state(1));
        assert_round_trip(&state(20));
        assert_round_trip(&state(500));
    }

    #[test]
    fn state_without_pore_pressure_round_trips() {
        let mut s = state(30);
        for r in &mut s.readings {
            r.u2_kpa = None;
        }
        assert_round_trip(&s);
    }

    #[test]
    fn a_realistic_sounding_produces_a_usable_link_length() {
        // 20 m at 2 cm spacing is a real sounding: 1000 readings.
        let s = state(1000);
        let encoded = encode(&s);
        assert!(
            encoded.len() < 8000,
            "1000-reading link is {} characters, too long for a URL",
            encoded.len()
        );
        // And it must still round-trip at that size.
        assert_round_trip(&s);
    }

    #[test]
    fn columnar_packing_beats_the_naive_size() {
        let s = state(1000);
        let encoded = encode(&s);
        // Four f64 per reading would be 32 bytes, then base64's 4/3 overhead.
        let naive = s.readings.len() * 32 * 4 / 3;
        assert!(
            encoded.len() < naive / 4,
            "{} characters against a naive {naive}",
            encoded.len()
        );
    }

    // --- hostile and degenerate input ---

    #[test]
    fn malformed_fragments_produce_typed_errors_not_panics() {
        for fragment in [
            "",
            "#",
            "   ",
            "!!!!",
            "AAAA",              // valid base64url, wrong magic
            "R3I",               // right-ish prefix, truncated
            "A",                 // impossible base64 length
            &"A".repeat(10_000), // long but meaningless
        ] {
            let result = decode(fragment);
            assert!(result.is_err(), "expected an error for {fragment:?}");
        }
    }

    #[test]
    fn a_fragment_from_a_future_version_is_rejected_by_name() {
        let mut packed = pack(&state(3));
        if let Some(slot) = packed.first_mut() {
            *slot = VERSION + 1;
        }
        let compressed = compress(&packed);
        let mut framed = MAGIC.to_vec();
        framed.extend_from_slice(&compressed);
        let fragment = base64url_encode(&framed);

        match decode(&fragment) {
            Err(CoreError::OutOfRange { field, .. }) => {
                assert!(field.contains("version"), "unhelpful message: {field}");
            }
            other => panic!("expected a version error, got {other:?}"),
        }
    }

    #[test]
    fn a_leading_hash_is_tolerated() {
        let s = state(5);
        let encoded = encode(&s);
        assert!(decode(&format!("#{encoded}")).is_ok());
    }

    #[test]
    fn truncating_a_valid_link_never_panics() {
        let encoded = encode(&state(50));
        for cut in 0..encoded.len() {
            let truncated = encoded.get(..cut).unwrap_or_default();
            // Whatever this returns, it must not panic.
            let _ = decode(truncated);
        }
    }

    #[test]
    fn corrupting_a_valid_link_never_panics() {
        let encoded = encode(&state(40));
        let bytes: Vec<char> = encoded.chars().collect();
        for index in (0..bytes.len()).step_by(7) {
            let mut mutated = bytes.clone();
            if let Some(slot) = mutated.get_mut(index) {
                *slot = if *slot == 'A' { 'B' } else { 'A' };
            }
            let candidate: String = mutated.into_iter().collect();
            let _ = decode(&candidate);
        }
    }

    #[test]
    fn non_finite_inputs_quantise_to_zero_rather_than_overflowing() {
        let mut s = state(3);
        s.inputs.a_max_g = f64::NAN;
        if let Some(first) = s.readings.first_mut() {
            first.qc_mpa = f64::INFINITY;
        }
        // Must produce something decodable rather than panicking or
        // producing a garbage-length varint.
        let encoded = encode(&s);
        assert!(decode(&encoded).is_ok());
    }
}
