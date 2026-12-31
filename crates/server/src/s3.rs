//! Signs the URLs with which clients send files to S3 and fetch them. Signing is local, so the
//! server never calls S3.

use std::{fmt::Write as _, time::Duration};

use aws_sdk_s3::{
    Client,
    config::{BehaviorVersion, Config, Credentials, Region},
    error::DisplayErrorContext,
    presigning::PresigningConfig,
};
use axum::http::{StatusCode, Uri};
use dorure_domain::Attachment;

use crate::error::Error;

/// It has no `Debug`, because the client holds a secret.
pub struct S3 {
    client: Client,
    bucket: String,
}

impl S3 {
    /// The endpoint is the one that clients reach, because its host is part of the signature.
    pub fn new(
        endpoint: &str,
        region: &str,
        bucket: &str,
        access_key_id: &str,
        secret_access_key: &str,
    ) -> Result<Self, String> {
        let uri = endpoint.parse::<Uri>().ok();
        if !matches!(
            uri.as_ref().and_then(Uri::scheme_str),
            Some("http" | "https")
        ) {
            return Err("DORURE_S3_ENDPOINT: expected an http or https URL".to_owned());
        }
        let credentials = Credentials::new(access_key_id, secret_access_key, None, None, "dorure");
        let config = Config::builder()
            .behavior_version(BehaviorVersion::latest())
            .region(Region::new(region.to_owned()))
            .endpoint_url(endpoint)
            .force_path_style(true)
            .credentials_provider(credentials)
            .build();
        Ok(Self {
            client: Client::from_conf(config),
            bucket: bucket.to_owned(),
        })
    }

    /// S3 refuses another length or type than the signed one, and that enforces the size limit.
    pub async fn upload_url(&self, attachment: &Attachment) -> Result<String, Error> {
        let request = self
            .client
            .put_object()
            .bucket(&self.bucket)
            .key(key(attachment))
            .content_length(attachment.size_bytes)
            .content_type(&attachment.mime_type)
            .presigned(expiry())
            .await
            .map_err(|error| failed(&error))?;
        Ok(request.uri().to_owned())
    }

    /// The browser saves the file and never shows it, because it can be HTML with a script.
    pub async fn download_url(&self, attachment: &Attachment) -> Result<String, Error> {
        let mut disposition = "attachment; filename*=UTF-8''".to_owned();
        for byte in attachment.file_name.bytes() {
            if byte.is_ascii_alphanumeric() {
                disposition.push(byte.into());
            } else {
                write!(disposition, "%{byte:02X}").expect("a String takes any text");
            }
        }
        let request = self
            .client
            .get_object()
            .bucket(&self.bucket)
            .key(key(attachment))
            .response_content_disposition(disposition)
            .presigned(expiry())
            .await
            .map_err(|error| failed(&error))?;
        Ok(request.uri().to_owned())
    }
}

fn key(attachment: &Attachment) -> String {
    format!("{}/{}", attachment.workspace_id, attachment.id)
}

fn expiry() -> PresigningConfig {
    PresigningConfig::expires_in(Duration::from_mins(15)).expect("S3 allows up to a week")
}

fn failed(error: &impl std::error::Error) -> Error {
    tracing::error!("cannot sign an S3 URL: {}", DisplayErrorContext(error));
    Error::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        "internal",
        "internal error",
    )
}
