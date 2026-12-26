//! OpenAI-compatible HTTP embedder (`POST /v1/embeddings`).
//!
//! Some setups already serve an embedding model over HTTP — a local oMLX
//! server, Ollama's OpenAI mode, vLLM. This provider sends text there instead
//! of loading an in-process ONNX model: no download, no onnxruntime, and it
//! works in every build (`ureq` is already a dependency of this crate), so a
//! `--no-default-features` binary can still search by meaning.
//!
//! Config: `[embeddings] provider = "http"` with `api_url` and `model`;
//! optional `api_key`, `dims` (0 = probe the server once), `query_prefix`,
//! `passage_prefix` and `timeout_ms`.

use std::sync::OnceLock;
use std::time::Duration;

use icm_core::{Embedder, IcmError, IcmResult};

use crate::config::EmbeddingsConfig;

/// Texts per request. Servers cap the batch, so stay well below any of them.
const BATCH: usize = 16;

pub struct HttpEmbedder {
    endpoint: String,
    model: String,
    api_key: String,
    query_prefix: String,
    passage_prefix: String,
    configured_dims: usize,
    probed_dims: OnceLock<usize>,
    agent: ureq::Agent,
}

impl HttpEmbedder {
    pub fn from_config(cfg: &EmbeddingsConfig) -> IcmResult<Self> {
        let url = cfg.api_url.trim();
        if url.is_empty() {
            return Err(IcmError::Embedding(
                "embeddings.provider = \"http\" needs [embeddings].api_url \
                 (e.g. http://127.0.0.1:4242/v1)"
                    .into(),
            ));
        }
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            return Err(IcmError::Embedding(format!(
                "embeddings.api_url must be an http(s) URL, got: {url}"
            )));
        }
        let timeout = Duration::from_millis(if cfg.timeout_ms == 0 {
            10_000
        } else {
            cfg.timeout_ms
        });
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(timeout))
            .build()
            .new_agent();
        Ok(Self {
            endpoint: endpoint_for(url),
            model: cfg.model.trim().to_string(),
            api_key: cfg.api_key.trim().to_string(),
            query_prefix: cfg.query_prefix.clone(),
            passage_prefix: cfg.passage_prefix.clone(),
            configured_dims: cfg.dims,
            probed_dims: OnceLock::new(),
            agent,
        })
    }

    /// One request for `texts`, in order. Vectors are L2-normalised: the index
    /// compares by cosine, and a server is free to return raw vectors.
    fn request(&self, texts: &[String]) -> IcmResult<Vec<Vec<f32>>> {
        let body = serde_json::json!({ "model": self.model, "input": texts });
        let mut request = self.agent.post(&self.endpoint);
        if !self.api_key.is_empty() {
            request = request.header("authorization", &format!("Bearer {}", self.api_key));
        }
        let mut response = request
            .send_json(body)
            .map_err(|e| IcmError::Embedding(format!("{}: {e}", self.endpoint)))?;
        let text = response
            .body_mut()
            .read_to_string()
            .map_err(|e| IcmError::Embedding(format!("{}: reply unreadable: {e}", self.endpoint)))?;
        let value: serde_json::Value = serde_json::from_str(&text).map_err(|e| {
            IcmError::Embedding(format!("{}: reply is not JSON: {e}", self.endpoint))
        })?;
        let data = value
            .get("data")
            .and_then(|d| d.as_array())
            .ok_or_else(|| {
                IcmError::Embedding(format!("{}: reply has no `data` array", self.endpoint))
            })?;
        let mut out = Vec::with_capacity(data.len());
        for item in data {
            let embedding = item
                .get("embedding")
                .and_then(|e| e.as_array())
                .ok_or_else(|| {
                    IcmError::Embedding(format!("{}: item without `embedding`", self.endpoint))
                })?;
            let mut vector: Vec<f32> = embedding
                .iter()
                .map(|v| v.as_f64().unwrap_or(0.0) as f32)
                .collect();
            if vector.is_empty() {
                return Err(IcmError::Embedding(format!(
                    "{}: empty `embedding`",
                    self.endpoint
                )));
            }
            let norm = vector.iter().map(|v| v * v).sum::<f32>().sqrt();
            if norm > 0.0 {
                for v in &mut vector {
                    *v /= norm;
                }
            }
            out.push(vector);
        }
        if out.len() != texts.len() {
            return Err(IcmError::Embedding(format!(
                "{}: asked for {} embeddings, got {}",
                self.endpoint,
                texts.len(),
                out.len()
            )));
        }
        Ok(out)
    }

    fn prefixed(&self, prefix: &str, texts: &[&str]) -> IcmResult<Vec<Vec<f32>>> {
        if texts.is_empty() {
            return Ok(Vec::new());
        }
        let inputs: Vec<String> = texts.iter().map(|t| format!("{prefix}{t}")).collect();
        let mut out = Vec::with_capacity(inputs.len());
        for chunk in inputs.chunks(BATCH) {
            out.extend(self.request(chunk)?);
        }
        Ok(out)
    }
}

/// `http://host`, `http://host/v1` and `http://host/v1/embeddings` all reach
/// `http://host/v1/embeddings`.
fn endpoint_for(url: &str) -> String {
    let trimmed = url.trim().trim_end_matches('/');
    if trimmed.ends_with("/embeddings") {
        trimmed.to_string()
    } else if trimmed.ends_with("/v1") {
        format!("{trimmed}/embeddings")
    } else {
        format!("{trimmed}/v1/embeddings")
    }
}

impl Embedder for HttpEmbedder {
    fn embed(&self, text: &str) -> IcmResult<Vec<f32>> {
        let mut vectors = self.prefixed(&self.passage_prefix, &[text])?;
        vectors
            .pop()
            .ok_or_else(|| IcmError::Embedding("embedding server returned nothing".into()))
    }

    fn embed_query(&self, text: &str) -> IcmResult<Vec<f32>> {
        let mut vectors = self.prefixed(&self.query_prefix, &[text])?;
        vectors
            .pop()
            .ok_or_else(|| IcmError::Embedding("embedding server returned nothing".into()))
    }

    fn embed_batch(&self, texts: &[&str]) -> IcmResult<Vec<Vec<f32>>> {
        self.prefixed(&self.passage_prefix, texts)
    }

    fn dimensions(&self) -> usize {
        if self.configured_dims > 0 {
            return self.configured_dims;
        }
        *self.probed_dims.get_or_init(|| {
            self.embed("dimension probe")
                .map(|v| v.len())
                .unwrap_or(icm_core::DEFAULT_EMBEDDING_DIMS)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn http_cfg(url: &str, dims: usize) -> EmbeddingsConfig {
        let mut cfg = EmbeddingsConfig::default();
        cfg.provider = "http".into();
        cfg.model = "bge-m3-mlx-8bit".into();
        cfg.api_url = url.into();
        cfg.dims = dims;
        cfg
    }

    #[test]
    fn endpoint_normalises_the_bare_forms() {
        for (given, want) in [
            ("http://127.0.0.1:4242", "http://127.0.0.1:4242/v1/embeddings"),
            (
                "http://127.0.0.1:4242/",
                "http://127.0.0.1:4242/v1/embeddings",
            ),
            (
                "http://127.0.0.1:4242/v1",
                "http://127.0.0.1:4242/v1/embeddings",
            ),
            (
                "http://127.0.0.1:4242/v1/",
                "http://127.0.0.1:4242/v1/embeddings",
            ),
            (
                "http://127.0.0.1:4242/v1/embeddings",
                "http://127.0.0.1:4242/v1/embeddings",
            ),
        ] {
            assert_eq!(endpoint_for(given), want, "for {given}");
        }
    }

    #[test]
    fn a_missing_api_url_is_an_error_not_a_silent_keyword_only() {
        assert!(HttpEmbedder::from_config(&http_cfg("", 0)).is_err());
        assert!(HttpEmbedder::from_config(&http_cfg("ftp://host", 0)).is_err());
    }

    /// A tiny server that answers `requests` requests and records the inputs it
    /// was sent (as a flat list of strings) for the test to assert on.
    fn serve(
        requests: usize,
        model: &'static str,
    ) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || {
            use std::io::{BufRead, BufReader, Read, Write};
            let mut seen = Vec::new();
            for _ in 0..requests {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut content_length = 0usize;
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if line == "\r\n" || line.is_empty() {
                        break;
                    }
                    let lower = line.to_ascii_lowercase();
                    if let Some(rest) = lower.strip_prefix("content-length:") {
                        content_length = rest.trim().parse().unwrap_or(0);
                    }
                }
                let mut body = vec![0u8; content_length];
                reader.read_exact(&mut body).unwrap();
                let request: serde_json::Value = serde_json::from_slice(&body).unwrap();
                assert_eq!(request["model"], model);
                let inputs = request["input"].as_array().unwrap();
                for input in inputs {
                    seen.push(input.as_str().unwrap_or_default().to_string());
                }
                let data: Vec<serde_json::Value> = inputs
                    .iter()
                    // 3,4,0 — not unit length: the provider must normalise it.
                    .map(|_| serde_json::json!({ "embedding": [3.0, 4.0, 0.0] }))
                    .collect();
                let payload = serde_json::json!({ "data": data }).to_string();
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                    payload.len(),
                    payload
                )
                .unwrap();
                stream.flush().unwrap();
            }
            seen
        });
        (format!("http://127.0.0.1:{port}/v1"), handle)
    }

    #[test]
    fn http_provider_normalises_batches_and_probes_dims() {
        // dims = 0: the size comes from the first embedding the server returns.
        let (url, handle) = serve(2, "bge-m3-mlx-8bit");
        let cfg = http_cfg(&url, 0);
        let embedder = HttpEmbedder::from_config(&cfg).unwrap();
        let batch = embedder.embed_batch(&["деплой идёт на stable-cluster", "порт 8443"]).unwrap();
        assert_eq!(batch.len(), 2);
        assert_eq!(batch[0].len(), 3);
        assert!((batch[0][0] - 0.6).abs() < 1e-6 && (batch[0][1] - 0.8).abs() < 1e-6);
        assert_eq!(embedder.dimensions(), 3, "probes the endpoint when dims = 0");
        let seen = handle.join().unwrap();
        assert_eq!(
            seen,
            vec![
                "деплой идёт на stable-cluster".to_string(),
                "порт 8443".to_string(),
                "dimension probe".to_string(),
            ],
            "no prefix configured → inputs go out untouched"
        );
    }

    #[test]
    fn configured_dims_skip_the_probe_and_prefixes_reach_the_endpoint() {
        let (url, handle) = serve(2, "bge-m3-mlx-8bit");
        let mut cfg = http_cfg(&url, 3);
        cfg.query_prefix = "query: ".into();
        cfg.passage_prefix = "passage: ".into();
        let embedder = HttpEmbedder::from_config(&cfg).unwrap();
        assert_eq!(embedder.dimensions(), 3, "configured dims need no request");
        embedder.embed("документ").unwrap();
        embedder.embed_query("вопрос").unwrap();
        let seen = handle.join().unwrap();
        assert_eq!(seen, vec!["passage: документ".to_string(), "query: вопрос".to_string()]);
    }
}
