// persist.js — optional on-device persistence for the VIN decoder demo.
//
// Why not localStorage: it caps out around 5 MB per origin, stores only
// strings (the 4,461,804-byte binary snapshot would balloon to ~6 MB of
// base64) and every access blocks the main thread. The snapshot and the
// WASM binary therefore live in the Cache Storage API (IndexedDB as a
// fallback where Cache Storage is missing); localStorage holds ONLY the
// user's opt-in flag + save metadata, never data.
//
// Versioning: the cache name embeds a version derived from the snapshot
// MANIFEST (its `epoch N` line + an FNV-1a hash of the whole file), e.g.
// `nhtsa-rulite-e40-1a2b3c4d`. When a new monthly snapshot is published,
// its MANIFEST changes, the version changes, and app.js detects the
// mismatch at boot: it loads fresh from the network that one time and
// replaces the saved copy (old caches with the same prefix are pruned).
// Nothing ever serves a stale snapshot silently while online.

export const CACHE_PREFIX = "nhtsa-rulite-";
export const FLAG_KEY = "nhtsa-rulite:persist";

/** 32-bit FNV-1a hash of a byte array, as 8 hex chars. */
export function fnv1aHex(bytes) {
  let h = 0x811c9dc5;
  for (let i = 0; i < bytes.length; i++) {
    h ^= bytes[i];
    h = Math.imul(h, 0x01000193) >>> 0;
  }
  return h.toString(16).padStart(8, "0");
}

/** Version string for a snapshot, derived from its MANIFEST bytes. */
export function manifestVersion(manifestBytes) {
  const head = new TextDecoder().decode(manifestBytes.subarray(0, 1024));
  const m = /^epoch (\d+)\s*$/m.exec(head);
  return `${m ? `e${m[1]}` : "x"}-${fnv1aHex(manifestBytes)}`;
}

export function cacheNameFor(version) {
  return CACHE_PREFIX + version;
}

// ---------------------------------------------------------------------------
// Storage backends. Both expose the same byte-level interface:
//   put(name, key, bytes), get(name, key) -> Uint8Array|null,
//   keys(name) -> string[], drop(name), names() -> string[] (prefixed)
// ---------------------------------------------------------------------------

function cacheStorageBackend(cachesImpl) {
  return {
    kind: "cache",
    async put(name, key, bytes) {
      const cache = await cachesImpl.open(name);
      await cache.put(key, new Response(bytes, {
        headers: { "Content-Type": "application/octet-stream" },
      }));
    },
    async get(name, key) {
      const cache = await cachesImpl.open(name);
      const res = await cache.match(key);
      if (!res) return null;
      return new Uint8Array(await res.arrayBuffer());
    },
    async keys(name) {
      const cache = await cachesImpl.open(name);
      return (await cache.keys()).map((r) => (typeof r === "string" ? r : r.url));
    },
    async drop(name) {
      await cachesImpl.delete(name);
    },
    async names() {
      return (await cachesImpl.keys()).filter((n) => n.startsWith(CACHE_PREFIX));
    },
  };
}

function indexedDbBackend(idb) {
  const DB_NAME = "nhtsa-rulite-persist";
  const STORE = "files";
  const sep = "\n";
  const openDb = () => new Promise((resolve, reject) => {
    const req = idb.open(DB_NAME, 1);
    req.onupgradeneeded = () => req.result.createObjectStore(STORE);
    req.onsuccess = () => resolve(req.result);
    req.onerror = () => reject(req.error);
  });
  const tx = async (mode, fn) => {
    const db = await openDb();
    try {
      return await new Promise((resolve, reject) => {
        const t = db.transaction(STORE, mode);
        const out = fn(t.objectStore(STORE));
        t.oncomplete = () => resolve(out.result);
        t.onerror = () => reject(t.error);
      });
    } finally {
      db.close();
    }
  };
  const rangeFor = (name) => IDBKeyRange.bound(name + sep, name + sep + "\uffff");
  return {
    kind: "idb",
    async put(name, key, bytes) {
      await tx("readwrite", (s) => s.put(bytes, name + sep + key));
    },
    async get(name, key) {
      const v = await tx("readonly", (s) => s.get(name + sep + key));
      return v === undefined ? null : new Uint8Array(v);
    },
    async keys(name) {
      const all = await tx("readonly", (s) => s.getAllKeys(rangeFor(name)));
      return (all || []).map((k) => String(k).slice(name.length + sep.length));
    },
    async drop(name) {
      await tx("readwrite", (s) => s.delete(rangeFor(name)));
    },
    async names() {
      const all = await tx("readonly", (s) => s.getAllKeys());
      const set = new Set();
      for (const k of all || []) {
        const n = String(k).split(sep)[0];
        if (n.startsWith(CACHE_PREFIX)) set.add(n);
      }
      return [...set];
    },
  };
}

// ---------------------------------------------------------------------------
// Persistence facade. All environment dependencies are injectable so the
// logic can be unit-tested in Node with a mock Cache Storage.
// ---------------------------------------------------------------------------

export function createPersistence(env = {}) {
  const cachesImpl = env.caches !== undefined ? env.caches : globalThis.caches;
  const idb = env.indexedDB !== undefined ? env.indexedDB : globalThis.indexedDB;
  const fetchImpl = env.fetch || ((...a) => globalThis.fetch(...a));
  const base = env.baseUrl || (typeof location !== "undefined" ? location.href : "https://localhost/");
  const ls = env.localStorage !== undefined ? env.localStorage : (() => {
    try { return globalThis.localStorage; } catch { return null; }
  })();

  const store = cachesImpl ? cacheStorageBackend(cachesImpl)
    : idb ? indexedDbBackend(idb)
    : null;

  const abs = (url) => new URL(url, base).href;

  function readFlag() {
    try {
      const raw = ls && ls.getItem(FLAG_KEY);
      if (!raw) return null;
      const f = JSON.parse(raw);
      return f && typeof f === "object" && typeof f.version === "string" ? f : null;
    } catch { return null; }
  }

  function writeFlag(flag) {
    try {
      if (!ls) throw new Error("localStorage is not available to remember the opt-in choice");
      ls.setItem(FLAG_KEY, JSON.stringify(flag));
    } catch (e) {
      throw new Error(`Could not save the opt-in flag: ${e.message || e}`);
    }
  }

  function clearFlag() {
    try { if (ls) ls.removeItem(FLAG_KEY); } catch { /* ignore */ }
  }

  function isEnabled() {
    const f = readFlag();
    return !!(store && f && f.enabled === true);
  }

  /** Cache-first byte fetch when the opt-in is on; plain network otherwise. */
  async function fetchBytes(url) {
    const key = abs(url);
    if (isEnabled()) {
      const flag = readFlag();
      try {
        const hit = await store.get(flag.cacheName, key);
        if (hit) return { bytes: hit, fromCache: true };
      } catch { /* cache read failed: fall through to network */ }
      const res = await fetchImpl(url);
      if (!res.ok) throw new Error(`fetch failed (${res.status}): ${url}`);
      const bytes = new Uint8Array(await res.arrayBuffer());
      // Opportunistic fill so a partially saved copy heals itself.
      store.put(flag.cacheName, key, bytes).catch(() => {});
      return { bytes, fromCache: false };
    }
    const res = await fetchImpl(url);
    if (!res.ok) throw new Error(`fetch failed (${res.status}): ${url}`);
    return { bytes: new Uint8Array(await res.arrayBuffer()), fromCache: false };
  }

  /**
   * Download every URL (plus the MANIFEST bytes already in hand) into a
   * fresh versioned cache, set the opt-in flag, and prune older caches.
   * On any failure the partial cache is dropped and the flag is left
   * untouched, so the demo simply keeps its previous behaviour.
   */
  async function save({ manifestBytes, manifestUrl, urls, onProgress }) {
    if (!store) throw new Error("Neither Cache Storage nor IndexedDB is available in this browser");
    const version = manifestVersion(manifestBytes);
    const name = cacheNameFor(version);
    let totalBytes = 0, done = 0;
    const total = urls.length + 1;
    try {
      await store.put(name, abs(manifestUrl), manifestBytes);
      totalBytes += manifestBytes.length;
      if (onProgress) onProgress(++done, total);
      for (const url of urls) {
        const res = await fetchImpl(url);
        if (!res.ok) throw new Error(`fetch failed (${res.status}): ${url}`);
        const bytes = new Uint8Array(await res.arrayBuffer());
        await store.put(name, abs(url), bytes);
        totalBytes += bytes.length;
        if (onProgress) onProgress(++done, total);
      }
    } catch (e) {
      await store.drop(name).catch(() => {});
      if (e && (e.name === "QuotaExceededError" || /quota/i.test(String(e.message || "")))) {
        throw new Error("The browser refused the saved copy: storage quota exceeded. Free up space or leave the option off — the demo still works, it just downloads on every visit.");
      }
      throw e;
    }
    writeFlag({ enabled: true, version, cacheName: name, savedAt: Date.now(), fileCount: total });
    await pruneExcept(name);
    return { version, cacheName: name, fileCount: total, totalBytes };
  }

  async function pruneExcept(keepName) {
    if (!store) return;
    for (const n of await store.names()) {
      if (n !== keepName) await store.drop(n).catch(() => {});
    }
  }

  /** Delete every saved copy (all versions) and clear the opt-in flag. */
  async function removeSaved() {
    if (store) {
      for (const n of await store.names()) await store.drop(n).catch(() => {});
    }
    clearFlag();
  }

  /** Info about the current saved copy, or null when nothing is saved. */
  async function savedInfo() {
    const flag = readFlag();
    if (!flag || !store) return null;
    let fileCount = 0;
    try { fileCount = (await store.keys(flag.cacheName)).length; } catch { /* ignore */ }
    return { ...flag, fileCount, backend: store.kind };
  }

  return {
    backend: store ? store.kind : null,
    readFlag, isEnabled, fetchBytes, save, removeSaved, savedInfo, pruneExcept,
  };
}
