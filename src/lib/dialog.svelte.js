// In-app replacement for window.confirm/prompt, which the Tauri webview on Linux
// silently ignores (confirm() returns false, prompt() returns null).
export const dialogState = $state({ current: null });

/**
 * @param {object} o
 * @param {string} o.title
 * @param {string} [o.message]
 * @param {string} [o.confirmLabel]
 * @param {boolean} [o.danger]
 * @param {{label: string, value?: string, type?: string, min?: number}} [o.input]
 * @param {{label: string, checked?: boolean}} [o.checkbox]
 * @returns {Promise<null | {value?: string, checked?: boolean}>} null when cancelled
 */
export function ask(o) {
  return new Promise((resolve) => {
    dialogState.current = { ...o, resolve };
  });
}

export async function confirmAsk(title, message, opts = {}) {
  return (await ask({ title, message, ...opts })) !== null;
}
