/** The routed model catalogue: the screen over the real commands (lib/api-model-catalog.ts). */
import { useQueryClient } from "@tanstack/react-query";
import { useMemo } from "react";
import { modelCatalogApi } from "@/lib/api-model-catalog";
import { queryKeys } from "@/lib/events";
import { ModelCatalog } from "./ModelCatalog";
import type { ModelCatalogApi } from "./types";

/** `api` plus invalidation of the other views that show models (README "Invalidate queries"). */
export function withInvalidation(api: ModelCatalogApi, invalidate: () => void): ModelCatalogApi {
  const after =
    <A extends unknown[], R>(f: (...a: A) => Promise<R>) =>
    async (...a: A): Promise<R> => {
      const r = await f(...a);
      invalidate();
      return r;
    };
  return {
    ...api,
    setFavourite: after(api.setFavourite),
    setEnabled: after(api.setEnabled),
    setLimits: after(api.setLimits),
    addManualModel: after(api.addManualModel),
    editManualModel: after(api.editManualModel),
    removeManualModel: after(api.removeManualModel),
    refresh: after(api.refresh),
  };
}

export function ModelCatalogPage() {
  const client = useQueryClient();
  const api = useMemo(
    () =>
      withInvalidation(modelCatalogApi, () => {
        for (const queryKey of [queryKeys.modelCatalog, queryKeys.models, queryKeys.staffing]) void client.invalidateQueries({ queryKey });
      }),
    [client],
  );
  return <ModelCatalog api={api} />;
}
