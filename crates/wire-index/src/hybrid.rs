use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub const VEC_DIM: usize = 256;
const DEFAULT_CHUNK_LINES: usize = 24;
const CHUNK_STRIDE_LINES: usize = 16;

#[derive(Debug, Clone)]
pub struct SearchChunk {
    pub path: String,
    pub start_line: usize,
    pub end_line: usize,
    pub text: String,
    tokens: HashMap<String, usize>,
    token_len: usize,
    vec_i8: [i8; VEC_DIM],
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HybridHit {
    pub path: String,
    pub start_line: usize,
    pub end_line: usize,
    pub score: f32,
    pub bm25_score: f32,
    pub vector_score: f32,
    pub snippet: String,
}

/// Pure-Rust hybrid search combining BM25 lexical ranking with 256-dim `i8`-quantized
/// character/token n-gram feature hashing (zero external models or C++ vector DBs).
pub struct HybridIndex {
    chunks: Vec<SearchChunk>,
    doc_freq: HashMap<String, usize>,
    avg_len: f32,
}

impl Default for HybridIndex {
    fn default() -> Self {
        Self::new()
    }
}

impl HybridIndex {
    pub fn new() -> Self {
        Self {
            chunks: Vec::new(),
            doc_freq: HashMap::new(),
            avg_len: 1.0,
        }
    }

    pub fn from_documents(docs: &[(String, String)]) -> Self {
        let mut idx = Self::new();
        for (path, content) in docs {
            idx.add_document(path, content);
        }
        idx.finalize();
        idx
    }

    pub fn add_document(&mut self, path: &str, content: &str) {
        let lines: Vec<&str> = content.lines().collect();
        if lines.is_empty() {
            return;
        }
        let mut start = 0usize;
        while start < lines.len() {
            let end = (start + DEFAULT_CHUNK_LINES).min(lines.len());
            let chunk_text = lines[start..end].join("\n");
            let mut tokens = HashMap::new();
            let mut token_len = 0usize;
            for tok in tokenize(&chunk_text) {
                *tokens.entry(tok).or_insert(0) += 1;
                token_len += 1;
            }
            if token_len > 0 {
                let vec_i8 = embed_i8_256(&chunk_text);
                self.chunks.push(SearchChunk {
                    path: path.to_string(),
                    start_line: start + 1,
                    end_line: end,
                    text: chunk_text,
                    tokens,
                    token_len,
                    vec_i8,
                });
            }
            if end == lines.len() {
                break;
            }
            start += CHUNK_STRIDE_LINES;
        }
    }

    pub fn finalize(&mut self) {
        self.doc_freq.clear();
        let mut total_len = 0usize;
        for c in &self.chunks {
            total_len += c.token_len;
            for tok in c.tokens.keys() {
                *self.doc_freq.entry(tok.clone()).or_insert(0) += 1;
            }
        }
        self.avg_len = if self.chunks.is_empty() {
            1.0
        } else {
            (total_len as f32 / self.chunks.len() as f32).max(1.0)
        };
    }

    pub fn search(&self, query: &str, top_k: usize) -> Vec<HybridHit> {
        if self.chunks.is_empty() || query.trim().is_empty() {
            return Vec::new();
        }
        let k = top_k.clamp(1, 50);
        let q_tokens = tokenize(query);
        let q_vec = embed_i8_256(query);
        let n_docs = self.chunks.len() as f32;
        let k1 = 1.5_f32;
        let b = 0.75_f32;

        let mut scored: Vec<HybridHit> = Vec::new();
        for chunk in &self.chunks {
            let mut bm25 = 0.0_f32;
            let dl = chunk.token_len as f32;
            for qt in &q_tokens {
                if let Some(&tf) = chunk.tokens.get(qt) {
                    let df = *self.doc_freq.get(qt).unwrap_or(&0) as f32;
                    let idf = ((n_docs - df + 0.5) / (df + 0.5) + 1.0).ln().max(0.0);
                    let tf_f = tf as f32;
                    let denom = tf_f + k1 * (1.0 - b + b * dl / self.avg_len);
                    bm25 += idf * (tf_f * (k1 + 1.0)) / denom;
                }
            }

            let vec_score = cosine_i8_256(&q_vec, &chunk.vec_i8).max(0.0);
            let combined = bm25 * 0.65 + (vec_score * 10.0) * 0.35;
            if combined <= 0.01 {
                continue;
            }
            let snippet = truncate_snippet(&chunk.text, 320);
            scored.push(HybridHit {
                path: chunk.path.clone(),
                start_line: chunk.start_line,
                end_line: chunk.end_line,
                score: (combined * 1000.0).round() / 1000.0,
                bm25_score: (bm25 * 1000.0).round() / 1000.0,
                vector_score: (vec_score * 1000.0).round() / 1000.0,
                snippet,
            });
        }

        scored.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        scored.truncate(k);
        scored
    }
}

/// Hash token unigrams + character trigrams into a normalized 256-dim `i8` embedding.
pub fn embed_i8_256(text: &str) -> [i8; VEC_DIM] {
    let mut acc = [0.0_f32; VEC_DIM];
    for tok in tokenize(text) {
        let h = fnv1a_64(tok.as_bytes());
        let bucket = (h as usize) % VEC_DIM;
        let sign = if (h >> 8) & 1 == 0 { 1.0 } else { -1.0 };
        acc[bucket] += 2.0 * sign;

        if tok.len() >= 3 {
            for tri in tok.as_bytes().windows(3) {
                let th = fnv1a_64(tri);
                let tb = (th as usize) % VEC_DIM;
                let ts = if (th >> 9) & 1 == 0 { 1.0 } else { -1.0 };
                acc[tb] += 0.65 * ts;
            }
        }
    }

    let max_abs = acc
        .iter()
        .fold(0.0_f32, |m, &v| m.max(v.abs()))
        .max(1e-6);
    let mut out = [0_i8; VEC_DIM];
    for i in 0..VEC_DIM {
        out[i] = ((acc[i] / max_abs) * 127.0).round().clamp(-127.0, 127.0) as i8;
    }
    out
}

fn cosine_i8_256(a: &[i8; VEC_DIM], b: &[i8; VEC_DIM]) -> f32 {
    let mut dot = 0_i32;
    let mut na = 0_i32;
    let mut nb = 0_i32;
    for i in 0..VEC_DIM {
        let av = i32::from(a[i]);
        let bv = i32::from(b[i]);
        dot += av * bv;
        na += av * av;
        nb += bv * bv;
    }
    let denom = ((na as f32).sqrt() * (nb as f32).sqrt()).max(1e-6);
    dot as f32 / denom
}

fn tokenize(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|s| s.len() >= 2)
        .map(|s| s.to_ascii_lowercase())
        .collect()
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf29ce484222325_u64;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

fn truncate_snippet(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text.to_string()
    } else {
        let s: String = text.chars().take(max_chars).collect();
        format!("{s}\n...")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hybrid_search_ranks_most_relevant_chunk_first() {
        let docs = vec![
            (
                "src/auth.rs".to_string(),
                "pub fn verify_argon2_password_hash(hash: &str, key: &str) -> bool {\n    // aes-gcm vault key check\n    true\n}\n".to_string(),
            ),
            (
                "src/ui.rs".to_string(),
                "pub fn render_button(label: &str) -> String {\n    format!(\"<button>{label}</button>\")\n}\n".to_string(),
            ),
            (
                "src/net.rs".to_string(),
                "pub fn bind_tcp_listener(port: u16) {\n    // nodelay socket tuning\n}\n".to_string(),
            ),
        ];
        let idx = HybridIndex::from_documents(&docs);
        let hits = idx.search("argon2 password vault hash", 2);
        assert!(!hits.is_empty());
        assert_eq!(hits[0].path, "src/auth.rs");
        assert!(hits[0].score > 0.0);
    }

    #[test]
    fn i8_embedding_is_deterministic_and_bounded() {
        let a = embed_i8_256("landlock sandbox isolation");
        let b = embed_i8_256("landlock sandbox isolation");
        assert_eq!(a, b);
        assert!(a.iter().any(|&v| v != 0));
    }
}
