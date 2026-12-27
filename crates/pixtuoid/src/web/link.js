// How a browser tab reaches `pixtuoid web`. Orca's panel has its own, with the
// same exports: integrations/orca/panel/link.js.

/** Longer than the server's heartbeat: a silent stream is a dead one. */
const SILENCE_MS = 20_000;

/** The kept values of `keys`. */
export async function load(keys) {
  try {
    return Object.fromEntries(keys.map((key) => [key, localStorage.getItem(key)]));
  } catch {
    return {};
  }
}

export function save(key, value) {
  try {
    localStorage.setItem(key, value);
  } catch {
    // Private browsing: the choice lasts as long as the page.
  }
}

/** Hand `line` each scene the server sends and `signals` what it tells beside
 * them, and call `lost` when it goes. */
export function connect({ line, signals, lost }) {
  let events;
  let silence;
  const open = () => {
    events?.close();
    events = new EventSource("/events");
    const listen = () => {
      clearTimeout(silence);
      silence = setTimeout(() => {
        lost();
        open();
      }, SILENCE_MS);
    };
    listen();
    events.onmessage = ({ data }) => {
      listen();
      line(data);
    };
    events.addEventListener("signals", ({ data }) => {
      listen();
      signals(data);
    });
    // The browser retries by itself, unless it gave up.
    events.onerror = () => {
      lost();
      if (events.readyState === EventSource.CLOSED) setTimeout(open, 2000);
    };
  };
  open();
}

/** Show the terminal of the agent `id`; whether one was found. */
export async function focus(id) {
  const reply = await fetch(`/focus/${id}`, { method: "POST", headers: { "X-Pixtuoid": "1" } });
  return reply.ok;
}

/** The last day's work, for a replay. */
export async function day() {
  const reply = await fetch("/day", { headers: { "X-Pixtuoid": "1" } });
  if (!reply.ok) throw new Error(`the day: ${reply.status}`);
  return reply.text();
}

export function openPage(url) {
  window.open(url, "_blank", "noopener");
}
