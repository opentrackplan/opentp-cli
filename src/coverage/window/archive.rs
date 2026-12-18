//! Only checkpoints encode a window. A closed bucket is immutable, so
//! compress it once and reuse the exact bytes for hashing and later saves.
//! The live JSON report remains a plain aggregate with no bucket storage.
use super::{Bucket, LIMIT, VecDeque};
use base64::{Engine, engine::general_purpose::STANDARD};
use flate2::{Compression, read::ZlibDecoder, write::ZlibEncoder};
use serde::{
    Deserialize, Deserializer, Serializer,
    de::Error as _,
    ser::{Error as _, SerializeSeq},
};
use std::io::{Read, Write};

const MAX_BUCKETS: usize = 361;
const TOO_LARGE: &str = "Coverage window checkpoint exceeds its memory budget";

#[derive(Debug)]
pub(super) struct Encoded {
    text: String,
    raw_bytes: usize,
}

impl Bucket {
    pub(super) fn estimated_bytes(&self) -> usize {
        self.data.estimated_bytes() + self.encoded.get().map_or(0, |blob| blob.text.len())
    }

    fn encode(&self) -> Result<&Encoded, &'static str> {
        if let Some(value) = self.encoded.get() {
            return Ok(value);
        }
        let raw = serde_json::to_vec(self).map_err(|_| "Cannot encode coverage bucket")?;
        if raw.len() > LIMIT {
            return Err(TOO_LARGE);
        }
        let mut compressor = ZlibEncoder::new(Vec::new(), Compression::fast());
        let compressed = compressor
            .write_all(&raw)
            .and_then(|_| compressor.finish())
            .map_err(|_| "Cannot compress coverage bucket")?;
        Ok(self.encoded.get_or_init(|| Encoded {
            text: STANDARD.encode(compressed),
            raw_bytes: raw.len(),
        }))
    }
}

pub(super) fn serialize<S: Serializer>(
    buckets: &VecDeque<Bucket>,
    s: S,
) -> Result<S::Ok, S::Error> {
    let mut seq = s.serialize_seq(Some(buckets.len()))?;
    let (mut bytes, mut raw) = (0, 0);
    for bucket in buckets {
        let blob = bucket.encode().map_err(S::Error::custom)?;
        raw += blob.raw_bytes;
        bytes += bucket.estimated_bytes();
        if raw > LIMIT || bytes > LIMIT {
            return Err(S::Error::custom(TOO_LARGE));
        }
        seq.serialize_element(&blob.text)?;
    }
    seq.end()
}

pub(super) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<VecDeque<Bucket>, D::Error> {
    let seq = Vec::<String>::deserialize(d)?;
    if seq.len() > MAX_BUCKETS {
        return Err(D::Error::custom(TOO_LARGE));
    }
    let mut buckets = VecDeque::with_capacity(seq.len());
    let mut allowance = LIMIT;
    let mut bytes = 0;
    for text in seq {
        let compressed = STANDARD.decode(&text).map_err(D::Error::custom)?;
        let mut raw = Vec::new();
        // One budget for the entire decoded window, independent of any
        // claimed size in a local file.
        let mut decoder = ZlibDecoder::new(&compressed[..]);
        decoder
            .by_ref()
            .take(allowance as u64 + 1)
            .read_to_end(&mut raw)
            .map_err(D::Error::custom)?;
        if raw.len() > allowance || decoder.total_in() != compressed.len() as u64 {
            return Err(D::Error::custom("Invalid compressed coverage bucket"));
        }
        allowance -= raw.len();
        let bucket: Bucket = serde_json::from_slice(&raw).map_err(D::Error::custom)?;
        bucket
            .encoded
            .set(Encoded {
                text,
                raw_bytes: raw.len(),
            })
            .unwrap();
        bytes += bucket.estimated_bytes();
        if bytes > LIMIT {
            return Err(D::Error::custom(TOO_LARGE));
        }
        buckets.push_back(bucket);
    }
    Ok(buckets)
}
