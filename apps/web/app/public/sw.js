// oDoT Service Worker: caches app shell only (never API responses) and handles Web Push notifications.
const CACHE_NAME = "odot-shell-v5";
const SHELL_URLS = ["/", "/manifest.webmanifest", "/icons/favicon.svg", "/icons/icon-192.png"];
const UUID_RE = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

function resolveSupportedPath(rawCandidate, origin) {
  if (typeof rawCandidate !== "string") return null;
  const trimmed = rawCandidate.trim();
  if (!trimmed || trimmed === "/") return "/";
  if (trimmed.startsWith("//")) return null;
  let parsed;
  try {
    parsed = new URL(trimmed, origin);
  } catch (_) {
    return null;
  }
  if (parsed.origin !== origin) return null;
  const normalized = parsed.pathname.replace(/^\/+|\/+$/g, "");
  if (!normalized) return "/";
  if (normalized.startsWith("item/")) {
    const id = normalized.slice("item/".length);
    if (!id.includes("/") && UUID_RE.test(id)) {
      return `/item/${id}`;
    }
  }
  return null;
}

function resolveNotificationTarget(data, origin) {
  if (data && typeof data === "object") {
    if (data.target && typeof data.target === "object") {
      if (data.target.kind === "home") {
        return { url: "/", itemId: null };
      }
      if (
        data.target.kind === "item" &&
        typeof data.target.item_id === "string" &&
        UUID_RE.test(data.target.item_id)
      ) {
        return {
          url: `/item/${data.target.item_id}`,
          itemId: data.target.item_id,
        };
      }
    }
    if (typeof data.item_id === "string" && UUID_RE.test(data.item_id)) {
      return {
        url: `/item/${data.item_id}`,
        itemId: data.item_id,
      };
    }
    const validated = resolveSupportedPath(data.url, origin);
    if (validated) {
      const itemId = validated.startsWith("/item/") ? validated.slice("/item/".length) : null;
      return { url: validated, itemId };
    }
  }
  return { url: "/", itemId: null };
}

self.addEventListener("install", (event) => {
  event.waitUntil(caches.open(CACHE_NAME).then((cache) => cache.addAll(SHELL_URLS)));
});

self.addEventListener("message", (event) => {
  if (event.data && event.data.type === "SKIP_WAITING") {
    self.skipWaiting();
  }
});

self.addEventListener("activate", (event) => {
  event.waitUntil(
    caches.keys().then((keys) =>
      Promise.all(keys.filter((k) => k !== CACHE_NAME).map((k) => caches.delete(k)))
    ).then(() => self.clients.claim())
  );
});

function putInCache(request, resp, origin) {
  if (resp.ok && origin === self.location.origin) {
    const copy = resp.clone();
    caches.open(CACHE_NAME).then((cache) => cache.put(request, copy));
  }
  return resp;
}

self.addEventListener("fetch", (event) => {
  const url = new URL(event.request.url);
  if (event.request.method !== "GET") return;
  if (url.pathname.startsWith("/api/") || url.pathname === "/config.json") return;

  // Network-first for HTML navigations & manifest so newly deployed UI/WASM hashes take effect
  // immediately without leaving iOS PWAs stuck on stale cached `index.html`.
  const isShellDoc =
    event.request.mode === "navigate" ||
    url.pathname === "/" ||
    url.pathname === "/index.html" ||
    url.pathname === "/manifest.webmanifest";

  if (isShellDoc) {
    event.respondWith(
      fetch(event.request)
        .then((resp) => putInCache(event.request, resp, url.origin))
        .catch(() =>
          caches.match(event.request).then((cached) => {
            if (cached) return cached;
            if (event.request.mode === "navigate") {
              return caches.match("/");
            }
            return undefined;
          })
        )
    );
    return;
  }

  event.respondWith(
    caches.match(event.request).then((cached) => {
      const network = fetch(event.request)
        .then((resp) => putInCache(event.request, resp, url.origin))
        .catch(() => cached);
      return cached || network;
    })
  );
});

self.addEventListener("push", (event) => {
  event.waitUntil(
    (async () => {
      let data = {};
      if (event.data) {
        try {
          data = event.data.json();
        } catch (_) {
          data = { body: event.data.text() };
        }
      }
      const title = typeof data.title === "string" && data.title.trim() ? data.title : "oDoT 提醒";
      const body = typeof data.body === "string" ? data.body : "";
      const resolved = resolveNotificationTarget(data, self.location.origin);
      const nid = data.notification_id || data.id || null;
      const tag = nid ? `odot-${nid}` : "odot-reminder";

      await self.registration.showNotification(title, {
        body,
        icon: "/icons/icon-192.png",
        badge: "/icons/icon-192.png",
        tag,
        renotify: true,
        data: {
          url: resolved.url,
          item_id: resolved.itemId,
          notification_id: nid,
          is_test: Boolean(data.is_test),
        },
      });
    })()
  );
});

self.addEventListener("notificationclick", (event) => {
  event.notification.close();
  const safePath =
    resolveSupportedPath(event.notification.data && event.notification.data.url, self.location.origin) ||
    resolveNotificationTarget(event.notification.data, self.location.origin).url;
  const targetUrl = new URL(safePath, self.location.origin).href;

  event.waitUntil(
    self.clients
      .matchAll({ type: "window", includeUncontrolled: true })
      .then(async (clients) => {
        for (const client of clients) {
          let clientOrigin = null;
          try {
            clientOrigin = new URL(client.url).origin;
          } catch (_) {
            continue;
          }
          if (clientOrigin !== self.location.origin) continue;

          if (client.url !== targetUrl) {
            if (!("navigate" in client)) {
              continue;
            }
            try {
              const navigated = await client.navigate(targetUrl);
              if (navigated && "focus" in navigated) {
                return await navigated.focus();
              }
            } catch (_) {
              // Navigation failed on this window; try remaining windows or fall back to openWindow.
              continue;
            }
          }
          if ("focus" in client) {
            try {
              return await client.focus();
            } catch (_) {
              continue;
            }
          }
        }
        if (self.clients.openWindow) {
          return await self.clients.openWindow(targetUrl);
        }
        return undefined;
      })
  );
});
