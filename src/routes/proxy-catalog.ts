import { getVpicStore } from "../vpic/worker-store";
import { catalogFrom, type CatalogNames } from "../validation/upstream-path";

let cachedStore: ReturnType<typeof getVpicStore> | null = null;
let cachedCatalog: Promise<CatalogNames> | null = null;

/** Makes, variable names, and vehicle types from bundled vPIC assets, cached once per isolate. */
export async function loadProxyCatalog(assets: Fetcher): Promise<CatalogNames> {
  const store = getVpicStore(assets);
  if (store === cachedStore && cachedCatalog) return cachedCatalog;
  cachedStore = store;
  const pending = Promise.all([store.getMakes(), store.getCore()]).then(([makes, core]) =>
    catalogFrom(makes, core.elements, core.vehicleTypes)
  );
  pending.catch(() => {
    if (cachedCatalog === pending) cachedCatalog = null;
  });
  cachedCatalog = pending;
  return pending;
}
