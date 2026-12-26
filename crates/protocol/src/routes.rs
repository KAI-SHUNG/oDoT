use crate::ItemId;
use serde::{Deserialize, Serialize};

/// Cross-client deep-link routes shared across Web, Windows, Bark, Web Push, and Service Worker.
///
/// Internal application routes (such as `/all`, `/done`, `/trash`, `/new`, `/settings`) remain
/// owned by the Web router; only deep-link targets referenced across channels live here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum DeepLinkRoute {
    Home,
    Item { item_id: ItemId },
}

impl DeepLinkRoute {
    /// Construct a deep link from an optional item identifier (`None` resolves to `Home`).
    pub fn from_item_id(item_id: Option<ItemId>) -> Self {
        match item_id {
            Some(item_id) => Self::Item { item_id },
            None => Self::Home,
        }
    }

    pub fn item_id(self) -> Option<ItemId> {
        match self {
            Self::Home => None,
            Self::Item { item_id } => Some(item_id),
        }
    }

    /// Canonical same-origin relative path (`/` or `/item/{id}`).
    pub fn relative_path(self) -> String {
        match self {
            Self::Home => "/".to_string(),
            Self::Item { item_id } => format!("/item/{item_id}"),
        }
    }

    /// Build an absolute URL against a configured web base URL (e.g., for Bark push payloads).
    /// Returns `None` if `base_url` is blank or does not start with `http://` or `https://`.
    pub fn absolute_url(self, base_url: &str) -> Option<String> {
        let base = base_url.trim().trim_end_matches('/');
        if base.is_empty() {
            return None;
        }
        let lower = base.to_ascii_lowercase();
        if !lower.starts_with("https://") && !lower.starts_with("http://") {
            return None;
        }
        match self {
            Self::Home => Some(format!("{base}/")),
            Self::Item { item_id } => Some(format!("{base}/item/{item_id}")),
        }
    }

    /// Parse a relative path (`/` or `/item/{uuid}`) into a supported deep link.
    ///
    /// Rejects protocol-relative URLs (`//evil.com`), query/fragment injections, extra path
    /// segments, and malformed item UUIDs.
    pub fn parse(raw_path: &str) -> Option<Self> {
        let trimmed = raw_path.trim();
        if trimmed.is_empty() || trimmed == "/" {
            return Some(Self::Home);
        }
        // Reject protocol-relative or scheme-bearing strings.
        if trimmed.starts_with("//") || trimmed.contains("://") {
            return None;
        }
        // Strip query/fragment only if present on path, wait: disallow unexpected segments.
        let path_only = trimmed.split(['?', '#']).next().unwrap_or("");
        let normalized = path_only.trim_matches('/');
        if normalized.is_empty() {
            return Some(Self::Home);
        }
        if let Some(rest) = normalized.strip_prefix("item/") {
            if rest.contains('/') {
                return None;
            }
            let item_id = rest.parse::<ItemId>().ok()?;
            return Some(Self::Item { item_id });
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrips_home_and_item_paths() {
        let id = ItemId::new();
        assert_eq!(DeepLinkRoute::Home.relative_path(), "/");
        assert_eq!(DeepLinkRoute::parse("/"), Some(DeepLinkRoute::Home));
        assert_eq!(DeepLinkRoute::parse(""), Some(DeepLinkRoute::Home));

        let item_route = DeepLinkRoute::Item { item_id: id };
        let path = item_route.relative_path();
        assert_eq!(path, format!("/item/{id}"));
        assert_eq!(DeepLinkRoute::parse(&path), Some(item_route));
        assert_eq!(DeepLinkRoute::parse(&format!("/item/{id}/")), Some(item_route));
    }

    #[test]
    fn rejects_invalid_or_external_paths() {
        let id = ItemId::new();
        assert_eq!(DeepLinkRoute::parse("//evil.example/item/1"), None);
        assert_eq!(DeepLinkRoute::parse("https://evil.example/"), None);
        assert_eq!(DeepLinkRoute::parse("/item/not-a-uuid"), None);
        assert_eq!(DeepLinkRoute::parse(&format!("/item/{id}/extra")), None);
        assert_eq!(DeepLinkRoute::parse("/settings"), None);
        assert_eq!(DeepLinkRoute::parse("/unknown"), None);
    }

    #[test]
    fn builds_absolute_urls_from_valid_web_base_url() {
        let id = ItemId::new();
        assert_eq!(
            DeepLinkRoute::Item { item_id: id }.absolute_url("https://todo.example.com/"),
            Some(format!("https://todo.example.com/item/{id}"))
        );
        assert_eq!(
            DeepLinkRoute::Home.absolute_url("https://todo.example.com"),
            Some("https://todo.example.com/".to_string())
        );
        assert_eq!(DeepLinkRoute::Home.absolute_url("javascript:alert(1)"), None);
        assert_eq!(DeepLinkRoute::Home.absolute_url("   "), None);
    }
}
