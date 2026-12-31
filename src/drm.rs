// language: Rust, file: src/drm.rs, target: PixelPlayer PC (Windows 11)
// Widevine L3 license exchange + AES-CTR fMP4 decryption for SoundCloud `ctr-encrypted-hls` streams.
// The license flow mirrors a Chrome Widevine CDM: sign a LicenseRequest (RSA-PSS/SHA-1) with the
// device key, unwrap the session key (RSA-OAEP/SHA-1), derive the license key (AES-CMAC) and
// decrypt the content key containers (AES-CBC). Segments are CENC `cenc`/CTR: every sample carries
// its own 16-byte IV in `senc`, and the sample bytes are XORed with AES-128-CTR keystream.

use aes::cipher::generic_array::GenericArray;
use aes::cipher::{BlockDecrypt, BlockEncrypt, KeyInit};
use aes::Aes128;
use cmac::{Cmac, Mac};
use rand::rngs::OsRng;
use rand::RngCore;
use rsa::oaep::DecryptingKey as OaepDecryptingKey;
use rsa::pkcs1::DecodeRsaPrivateKey;
use rsa::pss::SigningKey as PssSigningKey;
use rsa::signature::{RandomizedSigner, SignatureEncoding};
use rsa::traits::Decryptor;
use rsa::RsaPrivateKey;
use sha1::Sha1;
use sha2::{Digest, Sha256};
use std::sync::OnceLock;

/// Widevine system id (`edef8ba9-79d6-4ace-a3c8-27dcd51d21ed`).
pub const WIDEVINE_SYSTEM_ID: [u8; 16] = [
    0xed, 0xef, 0x8b, 0xa9, 0x79, 0xd6, 0x4a, 0xce, 0xa3, 0xc8, 0x27, 0xdc, 0xd5, 0x1d, 0x21, 0xed,
];

/// Public L3 Widevine device credentials (PKCS#1 RSA private key + serialized ClientIdentification).
/// The license server hands out real content keys to this device; if it ever stops doing so the
/// SoundCloud download simply falls back to its error path.
const WVD_PRIVATE_KEY_PEM: &[u8] = include_bytes!("../assets/wvd/sm935f.key");
const WVD_CLIENT_ID: &[u8] = include_bytes!("../assets/wvd/sm935f.cid");

struct Device {
    key: RsaPrivateKey,
    client_id: &'static [u8],
}

fn device() -> Result<&'static Device, String> {
    static DEVICE: OnceLock<Result<Device, String>> = OnceLock::new();
    DEVICE
        .get_or_init(|| {
            let pem = std::str::from_utf8(WVD_PRIVATE_KEY_PEM)
                .map_err(|e| format!("device key is not UTF-8: {e}"))?;
            let key = RsaPrivateKey::from_pkcs1_pem(pem.trim())
                .map_err(|e| format!("device key is invalid: {e}"))?;
            Ok(Device {
                key,
                client_id: WVD_CLIENT_ID,
            })
        })
        .as_ref()
        .map_err(Clone::clone)
}

/// One CONTENT key from a Widevine license.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContentKey {
    pub kid: [u8; 16],
    pub key: [u8; 16],
}

// ───────────────────────────── protobuf wire helpers ─────────────────────────────

#[derive(Clone, Copy, Debug)]
enum PbValue<'a> {
    Varint(u64),
    Bytes(&'a [u8]),
    Skip,
}

fn read_varint(buf: &[u8], pos: &mut usize) -> Result<u64, String> {
    let mut out = 0u64;
    let mut shift = 0u32;
    loop {
        let b = *buf
            .get(*pos)
            .ok_or_else(|| "truncated protobuf varint".to_owned())?;
        *pos += 1;
        out |= ((b & 0x7f) as u64) << shift;
        if b & 0x80 == 0 {
            return Ok(out);
        }
        shift += 7;
        if shift >= 64 {
            return Err("protobuf varint is too long".to_owned());
        }
    }
}

fn write_varint(out: &mut Vec<u8>, mut v: u64) {
    loop {
        if v < 0x80 {
            out.push(v as u8);
            return;
        }
        out.push(((v as u8) & 0x7f) | 0x80);
        v >>= 7;
    }
}

fn pb_varint(out: &mut Vec<u8>, field: u32, v: u64) {
    write_varint(out, ((field as u64) << 3) | 0);
    write_varint(out, v);
}

fn pb_bytes(out: &mut Vec<u8>, field: u32, bytes: &[u8]) {
    write_varint(out, ((field as u64) << 3) | 2);
    write_varint(out, bytes.len() as u64);
    out.extend_from_slice(bytes);
}

fn parse_pb(buf: &[u8]) -> Result<Vec<(u32, PbValue<'_>)>, String> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos < buf.len() {
        let tag = read_varint(buf, &mut pos)?;
        let field = (tag >> 3) as u32;
        let wire = (tag & 7) as u8;
        let val = match wire {
            0 => PbValue::Varint(read_varint(buf, &mut pos)?),
            1 => {
                pos += 8;
                PbValue::Skip
            }
            2 => {
                let len = read_varint(buf, &mut pos)? as usize;
                let end = pos
                    .checked_add(len)
                    .filter(|e| *e <= buf.len())
                    .ok_or_else(|| "truncated protobuf field".to_owned())?;
                let s = &buf[pos..end];
                pos = end;
                PbValue::Bytes(s)
            }
            5 => {
                pos += 4;
                PbValue::Skip
            }
            _ => return Err(format!("unsupported protobuf wire type {wire}")),
        };
        if pos > buf.len() {
            return Err("truncated protobuf field".to_owned());
        }
        out.push((field, val));
    }
    Ok(out)
}

fn pb_get_bytes<'a>(fields: &[(u32, PbValue<'a>)], field: u32) -> Option<&'a [u8]> {
    fields.iter().find_map(|(f, v)| match (*f == field, v) {
        (true, PbValue::Bytes(b)) => Some(*b),
        _ => None,
    })
}

fn pb_get_varint(fields: &[(u32, PbValue<'_>)], field: u32) -> Option<u64> {
    fields.iter().find_map(|(f, v)| match (*f == field, v) {
        (true, PbValue::Varint(n)) => Some(*n),
        _ => None,
    })
}

// ───────────────────────────── crypto primitives ─────────────────────────────

fn aes_cmac(key: &[u8], data: &[u8]) -> Result<[u8; 16], String> {
    let mut mac = <Cmac<Aes128> as Mac>::new_from_slice(key)
        .map_err(|e| format!("invalid CMAC key: {e}"))?;
    mac.update(data);
    let tag = mac.finalize().into_bytes();
    let mut out = [0u8; 16];
    out.copy_from_slice(&tag);
    Ok(out)
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut block = [0u8; 64];
    if key.len() > 64 {
        block[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut inner_pad = [0x36u8; 64];
    let mut outer_pad = [0x5cu8; 64];
    for i in 0..64 {
        inner_pad[i] ^= block[i];
        outer_pad[i] ^= block[i];
    }
    let mut inner = Sha256::new();
    inner.update(inner_pad);
    inner.update(data);
    let inner_hash = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(outer_pad);
    outer.update(inner_hash);
    outer.finalize().into()
}

fn aes_cbc_decrypt(key: &[u8; 16], iv: &[u8; 16], data: &[u8]) -> Result<Vec<u8>, String> {
    if data.is_empty() || data.len() % 16 != 0 {
        return Err("invalid AES-CBC payload length".to_owned());
    }
    let cipher = Aes128::new(GenericArray::from_slice(key));
    let mut prev = *iv;
    let mut out = Vec::with_capacity(data.len());
    for chunk in data.chunks_exact(16) {
        let mut block = GenericArray::clone_from_slice(chunk);
        cipher.decrypt_block(&mut block);
        for i in 0..16 {
            block[i] ^= prev[i];
        }
        out.extend_from_slice(&block);
        prev.copy_from_slice(chunk);
    }
    let pad = *out.last().unwrap() as usize;
    if pad == 0 || pad > 16 || pad > out.len() || out[out.len() - pad..].iter().any(|b| *b as usize != pad) {
        return Err("invalid AES-CBC padding".to_owned());
    }
    out.truncate(out.len() - pad);
    Ok(out)
}

/// AES-128-CTR: the whole 16-byte IV is the initial counter block (big-endian increment).
fn aes_ctr_xor(key: &[u8; 16], iv: &[u8; 16], data: &mut [u8]) {
    let cipher = Aes128::new(GenericArray::from_slice(key));
    let mut counter = u128::from_be_bytes(*iv);
    for chunk in data.chunks_mut(16) {
        let mut keystream = GenericArray::clone_from_slice(&counter.to_be_bytes());
        cipher.encrypt_block(&mut keystream);
        for (b, k) in chunk.iter_mut().zip(keystream.iter()) {
            *b ^= *k;
        }
        counter = counter.wrapping_add(1);
    }
}

fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

// ───────────────────────────── Widevine license flow ─────────────────────────────

/// Extract the Widevine `init_data` (WidevineCencHeader bytes) from a version 0/1 `pssh` box.
pub fn pssh_init_data(pssh_box: &[u8]) -> Result<Vec<u8>, String> {
    if pssh_box.len() < 32 || &pssh_box[4..8] != b"pssh" {
        return Err("not a pssh box".to_owned());
    }
    let box_size = u32::from_be_bytes(pssh_box[0..4].try_into().unwrap()) as usize;
    if box_size < 32 || box_size > pssh_box.len() {
        return Err("truncated pssh box".to_owned());
    }
    if pssh_box[12..28] != WIDEVINE_SYSTEM_ID {
        return Err("pssh box is not Widevine".to_owned());
    }
    let version = pssh_box[8];
    let mut pos = 28usize;
    if version > 0 {
        let count_bytes = pssh_box
            .get(pos..pos + 4)
            .ok_or_else(|| "truncated pssh key ids".to_owned())?;
        let count = u32::from_be_bytes(count_bytes.try_into().unwrap()) as usize;
        pos += 4 + count * 16;
    }
    let len_bytes = pssh_box
        .get(pos..pos + 4)
        .ok_or_else(|| "truncated pssh data length".to_owned())?;
    let len = u32::from_be_bytes(len_bytes.try_into().unwrap()) as usize;
    let data = pssh_box
        .get(pos + 4..pos + 4 + len)
        .ok_or_else(|| "truncated pssh data".to_owned())?;
    Ok(data.to_vec())
}

/// Build a signed `LicenseRequest` for the given Widevine PSSH init data.
/// Returns `(SignedMessage bytes to POST, LicenseRequest msg bytes used as key-derivation context)`.
pub fn license_challenge(init_data: &[u8]) -> Result<(Vec<u8>, Vec<u8>), String> {
    let dev = device()?;
    let mut rng = OsRng;
    let mut request_id = [0u8; 16];
    rng.fill_bytes(&mut request_id);
    let key_control_nonce = rng.next_u32() % 0x7fff_ffff + 1;

    // LicenseRequest.ContentIdentification.WidevinePsshData
    let mut pssh_data = Vec::new();
    pb_bytes(&mut pssh_data, 1, init_data);
    pb_varint(&mut pssh_data, 2, 1); // LicenseType.STREAMING
    pb_bytes(&mut pssh_data, 3, &request_id);
    let mut content_id = Vec::new();
    pb_bytes(&mut content_id, 1, &pssh_data);

    let mut request = Vec::new();
    pb_bytes(&mut request, 1, dev.client_id); // client_id (ClientIdentification)
    pb_bytes(&mut request, 2, &content_id);
    pb_varint(&mut request, 3, 1); // RequestType.NEW
    pb_varint(&mut request, 4, now_unix());
    pb_varint(&mut request, 6, 21); // ProtocolVersion.VERSION_2_1
    pb_varint(&mut request, 7, key_control_nonce as u64);

    let signer = PssSigningKey::<Sha1>::new(dev.key.clone());
    let signature = signer
        .try_sign_with_rng(&mut rng, &request)
        .map_err(|e| format!("license request signing failed: {e}"))?
        .to_bytes();

    let mut signed = Vec::new();
    pb_varint(&mut signed, 1, 1); // SignedMessage.MessageType.LICENSE_REQUEST
    pb_bytes(&mut signed, 2, &request);
    pb_bytes(&mut signed, 3, &signature);
    Ok((signed, request))
}

fn derive_context(request_msg: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let mut enc = Vec::with_capacity(11 + request_msg.len() + 4);
    enc.extend_from_slice(b"ENCRYPTION\0");
    enc.extend_from_slice(request_msg);
    enc.extend_from_slice(&(16u32 * 8).to_be_bytes());
    let mut mac = Vec::with_capacity(15 + request_msg.len() + 4);
    mac.extend_from_slice(b"AUTHENTICATION\0");
    mac.extend_from_slice(request_msg);
    mac.extend_from_slice(&(32u32 * 8 * 2).to_be_bytes());
    (enc, mac)
}

/// Parse a `SignedMessage` license response and return the decrypted CONTENT keys.
pub fn parse_license(response: &[u8], request_msg: &[u8]) -> Result<Vec<ContentKey>, String> {
    let dev = device()?;
    let sm = parse_pb(response)?;
    let msg_type = pb_get_varint(&sm, 1).unwrap_or(0);
    let msg = pb_get_bytes(&sm, 2).ok_or_else(|| "license response carries no message".to_owned())?;
    if msg_type == 3 {
        let err = parse_pb(msg).ok();
        let text = err
            .as_ref()
            .and_then(|f| pb_get_bytes(f, 1))
            .map(|b| String::from_utf8_lossy(b).to_string())
            .unwrap_or_else(|| "no reason given".to_owned());
        return Err(format!("license server refused the request ({text})"));
    }
    if msg_type != 2 {
        return Err(format!("unexpected license response type {msg_type}"));
    }
    let encrypted_session_key = pb_get_bytes(&sm, 4)
        .ok_or_else(|| "license response has no session key".to_owned())?;
    let signature = pb_get_bytes(&sm, 3).unwrap_or(&[]);
    let oem_core = pb_get_bytes(&sm, 9).unwrap_or(&[]);

    let oaep = OaepDecryptingKey::<Sha1>::new(dev.key.clone());
    let session_key = oaep
        .decrypt(encrypted_session_key)
        .map_err(|e| format!("license session key could not be unwrapped: {e}"))?;
    if session_key.len() != 16 {
        return Err(format!("unexpected session key length {}", session_key.len()));
    }

    let (enc_context, mac_context) = derive_context(request_msg);
    let mut enc_input = Vec::with_capacity(1 + enc_context.len());
    enc_input.push(1);
    enc_input.extend_from_slice(&enc_context);
    let enc_key = aes_cmac(&session_key, &enc_input)?;

    let mut mac_key_server = [0u8; 32];
    let mut mac_input = Vec::with_capacity(1 + mac_context.len());
    mac_input.push(1);
    mac_input.extend_from_slice(&mac_context);
    mac_key_server[..16].copy_from_slice(&aes_cmac(&session_key, &mac_input)?);
    mac_input[0] = 2;
    mac_key_server[16..].copy_from_slice(&aes_cmac(&session_key, &mac_input)?);

    if !signature.is_empty() {
        let mut signed_data = Vec::with_capacity(oem_core.len() + msg.len());
        signed_data.extend_from_slice(oem_core);
        signed_data.extend_from_slice(msg);
        let expected = hmac_sha256(&mac_key_server, &signed_data);
        if expected.as_slice() != signature {
            return Err("license signature mismatch".to_owned());
        }
    }

    let license = parse_pb(msg)?;
    let mut keys = Vec::new();
    for (field, value) in &license {
        if *field != 3 {
            continue;
        }
        let PbValue::Bytes(container) = value else { continue };
        let kc = parse_pb(container)?;
        let key_type = pb_get_varint(&kc, 4).unwrap_or(0);
        if key_type != 2 {
            continue; // only License.KeyContainer.KeyType.CONTENT
        }
        let kid_raw = pb_get_bytes(&kc, 1).unwrap_or(&[]);
        let iv_raw = pb_get_bytes(&kc, 2).ok_or_else(|| "key container has no IV".to_owned())?;
        let key_raw = pb_get_bytes(&kc, 3).ok_or_else(|| "key container has no key".to_owned())?;
        if iv_raw.len() != 16 {
            return Err(format!("unexpected key IV length {}", iv_raw.len()));
        }
        let mut iv = [0u8; 16];
        iv.copy_from_slice(iv_raw);
        let plain = aes_cbc_decrypt(&enc_key, &iv, key_raw)?;
        if plain.len() != 16 {
            return Err(format!("unexpected content key length {}", plain.len()));
        }
        let mut kid = [0u8; 16];
        let n = kid_raw.len().min(16);
        kid[..n].copy_from_slice(&kid_raw[..n]);
        let mut key = [0u8; 16];
        key.copy_from_slice(&plain);
        keys.push(ContentKey { kid, key });
    }
    if keys.is_empty() {
        return Err("license contained no content keys".to_owned());
    }
    Ok(keys)
}

// ───────────────────────────── fMP4 decryption ─────────────────────────────

#[derive(Clone, Copy, Debug)]
struct BoxRef {
    typ: [u8; 4],
    off: usize,
    size: usize,
    hdr: usize,
}

fn boxes_in(data: &[u8], start: usize, end: usize) -> Vec<BoxRef> {
    let mut out = Vec::new();
    let mut off = start;
    let end = end.min(data.len());
    while off + 8 <= end {
        let size32 = u32::from_be_bytes(data[off..off + 4].try_into().unwrap()) as usize;
        let typ: [u8; 4] = data[off + 4..off + 8].try_into().unwrap();
        let (size, hdr) = match size32 {
            0 => (end - off, 8),
            1 => {
                if off + 16 > end {
                    break;
                }
                let large = u64::from_be_bytes(data[off + 8..off + 16].try_into().unwrap());
                (usize::try_from(large).unwrap_or(usize::MAX), 16)
            }
            n => (n, 8),
        };
        if size < hdr || off.checked_add(size).is_none_or(|e| e > end) {
            break;
        }
        out.push(BoxRef { typ, off, size, hdr });
        off += size;
    }
    out
}

fn find_enca_entries(init: &[u8]) -> Vec<usize> {
    let mut hits = Vec::new();
    for moov in boxes_in(init, 0, init.len()) {
        if &moov.typ != b"moov" {
            continue;
        }
        for trak in boxes_in(init, moov.off + moov.hdr, moov.off + moov.size) {
            if &trak.typ != b"trak" {
                continue;
            }
            for mdia in boxes_in(init, trak.off + trak.hdr, trak.off + trak.size) {
                if &mdia.typ != b"mdia" {
                    continue;
                }
                for minf in boxes_in(init, mdia.off + mdia.hdr, mdia.off + mdia.size) {
                    if &minf.typ != b"minf" {
                        continue;
                    }
                    for stbl in boxes_in(init, minf.off + minf.hdr, minf.off + minf.size) {
                        if &stbl.typ != b"stbl" {
                            continue;
                        }
                        for stsd in boxes_in(init, stbl.off + stbl.hdr, stbl.off + stbl.size) {
                            if &stsd.typ != b"stsd" {
                                continue;
                            }
                            // FullBox (4) + entry_count (4), then the first sample entry: size (4) + fourcc (4).
                            let fourcc = stsd.off + stsd.hdr + 12;
                            if fourcc + 4 <= stsd.off + stsd.size && &init[fourcc..fourcc + 4] == b"enca" {
                                hits.push(fourcc);
                            }
                        }
                    }
                }
            }
        }
    }
    hits
}

/// Rewrite the `enca` sample entry to `mp4a` so regular decoders (Symphonia) accept the init segment.
pub fn patch_init_segment(init: &[u8]) -> Result<Vec<u8>, String> {
    let hits = find_enca_entries(init);
    if hits.is_empty() {
        return Err("init segment has no encrypted audio sample entry".to_owned());
    }
    let mut out = init.to_vec();
    for pos in hits {
        out[pos..pos + 4].copy_from_slice(b"mp4a");
    }
    Ok(out)
}

/// `(track_id, default_sample_size)` pairs from the `moov/mvex/trex` boxes of an init segment.
pub fn trex_default_sample_sizes(init: &[u8]) -> Vec<(u32, u32)> {
    let mut out = Vec::new();
    for moov in boxes_in(init, 0, init.len()) {
        if &moov.typ != b"moov" {
            continue;
        }
        for mvex in boxes_in(init, moov.off + moov.hdr, moov.off + moov.size) {
            if &mvex.typ != b"mvex" {
                continue;
            }
            for trex in boxes_in(init, mvex.off + mvex.hdr, mvex.off + mvex.size) {
                // FullBox (4) + track_ID + description_index + duration + sample_size + flags = 24 bytes.
                if &trex.typ != b"trex" || trex.size < trex.hdr + 24 {
                    continue;
                }
                let p = trex.off + trex.hdr;
                let track_id = u32::from_be_bytes(init[p + 4..p + 8].try_into().unwrap());
                let default_size = u32::from_be_bytes(init[p + 16..p + 20].try_into().unwrap());
                out.push((track_id, default_size));
            }
        }
    }
    out
}

/// Decrypt one CENC/CTR fMP4 media segment in place (returns the rewritten segment).
/// Some fragments (e.g. the short tail segment of a track) omit per-sample sizes in `trun`; the
/// size then comes from `tfhd.default_sample_size`, else from the init segment's
/// `trex.default_sample_size` (`trex_default_sizes`), else — for a single-sample fragment — from
/// the remaining `mdat` payload.
pub fn decrypt_segment(
    segment: &[u8],
    key: &[u8; 16],
    trex_default_sizes: &[(u32, u32)],
) -> Result<Vec<u8>, String> {
    let top = boxes_in(segment, 0, segment.len());
    let moof = top
        .iter()
        .find(|b| &b.typ == b"moof")
        .ok_or_else(|| "media segment has no moof box".to_owned())?;
    let moof_start = moof.off;
    let moof_end = moof.off + moof.size;
    let mdat_payload = top
        .iter()
        .find(|b| &b.typ == b"mdat" && b.off >= moof_end)
        .map(|b| (b.off + b.hdr, b.off + b.size));
    let mut out = segment.to_vec();
    let mut next_data_pos: Option<usize> = None;

    for traf in boxes_in(segment, moof.off + moof.hdr, moof_end) {
        if &traf.typ != b"traf" {
            continue;
        }
        // `(data_offset, per-sample sizes)`; `None` sizes mean the trun omitted `sample_size`.
        let mut runs: Vec<(Option<i32>, Vec<Option<usize>>)> = Vec::new();
        let mut ivs: Vec<[u8; 16]> = Vec::new();
        let mut track_id: Option<u32> = None;
        let mut tfhd_default_size: Option<usize> = None;
        for child in boxes_in(segment, traf.off + traf.hdr, traf.off + traf.size) {
            let p = child.off + child.hdr;
            let end = child.off + child.size;
            let need = |n: usize| -> Result<(), String> {
                if p + n <= end {
                    Ok(())
                } else {
                    Err("truncated box".to_owned())
                }
            };
            match &child.typ {
                b"tfhd" => {
                    need(8)?;
                    let flags = u32::from_be_bytes(segment[p..p + 4].try_into().unwrap()) & 0x00ff_ffff;
                    track_id = Some(u32::from_be_bytes(segment[p + 4..p + 8].try_into().unwrap()));
                    let mut q = p + 8;
                    if flags & 0x1 != 0 {
                        q += 8; // base_data_offset
                    }
                    if flags & 0x2 != 0 {
                        q += 4; // sample_description_index
                    }
                    if flags & 0x8 != 0 {
                        q += 4; // default_sample_duration
                    }
                    if flags & 0x10 != 0 {
                        if q + 4 > end {
                            return Err("truncated tfhd".to_owned());
                        }
                        let size = u32::from_be_bytes(segment[q..q + 4].try_into().unwrap()) as usize;
                        if size > 0 {
                            tfhd_default_size = Some(size);
                        }
                        q += 4;
                    }
                    if flags & 0x20 != 0 && q + 4 > end {
                        return Err("truncated tfhd".to_owned());
                    }
                }
                b"trun" => {
                    need(8)?;
                    let flags = u32::from_be_bytes(segment[p..p + 4].try_into().unwrap()) & 0x00ff_ffff;
                    let count = u32::from_be_bytes(segment[p + 4..p + 8].try_into().unwrap()) as usize;
                    let mut q = p + 8;
                    let data_offset = if flags & 0x1 != 0 {
                        if q + 4 > end {
                            return Err("truncated trun".to_owned());
                        }
                        let v = i32::from_be_bytes(segment[q..q + 4].try_into().unwrap());
                        q += 4;
                        Some(v)
                    } else {
                        None
                    };
                    if flags & 0x4 != 0 {
                        q += 4;
                    }
                    let has_sizes = flags & 0x200 != 0;
                    let entry = 4
                        * ((flags & 0x100 != 0) as usize
                            + has_sizes as usize
                            + (flags & 0x400 != 0) as usize
                            + (flags & 0x800 != 0) as usize);
                    if q + entry * count > end {
                        return Err("truncated trun samples".to_owned());
                    }
                    let mut sizes = Vec::with_capacity(count);
                    for _ in 0..count {
                        if flags & 0x100 != 0 {
                            q += 4;
                        }
                        if has_sizes {
                            sizes.push(Some(
                                u32::from_be_bytes(segment[q..q + 4].try_into().unwrap()) as usize,
                            ));
                            q += 4;
                        } else {
                            sizes.push(None);
                        }
                        if flags & 0x400 != 0 {
                            q += 4;
                        }
                        if flags & 0x800 != 0 {
                            q += 4;
                        }
                    }
                    runs.push((data_offset, sizes));
                }
                b"senc" => {
                    need(8)?;
                    let flags = u32::from_be_bytes(segment[p..p + 4].try_into().unwrap()) & 0x00ff_ffff;
                    let count = u32::from_be_bytes(segment[p + 4..p + 8].try_into().unwrap()) as usize;
                    let mut q = p + 8;
                    for _ in 0..count {
                        if q + 16 > end {
                            return Err("truncated senc IV".to_owned());
                        }
                        let mut iv = [0u8; 16];
                        iv.copy_from_slice(&segment[q..q + 16]);
                        q += 16;
                        if flags & 0x2 != 0 {
                            if q + 2 > end {
                                return Err("truncated senc subsamples".to_owned());
                            }
                            let n = u16::from_be_bytes(segment[q..q + 2].try_into().unwrap()) as usize;
                            q += 2 + n * 6;
                        }
                        ivs.push(iv);
                    }
                }
                _ => {}
            }
        }
        let uniform_default = tfhd_default_size.or_else(|| {
            let id = track_id?;
            trex_default_sizes
                .iter()
                .find(|(tid, _)| *tid == id)
                .map(|(_, size)| *size as usize)
                .filter(|size| *size > 0)
        });
        let total_samples: usize = runs.iter().map(|(_, sizes)| sizes.len()).sum();
        let mut iv_idx = 0usize;
        for (data_offset, sizes) in runs {
            let mut pos = match data_offset {
                Some(off) => {
                    let p = moof_start as i64 + off as i64;
                    if p < 0 {
                        return Err("trun data offset is negative".to_owned());
                    }
                    p as usize
                }
                None => next_data_pos.ok_or_else(|| "trun without data offset".to_owned())?,
            };
            for size in sizes {
                let size = match size {
                    Some(s) => s,
                    None => match uniform_default {
                        Some(s) => s,
                        None if total_samples == 1 => {
                            let (payload_start, payload_end) = mdat_payload.ok_or_else(|| {
                                "trun has no per-sample sizes and the segment has no mdat".to_owned()
                            })?;
                            if pos < payload_start || pos > payload_end {
                                return Err("sample data is out of range".to_owned());
                            }
                            payload_end - pos
                        }
                        None => {
                            return Err(
                                "trun has no per-sample sizes and no default sample size is available"
                                    .to_owned(),
                            )
                        }
                    },
                };
                let Some(iv) = ivs.get(iv_idx) else {
                    return Err("senc has fewer IVs than samples".to_owned());
                };
                iv_idx += 1;
                let end = pos
                    .checked_add(size)
                    .filter(|e| *e <= out.len())
                    .ok_or_else(|| "sample data is out of range".to_owned())?;
                aes_ctr_xor(key, iv, &mut out[pos..end]);
                pos = end;
            }
            next_data_pos = Some(pos);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine as _;

    fn bx(typ: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut v = Vec::with_capacity(8 + body.len());
        v.extend_from_slice(&((8 + body.len()) as u32).to_be_bytes());
        v.extend_from_slice(typ);
        v.extend_from_slice(body);
        v
    }

    #[test]
    fn cmac_matches_rfc4493_vector() {
        let key: [u8; 16] = [
            0x2b, 0x7e, 0x15, 0x16, 0x28, 0xae, 0xd2, 0xa6, 0xab, 0xf7, 0x15, 0x88, 0x09, 0xcf, 0x4f, 0x3c,
        ];
        let tag = aes_cmac(&key, &[]).unwrap();
        assert_eq!(
            tag,
            [
                0xbb, 0x1d, 0x69, 0x29, 0xe9, 0x59, 0x37, 0x28, 0x7f, 0xa3, 0x7d, 0x12, 0x9b, 0x75, 0x67, 0x46
            ]
        );
    }

    #[test]
    fn ctr_roundtrip_is_its_own_inverse() {
        let key = [0x11u8; 16];
        let iv = [0x22u8; 16];
        let plain: Vec<u8> = (0..100u8).collect();
        let mut buf = plain.clone();
        aes_ctr_xor(&key, &iv, &mut buf);
        assert_ne!(buf, plain);
        aes_ctr_xor(&key, &iv, &mut buf);
        assert_eq!(buf, plain);
    }

    #[test]
    fn soundcloud_pssh_yields_widevine_init_data() {
        // Exact `URI="data:text/plain;base64,..."` payload of SoundCloud's ctr-encrypted-hls playlist.
        let b64 = "AAAAa3Bzc2gAAAAA7e+LqXnWSs6jyCfc1R0h7QAAAEsSEFbYg6SYP1KzkQy4v8VcKRwaC2J1eWRybWtleW9zIiQyZGZhYzhiMC1mMTc1LTQyNzEtOTc5OS1lNTZkZTg4YjU2NjlI49yVmwY=";
        let raw = base64::engine::general_purpose::STANDARD.decode(b64).unwrap();
        let init = pssh_init_data(&raw).unwrap();
        assert_eq!(init.len(), 75);
        assert_eq!(&init[..18], &[0x12, 0x10, 0x56, 0xd8, 0x83, 0xa4, 0x98, 0x3f, 0x52, 0xb3, 0x91, 0x0c, 0xb8, 0xbf, 0xc5, 0x5c, 0x29, 0x1c]);
        // A non-Widevine box is rejected.
        let mut other = raw.clone();
        other[12] ^= 0xff;
        assert!(pssh_init_data(&other).is_err());
    }

    #[test]
    fn init_patch_rewrites_enca_to_mp4a() {
        let entry = bx(b"enca", &[0u8; 20]);
        let mut stsd_body = vec![0, 0, 0, 0, 0, 0, 0, 1];
        stsd_body.extend_from_slice(&entry);
        let stbl = bx(b"stbl", &bx(b"stsd", &stsd_body));
        let minf = bx(b"minf", &stbl);
        let mdia = bx(b"mdia", &minf);
        let trak = bx(b"trak", &mdia);
        let moov = bx(b"moov", &trak);
        let mut init = bx(b"ftyp", b"iso5");
        init.extend_from_slice(&moov);
        let patched = patch_init_segment(&init).unwrap();
        assert_eq!(patched.len(), init.len());
        // "enca" → "mp4a": the trailing 'a' is shared, so exactly three bytes change.
        assert_eq!(patched.iter().zip(init.iter()).filter(|(a, b)| a != b).count(), 3);
        let pos = patched.windows(4).position(|w| w == b"mp4a").unwrap();
        // The fourcc sits right after the sample entry size and the stsd header stays intact.
        assert_eq!(&patched[pos - 4..pos], &((8 + 20) as u32).to_be_bytes());
        assert!(patched.windows(4).all(|w| w != b"enca"));
        assert!(patch_init_segment(&bx(b"ftyp", b"iso5")).is_err());
    }

    #[test]
    fn ctr_segment_decrypts_samples_from_senc_ivs() {
        let key = [0x5au8; 16];
        let iv0 = [0x01u8; 16];
        let iv1 = [0x02u8; 16];
        let p0: Vec<u8> = (0..20u8).collect();
        let p1: Vec<u8> = (100..137u8).collect();
        let mut c0 = p0.clone();
        let mut c1 = p1.clone();
        aes_ctr_xor(&key, &iv0, &mut c0);
        aes_ctr_xor(&key, &iv1, &mut c1);

        // moof(mfhd, traf(tfhd, trun(flags=0x205 = data_offset|first_flags|sample_size, count=2, ...), senc(2 IVs)))
        let mut trun_body = Vec::new();
        trun_body.extend_from_slice(&0x0000_0205u32.to_be_bytes());
        trun_body.extend_from_slice(&2u32.to_be_bytes());
        let moof_placeholder_offset = 0i32; // patched below once the moof size is known
        trun_body.extend_from_slice(&moof_placeholder_offset.to_be_bytes());
        trun_body.extend_from_slice(&0u32.to_be_bytes()); // first_sample_flags
        trun_body.extend_from_slice(&(c0.len() as u32).to_be_bytes());
        trun_body.extend_from_slice(&(c1.len() as u32).to_be_bytes());
        let mut senc_body = Vec::new();
        senc_body.extend_from_slice(&0u32.to_be_bytes());
        senc_body.extend_from_slice(&2u32.to_be_bytes());
        senc_body.extend_from_slice(&iv0);
        senc_body.extend_from_slice(&iv1);
        let traf_body = [bx(b"tfhd", &[0u8; 16]), bx(b"trun", &trun_body), bx(b"senc", &senc_body)].concat();
        let traf = bx(b"traf", &traf_body);
        let mut moof = bx(b"moof", &[bx(b"mfhd", &[0u8; 8]), traf].concat());
        let data_offset = (moof.len() + 8) as i32;
        // Patch the data_offset inside trun: moof(8) + mfhd(16) + traf(8) + tfhd(24) + trun(8) + flags/count(8).
        let trun_off = 8 + 16 + 8 + 24 + 8 + 8;
        moof[trun_off..trun_off + 4].copy_from_slice(&data_offset.to_be_bytes());
        let mut mdat_body = c0.clone();
        mdat_body.extend_from_slice(&c1);
        let mut seg = moof;
        seg.extend_from_slice(&bx(b"mdat", &mdat_body));

        let out = decrypt_segment(&seg, &key, &[]).unwrap();
        assert_eq!(&out[out.len() - (c0.len() + c1.len())..out.len() - c1.len()], &p0[..]);
        assert_eq!(&out[out.len() - c1.len()..], &p1[..]);
    }

    /// One-sample fragment whose `trun` has only `data_offset` (no per-sample sizes), like
    /// SoundCloud's short tail segments. `default_size` goes into `tfhd` when present.
    fn tail_seg(cipher: &[u8], iv: &[u8; 16], tfhd_default: Option<usize>, samples: usize) -> Vec<u8> {
        let mut tfhd_body = Vec::new();
        let mut tfhd_flags = 0u32;
        if tfhd_default.is_some() {
            tfhd_flags |= 0x10;
        }
        tfhd_body.extend_from_slice(&tfhd_flags.to_be_bytes());
        tfhd_body.extend_from_slice(&1u32.to_be_bytes()); // track_ID
        if let Some(size) = tfhd_default {
            tfhd_body.extend_from_slice(&(size as u32).to_be_bytes());
        }
        let mut trun_body = Vec::new();
        trun_body.extend_from_slice(&0x0000_0001u32.to_be_bytes()); // data_offset only
        trun_body.extend_from_slice(&(samples as u32).to_be_bytes());
        trun_body.extend_from_slice(&0i32.to_be_bytes()); // patched below
        let mut senc_body = Vec::new();
        senc_body.extend_from_slice(&0u32.to_be_bytes());
        senc_body.extend_from_slice(&(samples as u32).to_be_bytes());
        for _ in 0..samples {
            senc_body.extend_from_slice(iv);
        }
        let traf_body = [
            bx(b"tfhd", &tfhd_body),
            bx(b"trun", &trun_body),
            bx(b"senc", &senc_body),
        ]
        .concat();
        let mut moof = bx(b"moof", &[bx(b"mfhd", &[0u8; 8]), bx(b"traf", &traf_body)].concat());
        let data_offset = (moof.len() + 8) as i32;
        let trun_pos = moof.windows(4).position(|w| w == b"trun").unwrap();
        let off_pos = trun_pos + 4 + 8;
        moof[off_pos..off_pos + 4].copy_from_slice(&data_offset.to_be_bytes());
        let mut seg = moof;
        seg.extend_from_slice(&bx(b"mdat", cipher));
        seg
    }

    #[test]
    fn ctr_tail_falls_back_to_tfhd_trex_and_mdat() {
        let key = [0x77u8; 16];
        let iv = [0x33u8; 16];
        let plain: Vec<u8> = (0..25u8).map(|i| i.wrapping_mul(7)).collect();
        let mut cipher = plain.clone();
        aes_ctr_xor(&key, &iv, &mut cipher);
        let mdat_payload_start = |seg: &[u8]| seg.len() - cipher.len();

        // 1) tfhd.default_sample_size (the Lost Girl tail case).
        let seg = tail_seg(&cipher, &iv, Some(cipher.len()), 1);
        let out = decrypt_segment(&seg, &key, &[]).unwrap();
        assert_eq!(&out[mdat_payload_start(&seg)..], &plain[..]);

        // 2) No tfhd size, but the init segment's trex supplies it for track 1.
        let seg = tail_seg(&cipher, &iv, None, 1);
        let out = decrypt_segment(&seg, &key, &[(1, cipher.len() as u32)]).unwrap();
        assert_eq!(&out[mdat_payload_start(&seg)..], &plain[..]);

        // 3) No default anywhere: a single sample takes the rest of the mdat payload.
        let seg = tail_seg(&cipher, &iv, None, 1);
        let out = decrypt_segment(&seg, &key, &[(2, 999)]).unwrap();
        assert_eq!(&out[mdat_payload_start(&seg)..], &plain[..]);

        // Multiple samples without sizes and without a default cannot be decrypted.
        let mut two_cipher = cipher.clone();
        two_cipher.extend_from_slice(&cipher);
        let seg = tail_seg(&two_cipher, &iv, None, 2);
        assert!(decrypt_segment(&seg, &key, &[]).is_err());
    }

    #[test]
    fn trex_sizes_are_read_from_init_mvex() {
        // moov(mvex(trex(track_ID=1, default_sample_size=505)))
        let mut trex_body = vec![0u8; 4]; // FullBox
        trex_body.extend_from_slice(&1u32.to_be_bytes()); // track_ID
        trex_body.extend_from_slice(&1u32.to_be_bytes()); // default_sample_description_index
        trex_body.extend_from_slice(&1024u32.to_be_bytes()); // default_sample_duration
        trex_body.extend_from_slice(&505u32.to_be_bytes()); // default_sample_size
        trex_body.extend_from_slice(&0u32.to_be_bytes()); // default_sample_flags
        let mvex = bx(b"mvex", &bx(b"trex", &trex_body));
        let mut init = bx(b"ftyp", b"iso5");
        init.extend_from_slice(&bx(b"moov", &mvex));
        assert_eq!(trex_default_sample_sizes(&init), vec![(1, 505)]);
        assert!(trex_default_sample_sizes(&bx(b"ftyp", b"iso5")).is_empty());
    }
}
