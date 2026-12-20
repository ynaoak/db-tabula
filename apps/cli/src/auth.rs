//! Google Cloud access tokens via Application Default Credentials.
//!
//! Uses [`gcp_auth`], which resolves credentials from (in order) the
//! `GOOGLE_APPLICATION_CREDENTIALS` service-account key, `gcloud` user
//! credentials, or the GCE/Cloud Run metadata server.

use std::sync::Arc;

use crate::error::{Error, Result};

const CLOUD_PLATFORM_SCOPE: &str = "https://www.googleapis.com/auth/cloud-platform";

/// Hands out bearer tokens scoped for BigQuery + Spanner.
#[derive(Clone)]
pub struct TokenSource {
    provider: Arc<dyn gcp_auth::TokenProvider>,
}

impl TokenSource {
    /// Discover credentials from the ambient environment.
    pub async fn discover() -> Result<TokenSource> {
        let provider = gcp_auth::provider()
            .await
            .map_err(|e| Error::Auth(e.to_string()))?;
        Ok(TokenSource { provider })
    }

    /// A fresh (cached, auto-refreshed) bearer token string.
    pub async fn token(&self) -> Result<String> {
        let token = self
            .provider
            .token(&[CLOUD_PLATFORM_SCOPE])
            .await
            .map_err(|e| Error::Auth(e.to_string()))?;
        Ok(token.as_str().to_string())
    }
}
