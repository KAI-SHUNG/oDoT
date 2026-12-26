use crate::action::{ItemAction, LibraryId, MutationOrigin, NavigationAction};
use protocol::{AckAction, Item, ItemId, NotificationId, NotificationTarget};

/// User interaction originating from an OS Toast or PWA notification click/button.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotificationInteraction {
    Open {
        target: NotificationTarget,
        notification_id: Option<NotificationId>,
        requires_ack: bool,
    },
    Complete {
        item_id: ItemId,
        notification_id: Option<NotificationId>,
        requires_ack: bool,
    },
    Snooze {
        item_id: ItemId,
        notification_id: Option<NotificationId>,
        minutes: u32,
        requires_ack: bool,
    },
}

/// Resolved commands produced by translating a [`NotificationInteraction`].
///
/// Separates navigation, item mutation (`SetCompleted(true)`), snooze, and delivery ACK so
/// hosts log and handle each outcome independently.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationEffect {
    pub navigation: Option<NavigationAction>,
    pub item_action: Option<(ItemAction, MutationOrigin)>,
    pub snooze: Option<(NotificationId, u32)>,
    pub ack: Option<(NotificationId, AckAction)>,
}

/// Translate a platform notification interaction into canonical shared actions.
pub fn resolve_notification_interaction(
    interaction: NotificationInteraction,
) -> NotificationEffect {
    match interaction {
        NotificationInteraction::Open {
            target,
            notification_id,
            requires_ack,
        } => {
            let navigation = match target {
                NotificationTarget::Home => NavigationAction::Home,
                NotificationTarget::Item { item_id } => NavigationAction::OpenItem { id: item_id },
            };
            NotificationEffect {
                navigation: Some(navigation),
                item_action: None,
                snooze: None,
                ack: requires_ack
                    .then_some(notification_id)
                    .flatten()
                    .map(|id| (id, AckAction::Clicked)),
            }
        }
        NotificationInteraction::Complete {
            item_id,
            notification_id,
            requires_ack,
        } => NotificationEffect {
            navigation: None,
            item_action: Some((
                ItemAction::SetCompleted {
                    id: item_id,
                    completed: true,
                },
                MutationOrigin::Notification,
            )),
            snooze: None,
            ack: requires_ack
                .then_some(notification_id)
                .flatten()
                .map(|id| (id, AckAction::Clicked)),
        },
        NotificationInteraction::Snooze {
            notification_id,
            minutes,
            requires_ack,
            ..
        } => {
            let clamped = minutes.clamp(1, 1440);
            let snooze = requires_ack
                .then_some(notification_id)
                .flatten()
                .map(|id| (id, clamped));
            let ack = requires_ack
                .then_some(notification_id)
                .flatten()
                .map(|id| (id, AckAction::Clicked));
            NotificationEffect {
                navigation: None,
                item_action: None,
                snooze,
                ack,
            }
        }
    }
}

/// Distinct local display outcomes so logs separate disabled settings, OS display failures,
/// and normal user dismissals while mapping cleanly to server [`AckAction`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToastDisplayOutcome {
    Shown,
    DisabledInSettings,
    ShowFailed(String),
    SuppressedDuplicate,
}

impl ToastDisplayOutcome {
    pub fn ack_action(&self) -> AckAction {
        match self {
            Self::Shown => AckAction::Shown,
            Self::DisabledInSettings | Self::ShowFailed(_) | Self::SuppressedDuplicate => {
                AckAction::Dismissed
            }
        }
    }
}

/// Shared deep-link resolution context used by both Web and Windows when opening a notification
/// or external link (`/item/:id` or `/`).
#[derive(Debug, Clone)]
pub struct DeepLinkOpenContext<'a> {
    pub target: NotificationTarget,
    pub target_library: Option<&'a LibraryId>,
    pub active_library: Option<&'a LibraryId>,
    pub authenticated: bool,
    pub online: bool,
    pub cached_item: Option<&'a Item>,
}

/// Decision produced by [`resolve_deep_link_open`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeepLinkOpenDecision {
    OpenHome,
    OpenItem(Item),
    FetchRemote(ItemId),
    NeedLogin,
    OfflineMissing(ItemId),
    ItemDeleted(ItemId),
    LibraryMismatch,
}

/// Shared decision function for opening a notification/deep-link target:
/// 1. `Home` always opens Home (once authenticated, or NeedLogin if unauthenticated).
/// 2. If `target_library` differs from `active_library`, refuse to open from the wrong library.
/// 3. If unauthenticated -> `NeedLogin` (caller keeps target in [`PendingDeepLink`]).
/// 4. If cached item exists in active library -> `ItemDeleted` if soft-deleted, else `OpenItem`.
/// 5. If missing from cache -> `FetchRemote` when online, else `OfflineMissing`.
pub fn resolve_deep_link_open(ctx: DeepLinkOpenContext<'_>) -> DeepLinkOpenDecision {
    if !ctx.authenticated {
        return DeepLinkOpenDecision::NeedLogin;
    }
    if let (Some(target_lib), Some(active_lib)) = (ctx.target_library, ctx.active_library)
        && target_lib != active_lib
    {
        return DeepLinkOpenDecision::LibraryMismatch;
    }

    match ctx.target {
        NotificationTarget::Home => DeepLinkOpenDecision::OpenHome,
        NotificationTarget::Item { item_id } => match ctx.cached_item {
            Some(item) if item.deleted_at.is_some() => DeepLinkOpenDecision::ItemDeleted(item_id),
            Some(item) => DeepLinkOpenDecision::OpenItem(item.clone()),
            None if ctx.online => DeepLinkOpenDecision::FetchRemote(item_id),
            None => DeepLinkOpenDecision::OfflineMissing(item_id),
        },
    }
}

/// Holds a single pending cold-start notification/deep-link target until window, auth, and
/// initial data are ready, ensuring it is consumed at most once.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct PendingDeepLink {
    target: Option<(Option<LibraryId>, NotificationTarget)>,
}

impl PendingDeepLink {
    pub fn set(&mut self, library: Option<LibraryId>, target: NotificationTarget) {
        self.target = Some((library, target));
    }

    pub fn is_pending(&self) -> bool {
        self.target.is_some()
    }

    pub fn clear(&mut self) {
        self.target = None;
    }

    /// Consume the pending target once `ready` is true; leaves it pending if not ready yet.
    pub fn take_when_ready(&mut self, ready: bool) -> Option<(Option<LibraryId>, NotificationTarget)> {
        if !ready {
            return None;
        }
        self.target.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::{ItemKind, ItemStatus, Priority, SortKey, Timestamp};

    fn make_item(deleted: bool) -> Item {
        let now: Timestamp = "2026-12-26T10:00:00+08:00".parse().unwrap();
        Item {
            id: ItemId::new(),
            kind: ItemKind::Todo,
            title: "测试事项".into(),
            notes: String::new(),
            status: ItemStatus::Open,
            schedule: None,
            reminders: vec![],
            priority: Priority::NONE,
            tags: vec![],
            sort_key: SortKey::default(),
            completed_at: None,
            deleted_at: deleted.then_some(now),
            created_at: now,
            updated_at: now,
            version: 1,
            rev: 1,
        }
    }

    #[test]
    fn maps_notification_interactions_to_canonical_actions_and_respects_test_ack() {
        let iid = ItemId::new();
        let nid = NotificationId::new();

        let eff = resolve_notification_interaction(NotificationInteraction::Complete {
            item_id: iid,
            notification_id: Some(nid),
            requires_ack: true,
        });
        assert_eq!(
            eff.item_action,
            Some((
                ItemAction::SetCompleted {
                    id: iid,
                    completed: true,
                },
                MutationOrigin::Notification,
            ))
        );
        assert_eq!(eff.ack, Some((nid, AckAction::Clicked)));

        let test_open = resolve_notification_interaction(NotificationInteraction::Open {
            target: NotificationTarget::Home,
            notification_id: Some(nid),
            requires_ack: false,
        });
        assert_eq!(test_open.navigation, Some(NavigationAction::Home));
        assert_eq!(test_open.ack, None);
        assert_eq!(test_open.item_action, None);

        let snooze = resolve_notification_interaction(NotificationInteraction::Snooze {
            item_id: iid,
            notification_id: Some(nid),
            minutes: 9999,
            requires_ack: true,
        });
        assert_eq!(snooze.snooze, Some((nid, 1440)));
        assert_eq!(snooze.ack, Some((nid, AckAction::Clicked)));
    }

    #[test]
    fn deep_link_decision_checks_auth_library_cache_deleted_and_offline() {
        let active = make_item(false);
        let deleted = make_item(true);
        let lib_a = LibraryId::remote("https://a.example");
        let lib_b = LibraryId::remote("https://b.example");

        assert_eq!(
            resolve_deep_link_open(DeepLinkOpenContext {
                target: NotificationTarget::Item { item_id: active.id },
                target_library: Some(&lib_a),
                active_library: Some(&lib_a),
                authenticated: false,
                online: true,
                cached_item: Some(&active),
            }),
            DeepLinkOpenDecision::NeedLogin
        );

        assert_eq!(
            resolve_deep_link_open(DeepLinkOpenContext {
                target: NotificationTarget::Item { item_id: active.id },
                target_library: Some(&lib_b),
                active_library: Some(&lib_a),
                authenticated: true,
                online: true,
                cached_item: Some(&active),
            }),
            DeepLinkOpenDecision::LibraryMismatch
        );

        assert_eq!(
            resolve_deep_link_open(DeepLinkOpenContext {
                target: NotificationTarget::Item { item_id: deleted.id },
                target_library: Some(&lib_a),
                active_library: Some(&lib_a),
                authenticated: true,
                online: true,
                cached_item: Some(&deleted),
            }),
            DeepLinkOpenDecision::ItemDeleted(deleted.id)
        );

        assert_eq!(
            resolve_deep_link_open(DeepLinkOpenContext {
                target: NotificationTarget::Item { item_id: active.id },
                target_library: Some(&lib_a),
                active_library: Some(&lib_a),
                authenticated: true,
                online: true,
                cached_item: None,
            }),
            DeepLinkOpenDecision::FetchRemote(active.id)
        );

        assert_eq!(
            resolve_deep_link_open(DeepLinkOpenContext {
                target: NotificationTarget::Item { item_id: active.id },
                target_library: Some(&lib_a),
                active_library: Some(&lib_a),
                authenticated: true,
                online: false,
                cached_item: None,
            }),
            DeepLinkOpenDecision::OfflineMissing(active.id)
        );
    }

    #[test]
    fn pending_deep_link_consumes_exactly_once_when_ready() {
        let mut pending = PendingDeepLink::default();
        let target = NotificationTarget::Item {
            item_id: ItemId::new(),
        };
        pending.set(None, target);
        assert_eq!(pending.take_when_ready(false), None);
        assert!(pending.is_pending());
        assert_eq!(pending.take_when_ready(true), Some((None, target)));
        assert_eq!(pending.take_when_ready(true), None);
    }
}
