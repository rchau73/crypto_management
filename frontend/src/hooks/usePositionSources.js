import { useCallback, useEffect, useState } from "react";
import { fetchPositionSources } from "../api/client";
import { useCurrentPortfolio } from "./useCurrentPortfolio";

// The exchanges of every position, loaded on mount (each time a dialog
// opens, or the Targets tab shows) so the quantities shown are the latest
// ones. `sources` is null while loading; `reload()` fetches them again
// (e.g. after a correction) and keeps the old list on screen meanwhile.
export function usePositionSources() {
  const { id: portfolioId } = useCurrentPortfolio();
  const [state, setState] = useState({ sources: null, error: "" });
  const [version, setVersion] = useState(0);
  useEffect(() => {
    let live = true;
    fetchPositionSources(portfolioId)
      .then((sources) => live && setState({ sources, error: "" }))
      .catch((err) => live && setState((prev) => ({ sources: prev.sources ?? [], error: err.message })));
    return () => {
      live = false;
    };
  }, [portfolioId, version]);
  const reload = useCallback(() => setVersion((v) => v + 1), []);
  return { ...state, reload };
}
