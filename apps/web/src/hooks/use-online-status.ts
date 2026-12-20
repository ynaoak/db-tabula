import { useEffect, useState } from "react";

/**
 * Returns `true` when the browser believes it has network access, `false`
 * while offline. Syncs with the window `online` / `offline` events so
 * components re-render automatically when connectivity changes.
 */
export function useOnlineStatus(): boolean {
  const [online, setOnline] = useState(navigator.onLine);

  useEffect(() => {
    const handleOnline = () => setOnline(true);
    const handleOffline = () => setOnline(false);
    window.addEventListener("online", handleOnline);
    window.addEventListener("offline", handleOffline);
    return () => {
      window.removeEventListener("online", handleOnline);
      window.removeEventListener("offline", handleOffline);
    };
  }, []);

  return online;
}
