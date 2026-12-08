use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as BASE64;
use jiff::Timestamp;

use crate::{Operation, parse_id, timestamp};

pub enum PageError {
    InvalidRequest,
    InvalidCursor,
}

pub struct Page {
    operation: &'static str,
    viewer: i64,
    resource: Option<i64>,
    limit: usize,
    pub after: Option<(Timestamp, i64)>,
}

impl Page {
    pub fn parse(
        query: Option<&str>,
        operation: Operation,
        viewer: i64,
        resource: Option<i64>,
    ) -> Result<Self, PageError> {
        let mut limit = None;
        let mut cursor = None;
        for (name, value) in
            serde_urlencoded::from_str::<Vec<(String, String)>>(query.unwrap_or_default())
                .map_err(|_| PageError::InvalidRequest)?
        {
            match name.as_str() {
                "limit" if limit.is_none() => {
                    limit = Some(
                        value
                            .parse::<usize>()
                            .ok()
                            .filter(|value| (1..=100).contains(value))
                            .ok_or(PageError::InvalidRequest)?,
                    );
                }
                "cursor" if cursor.is_none() => cursor = Some(value),
                "limit" | "cursor" => return Err(PageError::InvalidRequest),
                _ => {}
            }
        }
        let mut page = Self {
            operation: operation.list_id(),
            viewer,
            resource,
            limit: limit.unwrap_or(20),
            after: None,
        };
        if let Some(cursor) = cursor {
            page.after = Some(page.decode(&cursor).ok_or(PageError::InvalidCursor)?);
        }
        Ok(page)
    }

    fn decode(&self, cursor: &str) -> Option<(Timestamp, i64)> {
        if cursor.len() > 256 {
            return None;
        }
        let bytes = BASE64.decode(cursor).ok()?;
        let (version, operation, viewer, resource, time, id): (
            u8,
            &str,
            &str,
            Option<&str>,
            &str,
            &str,
        ) = serde_json::from_slice(&bytes).ok()?;
        let parsed_time: Timestamp = time.parse().ok()?;
        let parsed_resource = match resource {
            Some(id) => Some(parse_id(id)?),
            None => None,
        };
        if version != 1
            || operation != self.operation
            || parse_id(viewer)? != self.viewer
            || parsed_resource != self.resource
            || time.len() != 27
            || time.starts_with("0000")
            || timestamp(parsed_time) != time
        {
            return None;
        }
        Some((parsed_time, parse_id(id)?))
    }

    pub fn fetch(&self) -> u64 {
        self.limit as u64 + 1
    }

    pub fn trim<T>(
        &self,
        rows: &mut Vec<T>,
        key: impl FnOnce(&T) -> (Timestamp, i64),
    ) -> Option<String> {
        if rows.len() <= self.limit {
            return None;
        }
        rows.truncate(self.limit);
        let (time, id) = key(rows.last()?);
        let bytes = serde_json::to_vec(&(
            1,
            self.operation,
            self.viewer.to_string(),
            self.resource.map(|id| id.to_string()),
            timestamp(time),
            id.to_string(),
        ))
        .expect("cursor is serializable");
        Some(BASE64.encode(bytes))
    }
}
