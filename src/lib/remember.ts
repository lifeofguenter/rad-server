import { useState } from "react";

const PREFIX = "view ";

function read<T>(key: string): T | undefined {
  try {
    const stored = sessionStorage.getItem(PREFIX + key);
    return stored === null ? undefined : (JSON.parse(stored) as T);
  } catch {
    return undefined;
  }
}

/** State of a page that is still there when somebody comes back to it, until they log out. */
export function useRemembered<T>(key: string, initial: T): [T, (value: T) => void] {
  const [value, setValue] = useState<T>(() => read<T>(key) ?? initial);
  return [
    value,
    (value) => {
      setValue(value);
      sessionStorage.setItem(PREFIX + key, JSON.stringify(value));
    },
  ];
}

/** Nobody finds what somebody else has looked at. */
export function forget() {
  for (const key of Object.keys(sessionStorage)) {
    if (key.startsWith(PREFIX)) sessionStorage.removeItem(key);
  }
}
